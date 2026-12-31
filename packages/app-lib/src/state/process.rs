use crate::ErrorKind;
use crate::State;
use crate::event::emit::{emit_instance, emit_process};
use crate::event::{InstancePayloadType, ProcessPayloadType};
#[cfg(feature = "tauri")]
use crate::event::{LogEvent, LogPayload};
use crate::util::io::{IOError, OpenMode, open_no_follow};
use crate::util::rpc::RpcServer;
use anyhow::Context;
use chrono::{DateTime, NaiveDateTime, TimeZone, Utc};
use dashmap::DashMap;
use modrinth_sandbox::{
    SandboxChild, SandboxEnv, SandboxExitStatus, minecraft::MinecraftCommand,
};
use parking_lot::Mutex;
use quick_xml::Reader;
use quick_xml::events::Event;
use serde::Deserialize;
use serde::Serialize;
use sqlx::SqlitePool;
use std::collections::VecDeque;
use std::fmt::Debug;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tracing::info;
use uuid::Uuid;

/// Relative to the instance directory.
const LAUNCHER_LOG_PATH: [&str; 2] = ["logs", "launcher_log.txt"];
const LOG_BUFFER_CAPACITY: usize = 8_000;
const MAX_LOG_LINE_BYTES: usize = 16 * 1024;
const LOG_LINE_TRUNCATED_SUFFIX: &str = "… [truncated]";
const EXITED_LOG_BUFFER_TAIL: usize = 2_000;
const MAX_EXITED_LOG_BUFFERS: usize = 2;
const LOG_FILE_BUFFER_CAPACITY: usize = 32 * 1024;
const LOG_FILE_FLUSH_INTERVAL_LINES: usize = 50;
const LOG_FILE_CHANNEL_CAPACITY: usize = 512;
const LAUNCH_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(120);
const OUTPUT_DRAIN_TIMEOUT: Duration = Duration::from_secs(5);
const LAUNCH_FAILURE_OUTPUT_LINES: usize = 10;

static LIVE_LOG_STREAM_ENABLED: AtomicBool = AtomicBool::new(false);

pub fn set_live_log_stream_enabled(enabled: bool) {
    LIVE_LOG_STREAM_ENABLED.store(enabled, Ordering::Relaxed);
}

struct BufferedLogFile {
    writer: BufWriter<File>,
    pending_lines: usize,
}

impl BufferedLogFile {
    fn new(file: File) -> Self {
        Self {
            writer: BufWriter::with_capacity(LOG_FILE_BUFFER_CAPACITY, file),
            pending_lines: 0,
        }
    }

    fn write_entry(
        &mut self,
        text: &str,
        force_flush: bool,
    ) -> std::io::Result<()> {
        self.writer.write_all(text.as_bytes())?;
        self.pending_lines += 1;
        if force_flush || self.pending_lines >= LOG_FILE_FLUSH_INTERVAL_LINES {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.pending_lines = 0;
        self.writer.flush()
    }
}

enum LogFileCommand {
    Write { text: String, force_flush: bool },
    Flush,
}

#[derive(Clone)]
struct LogFileHandle {
    tx: tokio::sync::mpsc::Sender<LogFileCommand>,
}

impl LogFileHandle {
    fn spawn(file: File) -> Self {
        let (tx, mut rx) = tokio::sync::mpsc::channel::<LogFileCommand>(
            LOG_FILE_CHANNEL_CAPACITY,
        );
        tokio::task::spawn_blocking(move || {
            let mut buffered = BufferedLogFile::new(file);
            while let Some(cmd) = rx.blocking_recv() {
                let result = match cmd {
                    LogFileCommand::Write { text, force_flush } => {
                        buffered.write_entry(&text, force_flush)
                    }
                    LogFileCommand::Flush => buffered.flush(),
                };
                if let Err(error) = result {
                    tracing::warn!("Failed to write to log file: {error}");
                }
            }
            if let Err(error) = buffered.flush() {
                tracing::warn!("Failed to flush log file: {error}");
            }
        });
        Self { tx }
    }

    fn write_entry(&self, text: &str, force_flush: bool) {
        let _ = self.tx.try_send(LogFileCommand::Write {
            text: text.to_owned(),
            force_flush,
        });
    }

    fn flush(&self) {
        let _ = self.tx.try_send(LogFileCommand::Flush);
    }
}

fn truncate_log_line(mut line: String) -> String {
    if line.len() <= MAX_LOG_LINE_BYTES {
        return line;
    }
    let mut end = MAX_LOG_LINE_BYTES;
    while end > 0 && !line.is_char_boundary(end) {
        end -= 1;
    }
    line.truncate(end);
    line.push_str(LOG_LINE_TRUNCATED_SUFFIX);
    line
}

struct LogRingBuffer {
    lines: VecDeque<String>,
}

impl LogRingBuffer {
    fn new() -> Self {
        Self {
            lines: VecDeque::new(),
        }
    }

    fn push(&mut self, line: String) {
        if self.lines.len() >= LOG_BUFFER_CAPACITY {
            self.lines.pop_front();
        }
        self.lines.push_back(truncate_log_line(line));
    }

    fn get_all(&self) -> Vec<String> {
        self.lines.iter().cloned().collect()
    }

    fn clear(&mut self) {
        self.lines.clear();
    }

    fn truncate_to_tail(&mut self, max_lines: usize) {
        if self.lines.len() > max_lines {
            let drop_count = self.lines.len() - max_lines;
            self.lines.drain(..drop_count);
            self.lines.shrink_to_fit();
        }
    }
}

static LOG_BUFFERS: LazyLock<DashMap<String, LogRingBuffer>> =
    LazyLock::new(DashMap::new);

pub fn push_log_line(instance_id: &str, line: String) {
    LOG_BUFFERS
        .entry(instance_id.to_string())
        .or_insert_with(LogRingBuffer::new)
        .push(line);
}

pub fn get_log_buffer(instance_id: &str) -> Vec<String> {
    LOG_BUFFERS
        .get(instance_id)
        .map(|buf| buf.get_all())
        .unwrap_or_default()
}

pub fn clear_log_buffer(instance_id: &str) {
    if let Some(mut buf) = LOG_BUFFERS.get_mut(instance_id) {
        buf.clear();
    }
}

pub fn remove_log_buffer(instance_id: &str) {
    LOG_BUFFERS.remove(instance_id);
}

fn trim_log_buffer_and_evict_exited(instance_id: &str, state: &State) {
    if let Some(mut buf) = LOG_BUFFERS.get_mut(instance_id) {
        buf.truncate_to_tail(EXITED_LOG_BUFFER_TAIL);
    }
    if LOG_BUFFERS.len() > MAX_EXITED_LOG_BUFFERS {
        let running_ids: std::collections::HashSet<String> = state
            .process_manager
            .get_all()
            .into_iter()
            .map(|p| p.instance_id)
            .collect();
        let to_remove: Vec<String> = LOG_BUFFERS
            .iter()
            .map(|entry| entry.key().clone())
            .filter(|id| id != instance_id && !running_ids.contains(id))
            .collect();
        for id in to_remove {
            if LOG_BUFFERS.len() <= MAX_EXITED_LOG_BUFFERS {
                break;
            }
            LOG_BUFFERS.remove(&id);
        }
    }
}

async fn clear_persisted_process(
    pool: &SqlitePool,
    process: Option<(i64, i64)>,
) {
    let Some((pid, start_time)) = process else {
        return;
    };
    if let Err(error) = sqlx::query!(
        "DELETE FROM processes WHERE pid = ? AND start_time = ?",
        pid,
        start_time,
    )
    .execute(pool)
    .await
    {
        tracing::warn!("Failed to clear persisted process {pid}: {error}");
    }
}

/// Looks up the start time, in Unix seconds, of each listed PID that is still running.
///
/// Only the listed processes are refreshed, on a blocking thread, so callers holding
/// content locks are not stalled by a full system scan.
pub(crate) async fn running_process_start_times(
    pids: Vec<i64>,
) -> crate::Result<std::collections::HashMap<i64, i64>> {
    Ok(tokio::task::spawn_blocking(move || {
        let pids = pids
            .into_iter()
            .filter_map(|pid| u32::try_from(pid).ok())
            .map(sysinfo::Pid::from_u32)
            .collect::<Vec<_>>();
        let mut system = sysinfo::System::new();
        system.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::Some(&pids),
            false,
            sysinfo::ProcessRefreshKind::nothing(),
        );
        pids.iter()
            .filter_map(|pid| {
                system.process(*pid).map(|process| {
                    (i64::from(pid.as_u32()), process.start_time() as i64)
                })
            })
            .collect()
    })
    .await?)
}

pub(crate) async fn instance_has_running_process(
    instance_id: &str,
    state: &crate::State,
) -> crate::Result<bool> {
    if state.process_manager.is_instance_running(instance_id) {
        return Ok(true);
    }

    let processes = sqlx::query!(
        "
		SELECT pid, start_time
		FROM processes
		WHERE instance_id = ?
		",
        instance_id,
    )
    .fetch_all(&state.pool)
    .await?;
    if processes.is_empty() {
        return Ok(false);
    }
    let start_times = running_process_start_times(
        processes.iter().map(|process| process.pid).collect(),
    )
    .await?;
    let mut running = false;
    for process in processes {
        let process_is_running =
            start_times.get(&process.pid).is_some_and(|started_at| {
                started_at.abs_diff(process.start_time) <= 2
            });
        if process_is_running {
            running = true;
        } else {
            clear_persisted_process(
                &state.pool,
                Some((process.pid, process.start_time)),
            )
            .await;
        }
    }
    Ok(running)
}

pub struct ProcessManager {
    processes: DashMap<Uuid, Process>,
}

impl Default for ProcessManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessManager {
    pub fn new() -> Self {
        Self {
            processes: DashMap::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_new_process(
        &self,
        instance_id: &str,
        instance_path: &str,
        instance_name: &str,
        sandbox_env: &SandboxEnv,
        mc_command: MinecraftCommand,
        wrapper: Option<Vec<String>>,
        post_exit_command: Option<String>,
        post_exit_env_vars: Vec<(String, String)>,
        xml_logging: bool,
        rpc_server: RpcServer,
        state: &Arc<State>,
        post_process_init: impl AsyncFnOnce(
            &ProcessMetadata,
            &RpcServer,
        ) -> crate::Result<()>,
    ) -> crate::Result<ProcessMetadata> {
        let executable = mc_command
            .jre_path
            .join("bin/java")
            .to_string_lossy()
            .into_owned();

        let instance_dir =
            state.directories.instances_dir().join(instance_path);
        let relative_log_path = PathBuf::from_iter(LAUNCHER_LOG_PATH);
        let log_path = instance_dir.join(&relative_log_path);

        clear_log_buffer(instance_id);

        let log_header = format!(
            "# Minecraft launcher log started at {}\n# Instance: {instance_path} \n\n\n",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
        );
        let log_file = open_no_follow(
            &instance_dir,
            &relative_log_path,
            OpenMode::Truncate,
        )
        .map(|file| {
            let handle = LogFileHandle::spawn(file);
            handle.write_entry(&log_header, true);
            handle
        })
        .inspect_err(|error| {
            tracing::warn!(
                "Unable to write launcher log {}: {error}",
                log_path.display()
            );
        })
        .ok();

        let mut command =
            modrinth_sandbox::minecraft::setup_minecraft_command(mc_command)
                .await
                .map_err(|error| anyhow::Error::from_boxed(error.into()))?;
        let synced_options_dir = state.directories.synced_options_dir();
        command.ensure_dirs_exist.push(synced_options_dir.clone());
        command.read_write_paths.push(synced_options_dir);
        if let Some(mut wrapper) = wrapper {
            let wrapper_executable = wrapper.remove(0);
            let java = std::mem::replace(
                &mut command.executable,
                PathBuf::from(wrapper_executable),
            );
            let mut args =
                Vec::with_capacity(wrapper.len() + 1 + command.args.len());
            args.extend(wrapper.into_iter().map(Into::into));
            args.push(java.into_os_string().into());
            args.append(&mut command.args);
            command.args = args;
        }
        info!("spawning Minecraft process using sandbox {sandbox_env:?}");
        let mut mc_proc = sandbox_env
            .spawn(command)
            .await
            .map_err(|error| anyhow::Error::from_boxed(error.into()))?;
        let child_pid = mc_proc.id();

        let stdout = mc_proc
            .stdout
            .take()
            .map(|reader| {
                #[cfg(unix)]
                {
                    tokio::net::unix::pipe::Receiver::from_owned_fd(
                        reader.into(),
                    )
                }
                #[cfg(windows)]
                {
                    Ok::<_, std::io::Error>(
                        crate::util::blocking_reader::Blocking::new(reader),
                    )
                }
            })
            .expect("`stdout` is set to `Pipe` so should be available")?;
        let stderr = mc_proc
            .stderr
            .take()
            .map(|reader| {
                #[cfg(unix)]
                {
                    tokio::net::unix::pipe::Receiver::from_owned_fd(
                        reader.into(),
                    )
                }
                #[cfg(windows)]
                {
                    Ok::<_, std::io::Error>(
                        crate::util::blocking_reader::Blocking::new(reader),
                    )
                }
            })
            .expect("`stderr` is set to `Pipe` so should be available")?;

        let metadata = ProcessMetadata {
            uuid: Uuid::new_v4(),
            start_time: Utc::now(),
            instance_id: instance_id.to_string(),
            instance_path: instance_path.to_string(),
            instance_name: instance_name.to_string(),
        };

        let stdout_reader = {
            let log_file = log_file.clone();
            let instance_id = metadata.instance_id.clone();
            let instance_path = metadata.instance_path.clone();
            let pool = state.pool.clone();
            tokio::spawn(async move {
                Process::process_output(
                    &instance_id,
                    &instance_path,
                    stdout,
                    log_file,
                    xml_logging,
                    &pool,
                )
                .await;
            })
        };

        let stderr_reader = {
            let log_file = log_file.clone();
            let instance_id = metadata.instance_id.clone();
            let instance_path = metadata.instance_path.clone();
            let pool = state.pool.clone();
            tokio::spawn(async move {
                Process::process_output(
                    &instance_id,
                    &instance_path,
                    stderr,
                    log_file,
                    xml_logging,
                    &pool,
                )
                .await;
            })
        };

        let persisted_process =
            child_pid.map(|pid| (i64::from(pid), metadata.start_time.timestamp()));
        if let Some((pid, start_time)) = persisted_process {
            let post_exit_command = post_exit_command.as_deref();
            if let Err(error) = sqlx::query!(
                "
				INSERT INTO processes
					(pid, start_time, name, executable, instance_id,
					 post_exit_command)
				VALUES (?, ?, ?, ?, ?, ?)
				ON CONFLICT(pid) DO UPDATE SET
					start_time = excluded.start_time,
					name = excluded.name,
					executable = excluded.executable,
					instance_id = excluded.instance_id,
					post_exit_command = excluded.post_exit_command
				",
                pid,
                start_time,
                instance_name,
                executable,
                instance_id,
                post_exit_command,
            )
            .execute(&state.pool)
            .await
            {
                let _ = mc_proc.kill().await;
                return Err(error.into());
            }
        }

        let rpc_address = rpc_server.address();
        info!(
            %rpc_address,
            log_path = %log_path.display(),
            "waiting for Minecraft launcher RPC initialization"
        );

        let post_process_result = {
            let mut child_poll =
                tokio::time::interval(Duration::from_millis(100));
            child_poll.set_missed_tick_behavior(
                tokio::time::MissedTickBehavior::Skip,
            );
            let timeout = tokio::time::sleep(LAUNCH_HANDSHAKE_TIMEOUT);
            tokio::pin!(timeout);
            let initialization = post_process_init(&metadata, &rpc_server);
            tokio::pin!(initialization);

            loop {
                tokio::select! {
                    result = &mut initialization => break result,
                    _ = &mut timeout => {
                        break Err(crate::ErrorKind::LauncherError(format!(
                            "Timed out waiting for Minecraft launcher initialization at {rpc_address}; see {}",
                            log_path.display(),
                        )).into());
                    }
                    // TODO: it's not good that we're polling here. we should use `child.wait()`,
                    // but that's not cancel-safe (bwrap's isnt cancel safe yet).
                    _ = child_poll.tick() => {
                        match mc_proc.try_wait() {
                            Ok(Some(status)) => {
                                break Err(crate::ErrorKind::LauncherError(format!(
                                    "Minecraft launcher exited with {status} before initializing; see {}",
                                    log_path.display(),
                                )).into());
                            }
                            Ok(None) => {}
                            Err(error) => break Err(anyhow::Error::from_boxed(error.into())),
                        }
                    }
                }
            }
        };
        if let Err(error) = post_process_result {
            tracing::error!("Failed to launch Minecraft: {error:#}");
            clear_persisted_process(&state.pool, persisted_process).await;
            let exit_status = match mc_proc.try_wait() {
                Ok(Some(status)) => Some(status),
                _ => {
                    let _ = mc_proc.kill().await;
                    mc_proc.wait().await.ok()
                }
            };
            let mut readers = [stdout_reader, stderr_reader];
            let _ = tokio::time::timeout(
                OUTPUT_DRAIN_TIMEOUT,
                futures::future::join_all(readers.iter_mut()),
            )
            .await;
            for reader in &readers {
                reader.abort();
            }
            if let Some(status) = exit_status {
                Process::append_to_log_file(
                    log_file.as_ref(),
                    &format!("\n# Process exited with status: {status}\n"),
                    true,
                );
            }

            let output = get_log_buffer(instance_id);
            let output_tail = output
                .iter()
                .skip(output.len().saturating_sub(LAUNCH_FAILURE_OUTPUT_LINES))
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join("\n");
            if output_tail.is_empty() {
                return Err(error);
            }
            return Err(ErrorKind::LauncherError(format!(
                "{error}. Last output:\n{output_tail}"
            ))
            .into());
        }
        info!(%rpc_address, "Minecraft launcher RPC initialization completed");

        let (kill_tx, kill_rx) = tokio::sync::oneshot::channel();
        let (exit_tx, exit_rx) = tokio::sync::watch::channel(None);
        let process = Process {
            metadata: metadata.clone(),
            kill_tx: Mutex::new(Some(kill_tx)),
            exit_rx,
            rpc_server,
        };

        self.processes.insert(metadata.uuid, process);

        tokio::spawn(Process::sequential_process_manager(
            instance_id.to_string(),
            instance_path.to_string(),
            post_exit_command,
            post_exit_env_vars,
            metadata.uuid,
            persisted_process,
            log_file,
            mc_proc,
            kill_rx,
            exit_tx,
            Arc::clone(state),
        ));

        emit_process(
            instance_id,
            metadata.uuid,
            ProcessPayloadType::Launched,
            "Launched Minecraft",
        )
        .await?;

        Ok(metadata)
    }

    pub fn get(&self, id: Uuid) -> Option<ProcessMetadata> {
        self.processes.get(&id).map(|x| x.metadata.clone())
    }

    pub fn get_rpc(&self, id: Uuid) -> Option<RpcServer> {
        self.processes.get(&id).map(|x| x.rpc_server.clone())
    }

    pub fn get_all(&self) -> Vec<ProcessMetadata> {
        self.processes
            .iter()
            .map(|x| x.value().metadata.clone())
            .collect()
    }

    pub fn is_instance_running(&self, instance_id: &str) -> bool {
        self.processes
            .iter()
            .any(|entry| entry.value().metadata.instance_id == instance_id)
    }

    pub fn try_wait(
        &self,
        id: Uuid,
    ) -> crate::Result<Option<Option<SandboxExitStatus>>> {
        Ok(self
            .processes
            .get(&id)
            .map(|process| *process.exit_rx.borrow()))
    }

    pub async fn wait_for(&self, id: Uuid) -> crate::Result<()> {
        let Some(mut exit_rx) =
            self.processes.get(&id).map(|p| p.exit_rx.clone())
        else {
            return Ok(());
        };
        let _ = exit_rx.wait_for(|v| v.is_some()).await;
        Ok(())
    }

    pub async fn kill(&self, id: Uuid) -> crate::Result<()> {
        let Some((mut exit_rx, kill_tx)) = self.processes.get(&id).map(|p| {
            let exit_rx = p.exit_rx.clone();
            let kill_tx = p.kill_tx.lock().take();
            (exit_rx, kill_tx)
        }) else {
            return Ok(());
        };
        if let Some(tx) = kill_tx {
            let _ = tx.send(());
        }
        let _ = exit_rx.wait_for(|v| v.is_some()).await;
        Ok(())
    }

    fn remove(&self, id: Uuid) {
        self.processes.remove(&id);
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct ProcessMetadata {
    pub uuid: Uuid,
    pub instance_id: String,
    pub instance_path: String,
    pub instance_name: String,
    pub start_time: DateTime<Utc>,
}

#[derive(Debug)]
struct Process {
    metadata: ProcessMetadata,
    kill_tx: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    exit_rx: tokio::sync::watch::Receiver<Option<SandboxExitStatus>>,
    rpc_server: RpcServer,
}

#[derive(Debug, Default, Serialize, Deserialize, Clone)]
#[cfg_attr(
    feature = "export-ts",
    derive(ts_rs::TS, postcard_bindgen::PostcardBindings)
)]
pub struct Log4jEvent {
    pub timestamp_millis: Option<i64>,
    pub logger_name: Option<String>,
    pub level: Option<String>,
    pub thread_name: Option<String>,
    pub message: Option<String>,
    pub throwable: Option<String>,
}

impl Process {
    async fn process_output<R>(
        instance_id: &str,
        _instance_path: &str,
        reader: R,
        log_file: Option<LogFileHandle>,
        xml_logging: bool,
        pool: &SqlitePool,
    ) where
        R: tokio::io::AsyncRead + Unpin,
    {
        let mut buf_reader = BufReader::new(reader);

        if xml_logging {
            let mut reader = Reader::from_reader(buf_reader);
            reader.config_mut().enable_all_checks(false);

            let mut buf = Vec::new();
            let mut current_event = Log4jEvent::default();
            let mut in_event = false;
            let mut in_message = false;
            let mut in_throwable = false;
            let mut current_content = String::new();

            loop {
                match reader.read_event_into_async(&mut buf).await {
                    Err(e) => {
                        tracing::error!(
                            "Error at position {}: {:?}",
                            reader.buffer_position(),
                            e
                        );
                        break;
                    }
                    // exits the loop when reaching end of file
                    Ok(Event::Eof) => {
                        Self::flush_log_file(log_file.as_ref());
                        break;
                    }

                    Ok(Event::Start(e)) => {
                        match e.name().as_ref() {
                            "log4j:Event" => {
                                // Reset for new event
                                current_event = Log4jEvent::default();
                                in_event = true;

                                // Extract attributes
                                for attr in e.attributes().flatten() {
                                    let key = attr.key.into_inner();
                                    let value = attr.value.into_owned();

                                    match key {
                                        "logger" => {
                                            current_event.logger_name =
                                                Some(value)
                                        }
                                        "level" => {
                                            current_event.level = Some(value)
                                        }
                                        "thread" => {
                                            current_event.thread_name =
                                                Some(value)
                                        }
                                        "timestamp" => {
                                            current_event.timestamp_millis =
                                                value.parse::<i64>().ok()
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            "log4j:Message" => {
                                in_message = true;
                                current_content = String::new();
                            }
                            "log4j:Throwable" => {
                                in_throwable = true;
                                current_content = String::new();
                            }
                            _ => {}
                        }
                    }
                    Ok(Event::End(e)) => match e.name().as_ref() {
                        "log4j:Message" => {
                            in_message = false;
                            current_event.message =
                                Some(current_content.clone());
                        }
                        "log4j:Throwable" => {
                            in_throwable = false;
                            current_event.throwable =
                                if current_content.is_empty() {
                                    None
                                } else {
                                    Some(current_content.clone())
                                };

                            let formatted_log =
                                Self::format_log4j_entry(&current_event);
                            if let Some(formatted) = formatted_log.as_deref() {
                                Process::append_to_log_file(
                                    log_file.as_ref(),
                                    formatted,
                                    false,
                                );

                                if let Some(ref throwable) =
                                    current_event.throwable
                                {
                                    Process::append_to_log_file(
                                        log_file.as_ref(),
                                        throwable,
                                        true,
                                    );
                                } else {
                                    Process::flush_log_file(log_file.as_ref());
                                }
                            }

                            Self::emit_log4j_event(
                                instance_id,
                                &current_event,
                                formatted_log.as_deref(),
                            );
                        }
                        "log4j:Event" => {
                            in_event = false;
                            if current_event.message.is_some()
                                && current_event.throwable.is_none()
                            {
                                let formatted_log =
                                    Self::format_log4j_entry(&current_event);
                                if let Some(formatted) =
                                    formatted_log.as_deref()
                                {
                                    Process::append_to_log_file(
                                        log_file.as_ref(),
                                        formatted,
                                        false,
                                    );
                                }

                                if let Some(timestamp_millis) =
                                    current_event.timestamp_millis
                                {
                                    let message = current_event
                                        .message
                                        .as_deref()
                                        .unwrap_or("")
                                        .trim();
                                    if let Err(e) =
                                        Self::maybe_handle_server_join_logging(
                                            instance_id,
                                            timestamp_millis,
                                            message,
                                            pool,
                                        )
                                        .await
                                    {
                                        tracing::error!(
                                            "Failed to handle server join logging: {e}"
                                        );
                                    }
                                }

                                Self::emit_log4j_event(
                                    instance_id,
                                    &current_event,
                                    formatted_log.as_deref(),
                                );
                            }
                        }
                        _ => {}
                    },
                    Ok(Event::Text(mut e)) => {
                        if in_message || in_throwable {
                            let text = e.xml11_content();
                            current_content.push_str(&text);
                        } else if !in_event
                            && !e.inplace_trim_end()
                            && !e.inplace_trim_start()
                        {
                            let text = e.xml11_content();
                            Process::append_to_log_file(
                                log_file.as_ref(),
                                &format!("{text}\n"),
                                false,
                            );
                            Self::emit_legacy_log(instance_id, &text);
                        }
                    }
                    Ok(Event::CData(e)) if in_message || in_throwable => {
                        let text = e.xml11_content();
                        current_content.push_str(&text);
                    }
                    _ => (),
                }

                buf.clear();
            }
        } else {
            let mut line = String::new();

            while let Ok(bytes_read) = buf_reader.read_line(&mut line).await {
                if bytes_read == 0 {
                    break; // End of stream
                }

                if !line.is_empty() {
                    Self::append_to_log_file(log_file.as_ref(), &line, false);
                    Self::emit_legacy_log(instance_id, line.trim_ascii_end());
                    if let Err(e) = Self::maybe_handle_old_server_join_logging(
                        instance_id,
                        line.trim_ascii_end(),
                        pool,
                    )
                    .await
                    {
                        tracing::error!(
                            "Failed to handle old server join logging: {e}"
                        );
                    }
                }

                line.clear();
            }
            Self::flush_log_file(log_file.as_ref());
        }
    }

    fn format_timestamp(timestamp_millis: Option<i64>) -> String {
        if let Some(timestamp_val) = timestamp_millis {
            let datetime_utc = if timestamp_val > i32::MAX as i64 {
                let secs = timestamp_val / 1000;
                let nsecs = ((timestamp_val % 1000) * 1_000_000) as u32;

                chrono::DateTime::<Utc>::from_timestamp(secs, nsecs)
                    .unwrap_or_default()
            } else {
                chrono::DateTime::<Utc>::from_timestamp_secs(timestamp_val)
                    .unwrap_or_default()
            };

            let datetime_local = datetime_utc.with_timezone(&chrono::Local);
            format!("[{}]", datetime_local.format("%H:%M:%S"))
        } else {
            "[??:??:??]".to_string()
        }
    }

    fn format_log4j_entry(event: &Log4jEvent) -> Option<String> {
        let message = event.message.as_ref()?;
        let thread = event.thread_name.as_deref().unwrap_or("");
        let level = event.level.as_deref().unwrap_or("");
        let logger = event.logger_name.as_deref().unwrap_or("");
        let formatted_time = Self::format_timestamp(event.timestamp_millis);

        Some(format!(
            "{} [{}] [{}{}]: {}\n",
            formatted_time,
            thread,
            if !logger.is_empty() {
                format!("{logger}/")
            } else {
                String::new()
            },
            level,
            message.trim()
        ))
    }

    fn emit_log4j_event(
        instance_id: &str,
        event: &Log4jEvent,
        formatted: Option<&str>,
    ) {
        if let Some(formatted) = formatted {
            push_log_line(instance_id, formatted.trim_end().to_string());
        }
        if let Some(ref throwable) = event.throwable {
            for line in throwable.lines().filter(|l| !l.is_empty()) {
                push_log_line(instance_id, line.to_string());
            }
        }

        #[cfg(feature = "tauri")]
        if LIVE_LOG_STREAM_ENABLED.load(Ordering::Relaxed) {
            let event_state = crate::EventState::get();
            let _ = event_state.send(crate::event::AppEvent::Log(LogPayload {
                instance_id: instance_id.to_string(),
                event: LogEvent::Log4j(event.clone()),
            }));
        }
        #[cfg(not(feature = "tauri"))]
        {
            let _ = (instance_id, event);
        }
    }

    fn emit_legacy_log(instance_id: &str, message: &str) {
        push_log_line(instance_id, message.to_string());

        #[cfg(feature = "tauri")]
        if LIVE_LOG_STREAM_ENABLED.load(Ordering::Relaxed) {
            let event_state = crate::EventState::get();
            let _ = event_state.send(crate::event::AppEvent::Log(LogPayload {
                instance_id: instance_id.to_string(),
                event: LogEvent::Legacy {
                    message: message.to_string(),
                },
            }));
        }
        #[cfg(not(feature = "tauri"))]
        {
            let _ = (instance_id, message);
        }
    }

    fn append_to_log_file(
        log_file: Option<&LogFileHandle>,
        line: &str,
        force_flush: bool,
    ) {
        if let Some(log_file) = log_file {
            log_file.write_entry(line, force_flush);
        }
    }

    fn flush_log_file(log_file: Option<&LogFileHandle>) {
        if let Some(log_file) = log_file {
            log_file.flush();
        }
    }

    async fn maybe_handle_server_join_logging(
        instance_id: &str,
        timestamp_millis: i64,
        message: &str,
        pool: &SqlitePool,
    ) -> crate::Result<()> {
        if !message.starts_with("Connecting to ") {
            return Ok(());
        }
        let timestamp = Utc
            .timestamp_opt(timestamp_millis / 1000, 0)
            .single()
            .context("failed to convert timestamp to DateTime")?;
        Self::parse_and_insert_server_join(
            instance_id,
            message,
            timestamp,
            pool,
        )
        .await
    }

    async fn maybe_handle_old_server_join_logging(
        instance_id: &str,
        line: &str,
        pool: &SqlitePool,
    ) -> crate::Result<()> {
        if let Some((timestamp, message)) = line.split_once(" [CLIENT] [INFO] ")
        {
            let timestamp =
                NaiveDateTime::parse_from_str(timestamp, "%Y-%m-%d %H:%M:%S")?
                    .and_local_timezone(chrono::Local)
                    .map(|x| x.to_utc())
                    .single()
                    .unwrap_or_else(Utc::now);
            Self::parse_and_insert_server_join(
                instance_id,
                message,
                timestamp,
                pool,
            )
            .await
        } else {
            Self::parse_and_insert_server_join(
                instance_id,
                line,
                Utc::now(),
                pool,
            )
            .await
        }
    }

    async fn parse_and_insert_server_join(
        instance_id: &str,
        message: &str,
        timestamp: DateTime<Utc>,
        pool: &SqlitePool,
    ) -> crate::Result<()> {
        let Some(host_port_string) = message.strip_prefix("Connecting to ")
        else {
            return Ok(());
        };
        let Some((host, port_string)) = host_port_string.rsplit_once(", ")
        else {
            return Ok(());
        };
        let Some(port) = port_string.parse::<u16>().ok() else {
            return Ok(());
        };

        crate::state::server_join_log::JoinLogEntry {
            instance_id: instance_id.to_owned(),
            host: host.to_string(),
            port,
            join_time: timestamp,
        }
        .upsert(pool)
        .await?;
        {
            let instance_id = instance_id.to_owned();
            let host = host.to_owned();
            tokio::spawn(async move {
                let _ = emit_instance(
                    &instance_id,
                    InstancePayloadType::ServerJoined {
                        host,
                        port,
                        timestamp: timestamp.to_rfc3339(),
                    },
                )
                .await;
            });
        }

        Ok(())
    }

    // Spawns a new child process and inserts it into the hashmap
    // Also, as the process ends, it spawns the follow-up process if it exists
    // By convention, ExitStatus is last command's exit status, and we exit on the first non-zero exit status
    #[allow(clippy::too_many_arguments)]
    async fn sequential_process_manager(
        instance_id: String,
        instance_path: String,
        post_exit_command: Option<String>,
        post_exit_env_vars: Vec<(String, String)>,
        uuid: Uuid,
        persisted_process: Option<(i64, i64)>,
        log_file: Option<LogFileHandle>,
        mut child: SandboxChild,
        mut kill_rx: tokio::sync::oneshot::Receiver<()>,
        exit_tx: tokio::sync::watch::Sender<Option<SandboxExitStatus>>,
        state: Arc<State>,
    ) -> crate::Result<()> {
        async fn update_playtime(
            last_updated_playtime: &mut Instant,
            instance_id: &str,
            force_update: bool,
            pool: &SqlitePool,
        ) {
            let elapsed = last_updated_playtime.elapsed().as_secs();
            if elapsed == 0 || (!force_update && elapsed < 60) {
                return;
            }

            if let Err(e) =
                crate::state::instances::commands::add_instance_recent_playtime(
                    instance_id,
                    elapsed,
                    pool,
                )
                .await
            {
                tracing::warn!(
                    "Failed to update playtime for instance {}: {}",
                    instance_id,
                    e
                );
            }
            *last_updated_playtime = Instant::now();
        }

        let mut last_updated_playtime = Instant::now();
        let mut playtime_interval =
            tokio::time::interval(Duration::from_secs(60));
        playtime_interval.tick().await;

        let maybe_exit = {
            let wait_fut = child.wait();
            tokio::pin!(wait_fut);
            let mut kill_rx_open = true;
            loop {
                tokio::select! {
                    res = &mut wait_fut => break Some(res.unwrap_or_default()),
                    res = &mut kill_rx, if kill_rx_open => match res {
                        Ok(()) => break None,
                        Err(_) => kill_rx_open = false,
                    },
                    _ = playtime_interval.tick() => {
                        update_playtime(
                            &mut last_updated_playtime,
                            &instance_id,
                            false,
                            &state.pool,
                        )
                        .await;
                    }
                }
            }
        };

        let mc_exit_status = match maybe_exit {
            Some(status) => status,
            None => {
                let _ = child.kill().await;
                child.wait().await.unwrap_or_default()
            }
        };

        let _ = exit_tx.send(Some(mc_exit_status));

        state.process_manager.remove(uuid);
        trim_log_buffer_and_evict_exited(&instance_id, &state);
        clear_persisted_process(&state.pool, persisted_process).await;
        crate::state::instances::watcher::resume_saves_watch(
            &instance_path,
            &state.file_watcher,
            &state.directories,
        )
        .await;
        let _ = emit_instance(&instance_id, InstancePayloadType::Synced).await;
        let sync_instance_id = instance_id.clone();
        tokio::spawn(async move {
            if let Err(error) =
                crate::api::instance::reconcile_instance_synced_options(
                    &sync_instance_id,
                )
                .await
            {
                tracing::warn!(
                    "Failed to reconcile synced options after closing {sync_instance_id}: {error}"
                );
            }
        });
        emit_process(
            &instance_id,
            uuid,
            ProcessPayloadType::Finished,
            "Exited process",
        )
        .await?;

        // Now fully complete- update playtime one last time
        update_playtime(
            &mut last_updated_playtime,
            &instance_id,
            true,
            &state.pool,
        )
        .await;

        // Publish play time update
        // Allow failure, it will be stored locally and sent next time
        // Sent in another thread as first call may take a couple seconds and hold up process ending
        let playtime_instance_id = instance_id.clone();
        tokio::spawn(async move {
            if let Err(e) =
                crate::api::instance::try_update_playtime_by_instance_id(
                    &playtime_instance_id,
                )
                .await
            {
                tracing::warn!(
                    "Failed to update playtime for instance {}: {}",
                    playtime_instance_id,
                    e
                );
            }
        });

        Process::append_to_log_file(
            log_file.as_ref(),
            &format!("\n# Process exited with status: {mc_exit_status}\n"),
            true,
        );
        drop(log_file);

        let _ = state
            .presence
            .discord_rpc
            .clear_to_default(true, &state.pool, &state.process_manager)
            .await;

        let _ = state.presence.friends_socket.update_status(None).await;

        #[cfg(feature = "tauri")]
        {
            if state.process_manager.get_all().is_empty() {
                let settings = crate::state::Settings::get(&state.pool).await?;
                if settings.refocus_on_game_close
                    || settings.hide_on_process_start
                {
                    crate::EventState::emit_game_restore_window(
                        settings.refocus_on_game_close,
                    )?;
                }
            }
        }

        if mc_exit_status.success() {
            // We do not wait on the post exist command to finish running! We let it spawn + run on its own.
            // This behaviour may be changed in the future
            if let Some(hook) = post_exit_command {
                let mut cmd = shlex::split(&hook)
                    .ok_or(ErrorKind::LauncherError(format!(
                        "invalid post-exit command {hook}",
                    )))?
                    .into_iter();

                if let Some(command) = cmd.next() {
                    let mut command = Command::new(command);
                    command.args(cmd).envs(post_exit_env_vars).current_dir(
                        state.directories.instances_dir().join(&instance_path),
                    );
                    command.spawn().map_err(IOError::from)?;
                }
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        LOG_BUFFER_CAPACITY, LOG_LINE_TRUNCATED_SUFFIX, LogRingBuffer,
        MAX_LOG_LINE_BYTES, running_process_start_times,
    };

    #[tokio::test]
    async fn reads_start_time_of_running_process() {
        let pid = i64::from(std::process::id());
        let start_times = running_process_start_times(vec![pid, i64::MAX])
            .await
            .unwrap();

        let started_at = start_times[&pid];
        let now = chrono::Utc::now().timestamp();
        assert!(started_at > 0 && started_at <= now);
        assert_eq!(start_times.len(), 1);
    }

    #[test]
    fn log_ring_buffer_truncates_long_ascii_and_multibyte_lines() {
        let mut buf = LogRingBuffer::new();
        let exact = "x".repeat(MAX_LOG_LINE_BYTES);
        let long_ascii = "y".repeat(MAX_LOG_LINE_BYTES + 128);
        let mut multibyte = "a".repeat(MAX_LOG_LINE_BYTES - 1);
        multibyte.push('😀');
        multibyte.push_str("tail");

        buf.push(exact.clone());
        buf.push(long_ascii);
        buf.push(multibyte);

        let lines = buf.get_all();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], exact);
        assert_eq!(
            lines[1],
            format!(
                "{}{LOG_LINE_TRUNCATED_SUFFIX}",
                "y".repeat(MAX_LOG_LINE_BYTES)
            )
        );
        assert_eq!(
            lines[2],
            format!(
                "{}{LOG_LINE_TRUNCATED_SUFFIX}",
                "a".repeat(MAX_LOG_LINE_BYTES - 1)
            )
        );
    }

    #[test]
    fn log_ring_buffer_evicts_oldest_at_capacity() {
        let mut buf = LogRingBuffer::new();
        let total = LOG_BUFFER_CAPACITY + 5;
        for i in 0..total {
            buf.push(i.to_string());
        }

        let lines = buf.get_all();
        let expected_last = (total - 1).to_string();
        assert_eq!(lines.len(), LOG_BUFFER_CAPACITY);
        assert_eq!(lines.first().map(String::as_str), Some("5"));
        assert_eq!(
            lines.last().map(String::as_str),
            Some(expected_last.as_str())
        );
    }
}
