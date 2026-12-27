use std::fmt::Write as _;
use std::io::{BufRead, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant, SystemTime};

use anyhow::bail;
use futures::TryFutureExt;
use serde::{Deserialize, Serialize};
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncSeekExt},
};

use crate::{
    ErrorKind, State,
    prelude::Credentials,
    util::io::{self, IOError},
};

pub use crate::util::redactions::CensoredString;

#[derive(Serialize, Debug)]
pub struct Logs {
    pub log_type: LogType,
    pub filename: String,
    pub age: u64,
    pub output: Option<CensoredString>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, Eq, PartialEq)]
pub enum LogType {
    InfoLog,
    CrashReport,
}

const LOG_COMPACTION_THRESHOLD: usize = 20;
const REDACTION_CREDENTIALS_TTL: Duration = Duration::from_secs(30);

static CACHED_CREDENTIALS: LazyLock<
    tokio::sync::RwLock<Option<(Instant, Arc<Vec<Credentials>>)>>,
> = LazyLock::new(|| tokio::sync::RwLock::new(None));

async fn get_cached_redaction_credentials(
    pool: &sqlx::SqlitePool,
) -> crate::Result<Arc<Vec<Credentials>>> {
    {
        let guard = CACHED_CREDENTIALS.read().await;
        if let Some((loaded_at, creds)) = guard.as_ref()
            && loaded_at.elapsed() < REDACTION_CREDENTIALS_TTL
        {
            return Ok(Arc::clone(creds));
        }
    }

    let creds = Arc::new(
        Credentials::get_all(pool)
            .await?
            .into_iter()
            .map(|x| x.1)
            .collect(),
    );
    *CACHED_CREDENTIALS.write().await =
        Some((Instant::now(), Arc::clone(&creds)));
    Ok(creds)
}

#[derive(Serialize, Debug)]
pub struct LatestLogCursor {
    pub cursor: u64,
    pub output: CensoredString,
    pub new_file: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct LogCompactionStats {
    compacted_runs: usize,
    compacted_lines: usize,
}

struct CompactedLog {
    output: String,
    stats: LogCompactionStats,
}

fn is_symlink_or_reparse_point(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x0400 != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn resolve_log_file_path(
    logs_folder: &Path,
    filename: &str,
) -> crate::Result<PathBuf> {
    if filename.is_empty()
        || filename.contains('\0')
        || filename.contains('/')
        || filename.contains('\\')
    {
        return Err(ErrorKind::InputError(format!(
            "invalid log filename: {filename}"
        ))
        .into());
    }

    let mut components = Path::new(filename).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => {}
        _ => {
            return Err(ErrorKind::InputError(format!(
                "invalid log filename: {filename}"
            ))
            .into());
        }
    }

    let candidate = logs_folder.join(filename);
    if logs_folder.exists() {
        match std::fs::symlink_metadata(&candidate) {
            Ok(meta) => {
                if is_symlink_or_reparse_point(&meta) {
                    return Err(ErrorKind::InputError(format!(
                        "refusing to access symlinked log file: {filename}"
                    ))
                    .into());
                }
                let canon_folder = std::fs::canonicalize(logs_folder)
                    .map_err(|e| IOError::with_path(e, logs_folder))?;
                let canon_candidate = std::fs::canonicalize(&candidate)
                    .map_err(|e| IOError::with_path(e, &candidate))?;
                if !canon_candidate.starts_with(&canon_folder) {
                    return Err(ErrorKind::InputError(format!(
                        "log file escapes logs directory: {filename}"
                    ))
                    .into());
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(IOError::with_path(err, &candidate).into());
            }
        }
    }

    Ok(candidate)
}

fn delete_log_files_in_dir(dir: &Path) -> crate::Result<()> {
    if !dir.exists() {
        return Ok(());
    }

    for entry in
        std::fs::read_dir(dir).map_err(|e| IOError::with_path(e, dir))?
    {
        let entry = entry.map_err(|e| IOError::with_path(e, dir))?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)
            .map_err(|e| IOError::with_path(e, &path))?;
        if is_symlink_or_reparse_point(&meta) || !meta.file_type().is_file() {
            continue;
        }
        let is_log_ext = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "log" | "txt" | "gz"
                )
            });
        if is_log_ext {
            std::fs::remove_file(&path)
                .map_err(|e| IOError::with_path(e, &path))?;
        }
    }

    Ok(())
}

async fn resolve_instance_path(
    instance: &str,
    state: &State,
) -> crate::Result<String> {
    sqlx::query_scalar!(
        "
        SELECT path
        FROM instances
        WHERE id = ? OR path = ?
        ORDER BY CASE WHEN id = ? THEN 0 ELSE 1 END
        LIMIT 1
        ",
        instance,
        instance,
        instance,
    )
    .fetch_optional(&state.pool)
    .await?
    .ok_or(
        ErrorKind::InputError(format!(
            "unknown instance id or path {instance}"
        ))
        .into(),
    )
}

fn split_line_ending(line: &str) -> (&str, &str) {
    if let Some(line) = line.strip_suffix("\r\n") {
        (line, "\r\n")
    } else if let Some(line) = line.strip_suffix('\n') {
        (line, "\n")
    } else if let Some(line) = line.strip_suffix('\r') {
        (line, "\r")
    } else {
        (line, "")
    }
}

fn push_compacted_log_run(
    output: &mut String,
    stats: &mut LogCompactionStats,
    line: &str,
    line_ending: &str,
    count: usize,
) {
    if count >= LOG_COMPACTION_THRESHOLD {
        output.push_str(line);
        let _ = write!(output, " (x{count} times - compacted by Modrinth App)");
        output.push_str(line_ending);
        stats.compacted_runs += 1;
        stats.compacted_lines += count;
    } else {
        for _ in 0..count {
            output.push_str(line);
            output.push_str(line_ending);
        }
    }
}

fn read_compacted_log<R: BufRead>(
    reader: &mut R,
) -> std::io::Result<CompactedLog> {
    let mut output = String::new();
    let mut stats = LogCompactionStats::default();
    let mut buffer = Vec::new();
    let mut current_line: Option<String> = None;
    let mut current_line_ending = String::new();
    let mut current_count = 0usize;

    loop {
        buffer.clear();
        let bytes_read = reader.read_until(b'\n', &mut buffer)?;
        if bytes_read == 0 {
            break;
        }

        let line = String::from_utf8_lossy(&buffer);
        let (line, line_ending) = split_line_ending(&line);

        match current_line.as_deref() {
            Some(current) if current == line => {
                current_count += 1;
                if current_line_ending.is_empty() && !line_ending.is_empty() {
                    current_line_ending = line_ending.to_string();
                }
            }
            _ => {
                if let Some(current) = current_line.take() {
                    push_compacted_log_run(
                        &mut output,
                        &mut stats,
                        &current,
                        &current_line_ending,
                        current_count,
                    );
                }

                current_line = Some(line.to_string());
                current_line_ending = line_ending.to_string();
                current_count = 1;
            }
        }
    }

    if let Some(current) = current_line {
        push_compacted_log_run(
            &mut output,
            &mut stats,
            &current,
            &current_line_ending,
            current_count,
        );
    }

    Ok(CompactedLog { output, stats })
}

fn compact_duplicate_lines(input: &str) -> CompactedLog {
    let mut reader = std::io::Cursor::new(input.as_bytes());
    read_compacted_log(&mut reader)
        .expect("compacting an in-memory log should not fail")
}

fn format_count(count: usize) -> String {
    let raw = count.to_string();
    let mut formatted = String::with_capacity(raw.len() + raw.len() / 3);
    for (index, character) in raw.chars().enumerate() {
        if index > 0 && (raw.len() - index).is_multiple_of(3) {
            formatted.push(',');
        }
        formatted.push(character);
    }
    formatted
}

async fn maybe_emit_log_compaction_warning(
    file_name: &str,
    stats: LogCompactionStats,
) {
    if stats.compacted_runs == 0 {
        return;
    }

    let _ = crate::event::emit::emit_warning(&format!(
        "Modrinth App has compacted {} repeated log lines in {} before displaying it for performance reasons.",
        format_count(stats.compacted_lines),
        file_name,
    ))
    .await;
}

impl Logs {
    async fn build(
        log_type: LogType,
        age: SystemTime,
        instance_path: &str,
        filename: String,
        clear_contents: Option<bool>,
    ) -> crate::Result<Self> {
        Ok(Self {
            log_type,
            age: age
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_else(|_| std::time::Duration::from_secs(0))
                .as_secs(),
            output: if clear_contents.unwrap_or(false) {
                None
            } else {
                let state = State::get().await?;
                Some(
                    get_output_by_filename_from_path(
                        &state,
                        instance_path,
                        log_type,
                        &filename,
                    )
                    .await?,
                )
            },
            filename,
        })
    }
}

#[tracing::instrument]
pub async fn get_logs_from_type(
    instance_id: &str,
    log_type: LogType,
    clear_contents: Option<bool>,
    logs: &mut Vec<crate::Result<Logs>>,
) -> crate::Result<()> {
    let state = State::get().await?;
    let instance_path = resolve_instance_path(instance_id, &state).await?;

    let logs_folder = match log_type {
        LogType::InfoLog => state.directories.instance_logs_dir(&instance_path),
        LogType::CrashReport => {
            state.directories.crash_reports_dir(&instance_path)
        }
    };

    if logs_folder.exists() {
        for entry in std::fs::read_dir(&logs_folder)
            .map_err(|e| IOError::with_path(e, &logs_folder))?
        {
            let entry: std::fs::DirEntry =
                entry.map_err(|e| IOError::with_path(e, &logs_folder))?;
            let age = entry
                .metadata()?
                .created()
                .unwrap_or(SystemTime::UNIX_EPOCH);
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            if let Some(file_name) = path.file_name() {
                let file_name = file_name.to_string_lossy().to_string();
                logs.push(
                    Logs::build(
                        log_type,
                        age,
                        &instance_path,
                        file_name,
                        clear_contents,
                    )
                    .await,
                );
            }
        }
    }
    Ok(())
}

#[tracing::instrument]
pub async fn get_logs(
    instance_id: &str,
    clear_contents: Option<bool>,
) -> crate::Result<Vec<Logs>> {
    let mut logs = Vec::new();
    get_logs_from_type(
        instance_id,
        LogType::InfoLog,
        clear_contents,
        &mut logs,
    )
    .await?;
    get_logs_from_type(
        instance_id,
        LogType::CrashReport,
        clear_contents,
        &mut logs,
    )
    .await?;

    let mut logs = logs.into_iter().collect::<crate::Result<Vec<Logs>>>()?;
    logs.sort_by(|a, b| b.age.cmp(&a.age).then(b.filename.cmp(&a.filename)));
    Ok(logs)
}

#[tracing::instrument]
pub async fn get_logs_by_filename(
    instance_id: &str,
    log_type: LogType,
    filename: String,
) -> crate::Result<Logs> {
    let state = State::get().await?;
    let instance_path = resolve_instance_path(instance_id, &state).await?;

    let logs_folder = match log_type {
        LogType::InfoLog => state.directories.instance_logs_dir(&instance_path),
        LogType::CrashReport => {
            state.directories.crash_reports_dir(&instance_path)
        }
    };
    let path = resolve_log_file_path(&logs_folder, &filename)?;

    let metadata = std::fs::metadata(&path)?;
    let age = metadata.created().unwrap_or(SystemTime::UNIX_EPOCH);

    Logs::build(log_type, age, &instance_path, filename, Some(true)).await
}

async fn get_output_by_filename_from_path(
    state: &State,
    instance_path: &str,
    log_type: LogType,
    file_name: &str,
) -> crate::Result<CensoredString> {
    let logs_folder = match log_type {
        LogType::InfoLog => state.directories.instance_logs_dir(instance_path),
        LogType::CrashReport => {
            state.directories.crash_reports_dir(instance_path)
        }
    };

    let path = resolve_log_file_path(&logs_folder, file_name)?;

    let credentials = get_cached_redaction_credentials(&state.pool).await?;

    if let Some(ext) = path.extension() {
        if ext == "gz" {
            let file = std::fs::File::open(&path)
                .map_err(|e| IOError::with_path(e, &path))?;
            let gz =
                flate2::read::GzDecoder::new(std::io::BufReader::new(file));
            let mut reader = std::io::BufReader::new(gz);
            let compacted = read_compacted_log(&mut reader)
                .map_err(|e| IOError::with_path(e, &path))?;
            maybe_emit_log_compaction_warning(file_name, compacted.stats).await;
            return Ok(CensoredString::censor(compacted.output, &credentials));
        } else if ext == "log" || ext == "txt" {
            let file = std::fs::File::open(&path)
                .map_err(|e| IOError::with_path(e, &path))?;
            let mut reader = std::io::BufReader::new(file);
            let compacted = read_compacted_log(&mut reader)
                .map_err(|e| IOError::with_path(e, &path))?;
            maybe_emit_log_compaction_warning(file_name, compacted.stats).await;
            return Ok(CensoredString::censor(compacted.output, &credentials));
        }
    }
    bail!("file extension not supported {}", path.display())
}

#[tracing::instrument]
pub async fn get_output_by_filename(
    instance_id: &str,
    log_type: LogType,
    file_name: &str,
) -> crate::Result<CensoredString> {
    let state = State::get().await?;
    let instance_path = resolve_instance_path(instance_id, &state).await?;
    get_output_by_filename_from_path(
        &state,
        &instance_path,
        log_type,
        file_name,
    )
    .await
}

#[tracing::instrument]
pub async fn delete_logs(instance_id: &str) -> crate::Result<()> {
    let state = State::get().await?;
    let instance_path = resolve_instance_path(instance_id, &state).await?;

    let logs_folder = state.directories.instance_logs_dir(&instance_path);
    let crash_reports_folder =
        state.directories.crash_reports_dir(&instance_path);

    tokio::task::spawn_blocking(move || {
        delete_log_files_in_dir(&logs_folder)?;
        delete_log_files_in_dir(&crash_reports_folder)?;
        Ok::<(), crate::Error>(())
    })
    .await
    .map_err(|e| anyhow::anyhow!("log deletion task failed: {e}"))??;

    Ok(())
}

#[tracing::instrument]
pub async fn delete_logs_by_filename(
    instance_id: &str,
    log_type: LogType,
    filename: &str,
) -> crate::Result<()> {
    let state = State::get().await?;
    let instance_path = resolve_instance_path(instance_id, &state).await?;

    let logs_folder = match log_type {
        LogType::InfoLog => state.directories.instance_logs_dir(&instance_path),
        LogType::CrashReport => {
            state.directories.crash_reports_dir(&instance_path)
        }
    };

    let path = resolve_log_file_path(&logs_folder, filename)?;
    io::remove_file(&path).await?;
    Ok(())
}

#[tracing::instrument]
pub async fn get_live_log_buffer(
    instance_id: &str,
) -> crate::Result<CensoredString> {
    let state = State::get().await?;
    let lines = crate::state::get_log_buffer(instance_id);
    let joined = lines.join("\n");
    let compacted = compact_duplicate_lines(&joined);

    let credentials = get_cached_redaction_credentials(&state.pool).await?;
    maybe_emit_log_compaction_warning("live log", compacted.stats).await;
    Ok(CensoredString::censor(compacted.output, &credentials))
}

pub fn clear_live_log_buffer(instance_id: &str) {
    crate::state::remove_log_buffer(instance_id);
}

#[tracing::instrument]
pub async fn get_latest_log_cursor(
    instance_id: &str,
    cursor: u64, // 0 to start at beginning of file
) -> crate::Result<LatestLogCursor> {
    get_generic_live_log_cursor(instance_id, "launcher_log.txt", cursor).await
}

#[tracing::instrument]
pub async fn get_generic_live_log_cursor(
    instance_id: &str,
    log_file_name: &str,
    mut cursor: u64, // 0 to start at beginning of file
) -> crate::Result<LatestLogCursor> {
    let state = State::get().await?;
    let instance_path = resolve_instance_path(instance_id, &state).await?;
    let logs_folder = state.directories.instance_logs_dir(&instance_path);
    let path = resolve_log_file_path(&logs_folder, log_file_name)?;
    if !path.exists() {
        // Allow silent failure if latest.log doesn't exist (as the instance may have been launched, but not yet created the file)
        return Ok(LatestLogCursor {
            cursor: 0,
            new_file: false,
            output: CensoredString::default(),
        });
    }

    let mut file = File::open(&path)
        .await
        .map_err(|e| IOError::with_path(e, &path))?;
    let metadata = file
        .metadata()
        .await
        .map_err(|e| IOError::with_path(e, &path))?;

    let mut new_file = false;
    if cursor > metadata.len() {
        // Cursor is greater than file length, reset cursor to 0
        // Likely cause is that the file was rotated while the log was being read
        cursor = 0;
        new_file = true;
    }

    let mut buffer = Vec::new();
    file.seek(SeekFrom::Start(cursor))
        .map_err(|e| IOError::with_path(e, &path))
        .await?; // Seek to cursor
    let bytes_read = file
        .read_to_end(&mut buffer)
        .map_err(|e| IOError::with_path(e, &path))
        .await?; // Read to end of file
    let output = String::from_utf8_lossy(&buffer); // Convert to String
    let compacted = compact_duplicate_lines(&output);
    let cursor = cursor + bytes_read as u64; // Update cursor

    let credentials = get_cached_redaction_credentials(&state.pool).await?;
    maybe_emit_log_compaction_warning(log_file_name, compacted.stats).await;
    let output = CensoredString::censor(compacted.output, &credentials);
    Ok(LatestLogCursor {
        cursor,
        new_file,
        output,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_log_file_path_rejects_traversal_and_invalid_names() {
        let dir = tempfile::tempdir().unwrap();
        let invalid = [
            "../app.db",
            "..\\secret.txt",
            "sub/latest.log",
            "/etc/passwd",
            "",
            ".",
            "..",
            "a\0b.log",
        ];

        for name in invalid {
            assert!(
                resolve_log_file_path(dir.path(), name).is_err(),
                "expected rejection for {name:?}"
            );
        }
    }

    #[test]
    fn resolve_log_file_path_accepts_valid_filenames() {
        let dir = tempfile::tempdir().unwrap();
        let valid = [
            "latest.log",
            "2026-12-27-1.log.gz",
            "crash-2026-12-27.txt",
        ];

        for name in valid {
            let resolved = resolve_log_file_path(dir.path(), name).unwrap();
            assert_eq!(resolved, dir.path().join(name));
        }
    }

    #[test]
    fn delete_log_files_in_dir_removes_only_log_files() {
        let dir = tempfile::tempdir().unwrap();
        let log_file = dir.path().join("latest.log");
        let txt_file = dir.path().join("crash.txt");
        let gz_file = dir.path().join("old.log.gz");
        let json_file = dir.path().join("meta.json");
        let dat_file = dir.path().join("state.dat");
        let subdir = dir.path().join("nested");
        let nested_log = subdir.join("keep.log");

        std::fs::create_dir(&subdir).unwrap();
        std::fs::write(&log_file, b"log").unwrap();
        std::fs::write(&txt_file, b"txt").unwrap();
        std::fs::write(&gz_file, b"gz").unwrap();
        std::fs::write(&json_file, b"{}").unwrap();
        std::fs::write(&dat_file, b"dat").unwrap();
        std::fs::write(&nested_log, b"nested").unwrap();

        delete_log_files_in_dir(dir.path()).unwrap();

        assert!(!log_file.exists());
        assert!(!txt_file.exists());
        assert!(!gz_file.exists());
        assert!(json_file.exists());
        assert!(dat_file.exists());
        assert!(subdir.is_dir());
        assert!(nested_log.exists());
    }
}
