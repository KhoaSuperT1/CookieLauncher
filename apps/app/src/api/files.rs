use crate::api::Result;
use anyhow::{Context, anyhow};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use tauri::{Manager, Runtime};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_fs::FsExt;
use tauri_plugin_http::reqwest;
use theseus::ErrorKind;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

const MAX_DROPPED_PATHS: usize = 256;
const MAX_DRAGGED_FILE_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Default)]
struct DroppedPathsInner {
    order: VecDeque<PathBuf>,
    set: HashSet<PathBuf>,
}

#[derive(Default)]
pub struct DroppedPaths(Mutex<DroppedPathsInner>);

impl DroppedPaths {
    fn record(&self, path: PathBuf) {
        let mut inner = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if inner.set.contains(&path) {
            return;
        }
        while inner.order.len() >= MAX_DROPPED_PATHS {
            if let Some(evicted) = inner.order.pop_front() {
                inner.set.remove(&evicted);
            }
        }
        inner.order.push_back(path.clone());
        inner.set.insert(path);
    }

    fn contains(&self, path: &Path) -> bool {
        let inner = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        inner.set.contains(path)
    }

    fn clear(&self) {
        let mut inner = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        inner.order.clear();
        inner.set.clear();
    }
}

pub fn init<R: Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("files")
        .setup(|app, _| {
            app.manage(ExternalSaveSessions::default());
            app.manage(LocalUploads::default());
            app.manage(DroppedPaths::default());
            Ok(())
        })
        .on_event(|app, event| match event {
            tauri::RunEvent::WindowEvent {
                event:
                    tauri::WindowEvent::DragDrop(
                        tauri::DragDropEvent::Enter { paths, .. }
                        | tauri::DragDropEvent::Drop { paths, .. },
                    ),
                ..
            } => {
                let dropped = app.state::<DroppedPaths>();
                for path in paths {
                    if let Ok(canonical) = std::fs::canonicalize(path) {
                        dropped.record(canonical);
                    }
                }
            }
            tauri::RunEvent::WindowEvent {
                label,
                event: tauri::WindowEvent::Destroyed,
                ..
            } => {
                app.state::<DroppedPaths>().clear();
                app.state::<ExternalSaveSessions>().0.retain(|_, session| {
                    if &session.window_label == label {
                        session.cancel.cancel();
                        false
                    } else {
                        true
                    }
                });
                app.state::<LocalUploads>().0.retain(|_, upload| {
                    if &upload.window_label == label {
                        upload.cancel.cancel();
                        false
                    } else {
                        true
                    }
                });
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            file_extract_zip,
            file_save_as,
            files_select_external,
            files_save_external,
            files_release_external,
            file_read_dragged_file,
            file_local_info,
            file_upload_local,
            file_cancel_local_upload,
            file_list,
            file_read,
            file_write,
            file_create_directory,
            file_rename,
            file_delete,
        ])
        .build()
}

#[derive(Serialize)]
pub struct ExtractDryRunResult {
    modpack_name: Option<String>,
    conflicting_files: Vec<String>,
}

async fn validate_readable_local_path<R: Runtime>(
    app: &tauri::AppHandle<R>,
    path: &Path,
) -> Result<(PathBuf, u64)> {
    let target = path.to_path_buf();
    let app_roots = theseus::State::get_if_initialized().map(|state| {
        [
            state.directories.settings_dir.clone(),
            state.directories.instances_dir(),
            state.directories.caches_dir(),
        ]
    });
    let (canonical, file_len, in_app_dir) = tokio::task::spawn_blocking(move || {
        let canonical = std::fs::canonicalize(&target)?;
        let metadata = std::fs::metadata(&canonical)?;
        if !metadata.is_file() {
            return Err(anyhow!("path is not a file"));
        }
        let in_app_dir = app_roots.is_some_and(|roots| {
            roots.iter().any(|root| {
                std::fs::canonicalize(root)
                    .is_ok_and(|canonical_root| canonical.starts_with(canonical_root))
            })
        });
        Ok((canonical, metadata.len(), in_app_dir))
    })
    .await
    .context("failed to validate local path")??;

    if in_app_dir
        || app.fs_scope().is_allowed(&canonical)
        || app.state::<DroppedPaths>().contains(&canonical)
    {
        Ok((canonical, file_len))
    } else {
        Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "Path is outside the permitted scope",
        )
        .into())
    }
}

#[tauri::command]
pub async fn file_read_dragged_file<R: Runtime>(
    app: tauri::AppHandle<R>,
    path: String,
) -> Result<tauri::ipc::Response> {
    let (canonical, size) =
        validate_readable_local_path(&app, Path::new(&path)).await?;
    if size > MAX_DRAGGED_FILE_BYTES {
        return Err(anyhow!(
            "file exceeds maximum size of {MAX_DRAGGED_FILE_BYTES} bytes"
        )
        .into());
    }
    let file = tokio::fs::File::open(&canonical).await?;
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(MAX_DRAGGED_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .await?;
    if bytes.len() as u64 > MAX_DRAGGED_FILE_BYTES {
        return Err(anyhow!(
            "file exceeds maximum size of {MAX_DRAGGED_FILE_BYTES} bytes"
        )
        .into());
    }
    Ok(tauri::ipc::Response::new(bytes))
}

#[derive(Serialize)]
pub struct LocalFileInfo {
    name: String,
    size: u64,
}

#[tauri::command]
pub async fn file_local_info<R: Runtime>(
    app: tauri::AppHandle<R>,
    path: String,
) -> Result<LocalFileInfo> {
    let (canonical, size) =
        validate_readable_local_path(&app, Path::new(&path)).await?;
    let name = canonical
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    Ok(LocalFileInfo { name, size })
}

#[derive(Default)]
pub struct LocalUploads(dashmap::DashMap<String, LocalUpload>);

struct LocalUpload {
    window_label: String,
    cancel: CancellationToken,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalUploadRequest {
    url: String,
    #[serde(default)]
    headers: HashMap<String, String>,
    path: PathBuf,
    file_name: Option<String>,
    multipart_field: Option<String>,
}

#[derive(Serialize, Clone, Copy)]
pub struct LocalUploadProgress {
    loaded: u64,
    total: u64,
}

#[derive(Serialize)]
pub struct LocalUploadResponse {
    status: u16,
    body: String,
}

pub(crate) fn is_loopback_host(host: Option<&str>) -> bool {
    let Some(host) = host else {
        return false;
    };
    host.eq_ignore_ascii_case("localhost")
        || host == "127.0.0.1"
        || host == "::1"
        || host == "[::1]"
}

#[tauri::command]
pub async fn file_upload_local<R: Runtime>(
    app: tauri::AppHandle<R>,
    window: tauri::Window<R>,
    state: tauri::State<'_, LocalUploads>,
    upload_id: String,
    request: LocalUploadRequest,
    on_progress: tauri::ipc::Channel<LocalUploadProgress>,
) -> Result<LocalUploadResponse> {
    let url = url::Url::parse(&request.url)?;
    let allowed_scheme = url.scheme() == "https"
        || (cfg!(debug_assertions)
            && url.scheme() == "http"
            && is_loopback_host(url.host_str()));
    if !allowed_scheme {
        return Err(anyhow!("Upload URL must use HTTPS").into());
    }
    let (canonical_path, _) =
        validate_readable_local_path(&app, &request.path).await?;
    let cancel = CancellationToken::new();
    state.0.insert(
        upload_id.clone(),
        LocalUpload {
            window_label: window.label().to_string(),
            cancel: cancel.clone(),
        },
    );

    let mut last_progress: Option<Instant> = None;
    let upload = theseus::upload::upload_local_file(
        theseus::upload::LocalFileUpload {
            url,
            headers: request.headers.into_iter().collect(),
            path: canonical_path,
            file_name: request.file_name,
            multipart_field: request.multipart_field,
        },
        move |loaded, total| {
            if loaded == total
                || last_progress.is_none_or(|last| {
                    last.elapsed() >= Duration::from_millis(100)
                })
            {
                let _ = on_progress.send(LocalUploadProgress { loaded, total });
                last_progress = Some(Instant::now());
            }
        },
    );

    let result: Result<theseus::upload::UploadResponse> = tokio::select! {
        _ = cancel.cancelled() => Err(anyhow!("Upload cancelled").into()),
        result = upload => result.map_err(Into::into),
    };
    state.0.remove(&upload_id);

    let response = result?;
    Ok(LocalUploadResponse {
        status: response.status,
        body: response.body,
    })
}

#[tauri::command]
pub async fn file_cancel_local_upload<R: Runtime>(
    window: tauri::Window<R>,
    state: tauri::State<'_, LocalUploads>,
    upload_id: String,
) -> Result<()> {
    if let Some((_, upload)) = state.0.remove_if(&upload_id, |_, upload| {
        upload.window_label == window.label()
    }) {
        upload.cancel.cancel();
    }
    Ok(())
}

pub(crate) fn extract_raw_body<'a>(
    request: &'a tauri::ipc::Request<'_>,
) -> Result<&'a [u8]> {
    match request.body() {
        tauri::ipc::InvokeBody::Raw(bytes) => Ok(bytes.as_slice()),
        tauri::ipc::InvokeBody::Json(_) => Err(ErrorKind::InputError(
            "expected raw binary request body".to_string(),
        )
        .into()),
    }
}

pub(crate) fn decode_header(
    request: &tauri::ipc::Request<'_>,
    name: &str,
) -> Result<String> {
    let value = request
        .headers()
        .get(name)
        .ok_or_else(|| {
            ErrorKind::InputError(format!("missing required header: {name}"))
        })?
        .to_str()
        .map_err(|_| {
            ErrorKind::InputError(format!("invalid header encoding: {name}"))
        })?;
    urlencoding::decode(value)
        .map(std::borrow::Cow::into_owned)
        .map_err(|_| {
            ErrorKind::InputError(format!(
                "invalid percent-encoding in header: {name}"
            ))
            .into()
        })
}

#[tauri::command]
pub async fn file_extract_zip(
    instance_id: &str,
    file_path: &str,
    override_conflicts: bool,
    dry_run: bool,
) -> Result<Option<ExtractDryRunResult>> {
    Ok(theseus::instance::extract_instance_zip(
        instance_id,
        file_path,
        override_conflicts,
        dry_run,
    )
    .await?
    .map(|conflicting_files| ExtractDryRunResult {
        modpack_name: None,
        conflicting_files,
    }))
}

#[tauri::command]
pub async fn file_list(
    instance_id: &str,
    path: &str,
) -> Result<Vec<theseus::instance::InstanceFileItem>> {
    Ok(theseus::instance::list_instance_files(instance_id, path).await?)
}

#[tauri::command]
pub async fn file_read(
    instance_id: &str,
    path: &str,
) -> Result<tauri::ipc::Response> {
    Ok(tauri::ipc::Response::new(
        theseus::instance::read_instance_file(instance_id, path).await?,
    ))
}

#[tauri::command]
pub async fn file_write(request: tauri::ipc::Request<'_>) -> Result<()> {
    let instance_id = decode_header(&request, "x-instance-id")?;
    let path = decode_header(&request, "x-path")?;
    let create_only = match decode_header(&request, "x-create-only")?.as_str() {
        "1" => true,
        "0" => false,
        _ => {
            return Err(ErrorKind::InputError(
                "invalid x-create-only header".to_string(),
            )
            .into());
        }
    };
    let bytes = extract_raw_body(&request)?;
    Ok(theseus::instance::write_instance_file(
        &instance_id,
        &path,
        bytes,
        create_only,
    )
    .await?)
}

#[tauri::command]
pub async fn file_create_directory(
    instance_id: &str,
    path: &str,
) -> Result<()> {
    Ok(theseus::instance::create_instance_directory(instance_id, path).await?)
}

#[tauri::command]
pub async fn file_rename(
    instance_id: &str,
    source: &str,
    destination: &str,
) -> Result<()> {
    Ok(theseus::instance::rename_instance_file(
        instance_id,
        source,
        destination,
    )
    .await?)
}

#[tauri::command]
pub async fn file_delete(
    instance_id: &str,
    path: &str,
    recursive: bool,
) -> Result<()> {
    Ok(
        theseus::instance::delete_instance_file(instance_id, path, recursive)
            .await?,
    )
}

#[tauri::command]
pub async fn file_save_as<R: Runtime>(
    app: tauri::AppHandle<R>,
    instance_id: &str,
    file_path: &str,
) -> Result<()> {
    let source = std::path::Path::new(file_path);
    let file_name = source
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();

    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_file_name(&file_name)
        .save_file(|path| {
            let _ = tx.send(path);
        });

    if let Some(dest) = rx.await.unwrap_or(None) {
        let dest_path =
            std::path::PathBuf::try_from(dest).context("invalid save path")?;
        theseus::instance::save_instance_file_as(
            instance_id,
            file_path,
            &dest_path,
        )
        .await?;
    }

    Ok(())
}

#[derive(Default)]
pub struct ExternalSaveSessions(
    dashmap::DashMap<String, Arc<ExternalSaveSession>>,
);

struct ExternalSaveSession {
    window_label: String,
    path: PathBuf,
    lock: tokio::sync::Mutex<()>,
    cancel: CancellationToken,
}

#[derive(Deserialize)]
pub struct ExternalSaveFilter {
    name: String,
    extensions: Vec<String>,
}

#[derive(Deserialize)]
pub struct ExternalSaveRequest {
    url: String,
    #[serde(default)]
    headers: HashMap<String, String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSaveProgress {
    stage: &'static str,
    downloaded_bytes: u64,
    total_bytes: Option<u64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSaveError {
    message: String,
    status_code: Option<u16>,
}

impl ExternalSaveError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            status_code: None,
        }
    }
}

impl From<std::io::Error> for ExternalSaveError {
    fn from(error: std::io::Error) -> Self {
        Self::new(error.to_string())
    }
}

impl From<reqwest::Error> for ExternalSaveError {
    fn from(error: reqwest::Error) -> Self {
        Self {
            status_code: error.status().map(|status| status.as_u16()),
            message: error.without_url().to_string(),
        }
    }
}

fn external_save_session<R: Runtime>(
    window: &tauri::Window<R>,
    state: &ExternalSaveSessions,
    save_id: &str,
) -> std::result::Result<Arc<ExternalSaveSession>, ExternalSaveError> {
    state
        .0
        .get(save_id)
        .filter(|session| session.window_label == window.label())
        .map(|session| Arc::clone(session.value()))
        .ok_or_else(|| ExternalSaveError::new("Unknown save session"))
}

#[tauri::command]
pub async fn files_select_external<R: Runtime>(
    window: tauri::Window<R>,
    state: tauri::State<'_, ExternalSaveSessions>,
    filename: String,
    filter: Option<ExternalSaveFilter>,
) -> std::result::Result<Option<String>, ExternalSaveError> {
    let file_name = filename
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or("download");
    let mut dialog = window.dialog().file().set_file_name(file_name);
    if let Some(filter) = filter {
        let extensions: Vec<&str> =
            filter.extensions.iter().map(String::as_str).collect();
        dialog = dialog.add_filter(filter.name, &extensions);
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    dialog.save_file(|path| {
        let _ = tx.send(path);
    });
    let Some(destination) = rx.await.unwrap_or(None) else {
        return Ok(None);
    };
    let path = PathBuf::try_from(destination)
        .map_err(|error| ExternalSaveError::new(error.to_string()))?;
    let save_id = uuid::Uuid::new_v4().to_string();
    state.0.insert(
        save_id.clone(),
        Arc::new(ExternalSaveSession {
            window_label: window.label().to_string(),
            path,
            lock: tokio::sync::Mutex::new(()),
            cancel: CancellationToken::new(),
        }),
    );
    Ok(Some(save_id))
}

struct ExternalSaveCleanupGuard<'a> {
    sessions: &'a ExternalSaveSessions,
    save_id: &'a str,
}

impl Drop for ExternalSaveCleanupGuard<'_> {
    fn drop(&mut self) {
        self.sessions.0.remove(self.save_id);
    }
}

fn external_save_client() -> std::result::Result<&'static reqwest::Client, reqwest::Error> {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client);
    }
    let built = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .read_timeout(Duration::from_secs(60))
        .build()?;
    Ok(CLIENT.get_or_init(|| built))
}

#[tauri::command]
pub async fn files_save_external<R: Runtime>(
    window: tauri::Window<R>,
    state: tauri::State<'_, ExternalSaveSessions>,
    save_id: String,
    request: ExternalSaveRequest,
    on_progress: tauri::ipc::Channel<ExternalSaveProgress>,
) -> std::result::Result<String, ExternalSaveError> {
    let session = external_save_session(&window, &state, &save_id)?;
    let _cleanup_guard = ExternalSaveCleanupGuard {
        sessions: &state,
        save_id: &save_id,
    };
    let url = url::Url::parse(&request.url)
        .map_err(|_| ExternalSaveError::new("Invalid download URL"))?;
    let allowed_scheme = url.scheme() == "https"
        || (cfg!(debug_assertions)
            && url.scheme() == "http"
            && is_loopback_host(url.host_str()));
    if !allowed_scheme {
        return Err(ExternalSaveError::new("Download URL must use HTTPS"));
    }
    tokio::select! {
        _ = session.cancel.cancelled() => Err(ExternalSaveError::new("Download cancelled")),
        result = async {
            let _lock = session.lock.lock().await;
            let _ = on_progress.send(ExternalSaveProgress {
                stage: "waiting",
                downloaded_bytes: 0,
                total_bytes: None,
            });
            let client = external_save_client()?;
            let mut download = client.get(url);
            for (name, value) in request.headers {
                download = download.header(name, value);
            }
            let mut response = download.send().await?.error_for_status()?;
            let total_bytes = response.content_length();
            let mut downloaded_bytes = 0;
            let mut last_progress = Instant::now();
            let _ = on_progress.send(ExternalSaveProgress {
                stage: "downloading",
                downloaded_bytes,
                total_bytes,
            });
            let parent = session
                .path
                .parent()
                .ok_or_else(|| ExternalSaveError::new("Invalid save destination"))?
                .to_path_buf();
            let temporary = tokio::task::spawn_blocking(move || {
                tempfile::NamedTempFile::new_in(parent)
            })
            .await
            .map_err(|error| ExternalSaveError::new(error.to_string()))??;
            let (file, temporary_path) = temporary.into_parts();
            let mut file = tokio::fs::File::from_std(file);
            while let Some(chunk) = response.chunk().await? {
                file.write_all(&chunk).await?;
                downloaded_bytes += chunk.len() as u64;
                if last_progress.elapsed() >= Duration::from_millis(200) {
                    let _ = on_progress.send(ExternalSaveProgress {
                        stage: "downloading",
                        downloaded_bytes,
                        total_bytes,
                    });
                    last_progress = Instant::now();
                }
            }
            let _ = on_progress.send(ExternalSaveProgress {
                stage: "saving",
                downloaded_bytes,
                total_bytes,
            });
            file.flush().await?;
            file.sync_all().await?;
            drop(file);
            let dest_path = session.path.clone();
            tokio::task::spawn_blocking(move || {
                temporary_path
                    .persist(&dest_path)
                    .map_err(|error| error.error)
            })
            .await
            .map_err(|error| ExternalSaveError::new(error.to_string()))??;
            Ok(session
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string())
        } => result,
    }
}

#[tauri::command]
pub async fn files_release_external<R: Runtime>(
    window: tauri::Window<R>,
    state: tauri::State<'_, ExternalSaveSessions>,
    save_id: String,
) -> std::result::Result<(), ExternalSaveError> {
    let session = external_save_session(&window, &state, &save_id)?;
    session.cancel.cancel();
    state.0.remove(&save_id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropped_paths_records_dedups_evicts_fifo_and_clears() {
        let dropped = DroppedPaths::default();
        for i in 0..MAX_DROPPED_PATHS {
            dropped.record(PathBuf::from(format!("file-{i}")));
        }
        assert!(dropped.contains(Path::new("file-0")));
        assert!(dropped.contains(Path::new(&format!(
            "file-{}",
            MAX_DROPPED_PATHS - 1
        ))));

        dropped.record(PathBuf::from("file-0"));
        {
            let inner = dropped.0.lock().unwrap_or_else(PoisonError::into_inner);
            assert_eq!(inner.order.len(), MAX_DROPPED_PATHS);
            assert_eq!(inner.set.len(), MAX_DROPPED_PATHS);
        }

        let extra_first = PathBuf::from(format!("file-{MAX_DROPPED_PATHS}"));
        dropped.record(extra_first.clone());
        assert!(!dropped.contains(Path::new("file-0")));
        assert!(dropped.contains(Path::new("file-1")));
        assert!(dropped.contains(&extra_first));

        let extra_second =
            PathBuf::from(format!("file-{}", MAX_DROPPED_PATHS + 1));
        dropped.record(extra_second.clone());
        assert!(!dropped.contains(Path::new("file-1")));
        assert!(dropped.contains(Path::new("file-2")));
        assert!(dropped.contains(&extra_second));

        dropped.clear();
        assert!(!dropped.contains(Path::new("file-2")));
        assert!(!dropped.contains(&extra_second));
        let inner = dropped.0.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(inner.order.is_empty());
        assert!(inner.set.is_empty());
    }

    #[test]
    fn is_loopback_host_accepts_only_loopback_hosts() {
        assert!(is_loopback_host(Some("localhost")));
        assert!(is_loopback_host(Some("LOCALHOST")));
        assert!(is_loopback_host(Some("LocalHost")));
        assert!(is_loopback_host(Some("127.0.0.1")));
        assert!(is_loopback_host(Some("::1")));
        assert!(is_loopback_host(Some("[::1]")));

        assert!(!is_loopback_host(None));
        assert!(!is_loopback_host(Some("")));
        assert!(!is_loopback_host(Some("example.com")));
        assert!(!is_loopback_host(Some("127.0.0.2")));
        assert!(!is_loopback_host(Some("192.168.1.1")));
        assert!(!is_loopback_host(Some("localhost.example.com")));
        assert!(!is_loopback_host(Some("[::2]")));
    }
}
