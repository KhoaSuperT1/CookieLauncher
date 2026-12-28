use crate::BedrockState;
use crate::error::{BedrockError, BedrockErrorPayload, Result, is_io_locked_or_access_denied};
use crate::installations::is_reparse_point_or_symlink;
use crate::models::{
    BedrockDirectoryMigrationProgressEvent, BedrockDownloadPhase, BedrockDownloadProgressEvent,
    BedrockExtractProgressEvent, BedrockPackageFormat, BedrockPackageProgressEvent,
    BedrockSettings, BedrockTaskFinishedEvent, BedrockTaskHandle, BedrockTaskStatus,
    BedrockVersionStatus, MAX_DOWNLOAD_BUFFER_BYTES, MIN_DOWNLOAD_BUFFER_BYTES,
};
use crate::paths::{
    BedrockPaths, RESERVED_WINDOWS_NAMES, to_windows_long_path, validate_custom_versions_dir,
    validate_directory_name,
};
use crate::system::find_free_disk_bytes_opt;
use crate::versions::resolve_concrete_version;
use crate::wu_soap::{
    is_allowed_cdn_url, is_allowed_redirect_url, package_arch_rank,
    resolve_release_package_location,
};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use chrono::Utc;
use dashmap::DashMap;
use dashmap::mapref::entry::Entry;
use futures_util::StreamExt;
use reqwest::StatusCode;
use sha1_smol::Sha1;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use std::collections::HashSet;
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufWriter};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;
use url::Url;
use uuid::Uuid;
use zip::ZipArchive;

const MIN_FREE_DISK_FLOOR_BYTES: u64 = 512 * 1024 * 1024;
const EXTRACT_HEADROOM_BYTES: u64 = 256 * 1024 * 1024;
const MAX_UNCOMPRESSED_EXTRACT_BYTES: u64 = 16 * 1024 * 1024 * 1024;
const PROGRESS_THROTTLE: Duration = Duration::from_millis(100);
const CONNECT_TIMEOUT_SECS: u64 = 15;
const READ_TIMEOUT_SECS: u64 = 60;
const MAX_REDIRECTS: usize = 5;
const MAX_CONCURRENT_SLOTS: usize = 2;
const HTTP_USER_AGENT: &str = "CookieLauncher/0.1 (Bedrock)";

pub trait BedrockProgressSink: Send + Sync + 'static {
    fn on_download_progress(&self, event: BedrockDownloadProgressEvent);
    fn on_extract_progress(&self, event: BedrockExtractProgressEvent);
    fn on_package_progress(&self, _event: BedrockPackageProgressEvent) {}
    fn on_migration_progress(&self, _event: BedrockDirectoryMigrationProgressEvent) {}
    fn on_task_finished(&self, event: BedrockTaskFinishedEvent);
}

#[derive(Debug)]
struct ActiveTaskEntry {
    cancel: CancellationToken,
}

#[derive(Debug)]
pub(crate) struct VersionReservation {
    active_versions: Arc<DashMap<String, String>>,
    version_uuid: String,
}

impl Drop for VersionReservation {
    fn drop(&mut self) {
        self.active_versions.remove(&self.version_uuid);
    }
}

#[derive(Debug)]
pub(crate) struct TaskRegistrationGuard {
    tasks: Arc<DashMap<String, ActiveTaskEntry>>,
    task_id: String,
}

impl Drop for TaskRegistrationGuard {
    fn drop(&mut self) {
        self.tasks.remove(&self.task_id);
    }
}

#[derive(Debug)]
pub struct BedrockTaskManager {
    tasks: Arc<DashMap<String, ActiveTaskEntry>>,
    active_versions: Arc<DashMap<String, String>>,
    semaphore: Arc<Semaphore>,
    extract_semaphore: Arc<Semaphore>,
}

impl Default for BedrockTaskManager {
    fn default() -> Self {
        Self::new()
    }
}

impl BedrockTaskManager {
    pub fn new() -> Self {
        Self {
            tasks: Arc::new(DashMap::new()),
            active_versions: Arc::new(DashMap::new()),
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_SLOTS)),
            extract_semaphore: Arc::new(Semaphore::new(1)),
        }
    }

    pub fn is_version_active(&self, version_uuid: &str) -> bool {
        self.active_versions.contains_key(version_uuid)
    }

    pub fn has_active_tasks(&self) -> bool {
        !self.tasks.is_empty() || !self.active_versions.is_empty()
    }

    pub fn cancel_task(&self, task_id: &str) -> Result<()> {
        let entry = self.tasks.get(task_id).ok_or_else(|| {
            BedrockError::NotFound(format!("No active Bedrock task found with id '{task_id}'"))
        })?;
        entry.cancel.cancel();
        Ok(())
    }

    pub fn cancel_all(&self) {
        for entry in self.tasks.as_ref() {
            entry.cancel.cancel();
        }
    }

    pub(crate) fn reserve_version(
        &self,
        version_uuid: &str,
        owner_id: &str,
    ) -> Result<VersionReservation> {
        match self.active_versions.entry(version_uuid.to_string()) {
            Entry::Occupied(_) => Err(BedrockError::IoLocked(format!(
                "Version '{version_uuid}' currently has an active task or file operation"
            ))),
            Entry::Vacant(slot) => {
                slot.insert(owner_id.to_string());
                Ok(VersionReservation {
                    active_versions: Arc::clone(&self.active_versions),
                    version_uuid: version_uuid.to_string(),
                })
            }
        }
    }

    fn register_task(&self, task_id: String, cancel: CancellationToken) -> TaskRegistrationGuard {
        self.tasks.insert(task_id.clone(), ActiveTaskEntry { cancel });
        TaskRegistrationGuard {
            tasks: Arc::clone(&self.tasks),
            task_id,
        }
    }

    pub(crate) fn register_inline_task(
        &self,
        task_id: String,
        cancel: CancellationToken,
    ) -> TaskRegistrationGuard {
        self.register_task(task_id, cancel)
    }

    async fn acquire_download_slot(
        &self,
        max_concurrent: u32,
        cancel: &CancellationToken,
    ) -> Result<OwnedSemaphorePermit> {
        let permits = if max_concurrent <= 1 {
            MAX_CONCURRENT_SLOTS as u32
        } else {
            1
        };
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(BedrockError::DownloadCancelled(
                "Task cancelled while waiting for download slot".to_string(),
            )),
            permit = self.semaphore.clone().acquire_many_owned(permits) => permit.map_err(|_| {
                BedrockError::NetworkError("Download concurrency semaphore closed".to_string())
            }),
        }
    }
}

pub fn build_http_client() -> Result<reqwest::Client> {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        return Err(BedrockError::NetworkError(
            "No rustls crypto provider is installed for HTTPS requests".to_string(),
        ));
    }
    let redirect_policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= MAX_REDIRECTS {
            return attempt.error("Too many HTTP redirects");
        }
        if !is_allowed_redirect_url(attempt.url()) {
            return attempt.error("Blocked redirect to untrusted host or scheme");
        }
        attempt.follow()
    });
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(CONNECT_TIMEOUT_SECS))
        .read_timeout(Duration::from_secs(READ_TIMEOUT_SECS))
        .redirect(redirect_policy)
        .user_agent(HTTP_USER_AGENT)
        .build()
        .map_err(|err| BedrockError::NetworkError(format!("Failed to initialize HTTP client: {err}")))
}

pub(crate) async fn read_response_text_limited(
    response: reqwest::Response,
    max_bytes: usize,
) -> Result<String> {
    let mut stream = response.bytes_stream();
    let mut bytes = Vec::new();

    while let Some(chunk_result) = stream.next().await {
        let chunk = chunk_result.map_err(|err| {
            BedrockError::NetworkError(format!("Failed while reading HTTP response stream: {err}"))
        })?;
        if bytes.len().saturating_add(chunk.len()) > max_bytes {
            return Err(BedrockError::NetworkError(format!(
                "HTTP response exceeded maximum allowed size of {max_bytes} bytes"
            )));
        }
        bytes.extend_from_slice(&chunk);
    }

    String::from_utf8(bytes).map_err(|err| {
        BedrockError::NetworkError(format!("HTTP response was not valid UTF-8: {err}"))
    })
}

pub(crate) fn resolve_versions_root(
    paths: &BedrockPaths,
    settings: &BedrockSettings,
) -> Result<PathBuf> {
    match settings.custom_versions_dir {
        Some(ref custom) => {
            validate_custom_versions_dir(custom)?;
            Ok(PathBuf::from(custom))
        }
        None => Ok(paths.versions_dir()),
    }
}

pub async fn start_download_and_extract(
    state: &BedrockState,
    uuid: &str,
    sink: Arc<dyn BedrockProgressSink>,
) -> Result<BedrockTaskHandle> {
    let storage = state.storage_read().await?;
    let db = storage.db.clone();
    let paths = storage.paths.clone();

    let version = resolve_concrete_version(db.pool(), uuid).await?;
    if version.status == BedrockVersionStatus::Installed {
        return Err(BedrockError::AlreadyExists(format!(
            "Version '{}' is already installed",
            version.version_name
        )));
    }
    if version.package_format == BedrockPackageFormat::GdkMsixvc
        && crate::system::is_bedrock_running_async().await
    {
        return Err(BedrockError::GameAlreadyRunning(
            "Close Minecraft Bedrock Edition before installing a GDK package".to_string(),
        ));
    }
    validate_directory_name(&version.uuid)?;

    let task_id = Uuid::new_v4().to_string();
    let reservation = state
        .task_manager
        .reserve_version(&version.uuid, &task_id)?;
    let cancel = CancellationToken::new();
    let task_guard = state
        .task_manager
        .register_task(task_id.clone(), cancel.clone());

    let setup_result: Result<(BedrockSettings, PathBuf, reqwest::Client)> = async {
        let http_client = state.http_client().await?;
        let settings = crate::settings::get_settings(db.pool()).await?;
        let versions_root = resolve_versions_root(&paths, &settings)?;
        paths.ensure_layout().await?;
        update_version_status(db.pool(), &version.uuid, BedrockVersionStatus::Downloading).await?;
        Ok((settings, versions_root, http_client))
    }
    .await;

    let (settings, versions_root, http_client) = match setup_result {
        Ok(values) => values,
        Err(err) => {
            drop(task_guard);
            drop(reservation);
            return Err(err);
        }
    };

    drop(storage);

    let handle = BedrockTaskHandle {
        task_id: task_id.clone(),
        version_uuid: version.uuid.clone(),
    };

    let task_manager = Arc::clone(&state.task_manager);
    let launch_lock = Arc::clone(&state.launch_lock);

    tokio::spawn(async move {
        let reservation = reservation;
        let task_guard = task_guard;
        let run_result = match version.package_format {
            BedrockPackageFormat::GdkMsixvc => {
                execute_gdk_download_and_install(
                    db.pool(),
                    &http_client,
                    &task_manager,
                    &launch_lock,
                    true,
                    &version,
                    &settings,
                    &versions_root,
                    &task_id,
                    &cancel,
                    Arc::clone(&sink),
                )
                .await
            }
            BedrockPackageFormat::UwpAppx => {
                execute_download_and_extract(
                    db.pool(),
                    &paths,
                    &http_client,
                    &task_manager,
                    &version.uuid,
                    &version.update_id,
                    version.revision_number,
                    version.channel,
                    &settings,
                    &versions_root,
                    &task_id,
                    &cancel,
                    Arc::clone(&sink),
                )
                .await
            }
        };

        let finished_event = match run_result {
            Ok(()) => BedrockTaskFinishedEvent {
                task_id: task_id.clone(),
                status: BedrockTaskStatus::Completed,
                error: None,
            },
            Err(BedrockError::DownloadCancelled(_)) => {
                if let Err(db_err) = update_version_status(
                    db.pool(),
                    &version.uuid,
                    BedrockVersionStatus::Remote,
                )
                .await
                {
                    tracing::warn!("Failed to reset cancelled version status: {db_err}");
                }
                BedrockTaskFinishedEvent {
                    task_id: task_id.clone(),
                    status: BedrockTaskStatus::Cancelled,
                    error: None,
                }
            }
            Err(err @ BedrockError::GdkFormatPending(_)) => {
                if let Err(db_err) = update_version_status(
                    db.pool(),
                    &version.uuid,
                    BedrockVersionStatus::Remote,
                )
                .await
                {
                    tracing::warn!("Failed to reset GDK-pending version status: {db_err}");
                }
                BedrockTaskFinishedEvent {
                    task_id: task_id.clone(),
                    status: BedrockTaskStatus::Failed,
                    error: Some(BedrockErrorPayload::from(&err)),
                }
            }
            Err(err) => {
                if let Err(db_err) = update_version_status(
                    db.pool(),
                    &version.uuid,
                    BedrockVersionStatus::Failed,
                )
                .await
                {
                    tracing::warn!("Failed to mark failed version status: {db_err}");
                }
                BedrockTaskFinishedEvent {
                    task_id: task_id.clone(),
                    status: BedrockTaskStatus::Failed,
                    error: Some(BedrockErrorPayload::from(&err)),
                }
            }
        };

        drop(task_guard);
        drop(reservation);
        sink.on_task_finished(finished_event);
    });

    Ok(handle)
}

pub(crate) async fn download_and_extract_uwp_inline(
    state: &BedrockState,
    db: &crate::db::BedrockDb,
    paths: &BedrockPaths,
    version: &crate::models::BedrockVersion,
    installation_id: &str,
    sink: Arc<dyn BedrockProgressSink>,
) -> Result<crate::models::BedrockVersion> {
    validate_directory_name(&version.uuid)?;
    let http_client = state.http_client().await?;
    let settings = crate::settings::get_settings(db.pool()).await?;
    let versions_root = resolve_versions_root(paths, &settings)?;
    paths.ensure_layout().await?;

    let task_id = Uuid::new_v4().to_string();
    let cancel = CancellationToken::new();
    let task_guard = state
        .task_manager
        .register_task(task_id.clone(), cancel.clone());
    let _ = update_version_status(db.pool(), &version.uuid, BedrockVersionStatus::Downloading).await;

    sink.on_package_progress(BedrockPackageProgressEvent {
        installation_id: installation_id.to_string(),
        version_uuid: version.uuid.clone(),
        stage: crate::models::BedrockPackageStage::Downloading,
        percent: 5,
    });

    let forwarding_sink: Arc<dyn BedrockProgressSink> = Arc::new(InlineStageForwardingSink {
        inner: Arc::clone(&sink),
        installation_id: installation_id.to_string(),
        version_uuid: version.uuid.clone(),
        last_stage_percent: AtomicU16::new(u16::MAX),
    });

    let result = execute_download_and_extract(
        db.pool(),
        paths,
        &http_client,
        &state.task_manager,
        &version.uuid,
        &version.update_id,
        version.revision_number,
        version.channel,
        &settings,
        &versions_root,
        &task_id,
        &cancel,
        forwarding_sink,
    )
    .await;

    drop(task_guard);
    emit_task_finished(sink.as_ref(), &task_id, &result);

    if let Err(err) = result {
        let next_status = if matches!(err, BedrockError::DownloadCancelled(_)) {
            BedrockVersionStatus::Remote
        } else {
            BedrockVersionStatus::Failed
        };
        if let Err(db_err) = update_version_status(db.pool(), &version.uuid, next_status).await {
            tracing::warn!("Failed to update inline download version status: {db_err}");
        }
        return Err(err);
    }

    crate::versions::fetch_version(db.pool(), &version.uuid).await
}

pub(crate) fn emit_task_finished<T>(
    sink: &dyn BedrockProgressSink,
    task_id: &str,
    result: &Result<T>,
) {
    let event = match result {
        Ok(_) => BedrockTaskFinishedEvent {
            task_id: task_id.to_string(),
            status: BedrockTaskStatus::Completed,
            error: None,
        },
        Err(BedrockError::DownloadCancelled(_)) => BedrockTaskFinishedEvent {
            task_id: task_id.to_string(),
            status: BedrockTaskStatus::Cancelled,
            error: None,
        },
        Err(err) => BedrockTaskFinishedEvent {
            task_id: task_id.to_string(),
            status: BedrockTaskStatus::Failed,
            error: Some(BedrockErrorPayload::from(err)),
        },
    };
    sink.on_task_finished(event);
}

struct InlineStageForwardingSink {
    inner: Arc<dyn BedrockProgressSink>,
    installation_id: String,
    version_uuid: String,
    last_stage_percent: AtomicU16,
}

impl BedrockProgressSink for InlineStageForwardingSink {
    fn on_download_progress(&self, event: BedrockDownloadProgressEvent) {
        let percent = event
            .total_bytes
            .filter(|total| *total > 0)
            .map(|total| ((event.downloaded_bytes.min(total) as u128 * 100) / total as u128) as u8)
            .unwrap_or(0)
            .min(99);
        let packed = (1_u16 << 8) | u16::from(percent);
        self.inner.on_download_progress(event);
        if self.last_stage_percent.swap(packed, Ordering::AcqRel) != packed {
            self.inner.on_package_progress(BedrockPackageProgressEvent {
                installation_id: self.installation_id.clone(),
                version_uuid: self.version_uuid.clone(),
                stage: crate::models::BedrockPackageStage::Downloading,
                percent,
            });
        }
    }

    fn on_extract_progress(&self, event: BedrockExtractProgressEvent) {
        let percent = if event.total_entries > 0 {
            ((event.processed_entries.min(event.total_entries) as u128 * 100)
                / event.total_entries as u128) as u8
        } else {
            0
        }
        .min(100);
        let packed = (2_u16 << 8) | u16::from(percent);
        self.inner.on_extract_progress(event);
        if self.last_stage_percent.swap(packed, Ordering::AcqRel) != packed {
            self.inner.on_package_progress(BedrockPackageProgressEvent {
                installation_id: self.installation_id.clone(),
                version_uuid: self.version_uuid.clone(),
                stage: crate::models::BedrockPackageStage::Extracting,
                percent,
            });
        }
    }

    fn on_package_progress(&self, event: BedrockPackageProgressEvent) {
        self.inner.on_package_progress(event);
    }

    fn on_task_finished(&self, event: BedrockTaskFinishedEvent) {
        self.inner.on_task_finished(event);
    }
}

pub(crate) fn find_cached_msixvc(
    versions_root: &Path,
    version_uuid: &str,
    package_full_name: &str,
) -> Option<PathBuf> {
    let candidate = versions_root
        .join(version_uuid)
        .join(format!("{package_full_name}.msixvc"));
    let long_candidate = to_windows_long_path(&candidate);
    std::fs::symlink_metadata(&long_candidate)
        .ok()
        .filter(|meta| !is_reparse_point_or_symlink(meta) && meta.is_file() && meta.len() > 0)
        .map(|_| candidate)
}

async fn execute_gdk_download_and_install(
    pool: &SqlitePool,
    client: &reqwest::Client,
    task_manager: &BedrockTaskManager,
    launch_lock: &tokio::sync::Mutex<()>,
    acquire_launch_lock: bool,
    version: &crate::models::BedrockVersion,
    settings: &BedrockSettings,
    versions_root: &Path,
    task_id: &str,
    cancel: &CancellationToken,
    sink: Arc<dyn BedrockProgressSink>,
) -> Result<()> {
    #[cfg(not(windows))]
    {
        let _ = (
            pool,
            client,
            task_manager,
            launch_lock,
            acquire_launch_lock,
            version,
            settings,
            versions_root,
            task_id,
            cancel,
            sink,
        );
        Err(BedrockError::UnsupportedPlatform(
            "GDK .msixvc installation is only supported on Windows".to_string(),
        ))
    }

    #[cfg(windows)]
    {
        let permit = task_manager
            .acquire_download_slot(settings.max_concurrent_downloads, cancel)
            .await?;

        sink.on_download_progress(BedrockDownloadProgressEvent {
            task_id: task_id.to_string(),
            version_uuid: version.uuid.clone(),
            downloaded_bytes: 0,
            total_bytes: None,
            speed_bps: 0,
            phase: BedrockDownloadPhase::Resolving,
        });

        let required_full_name = version
            .package_full_name
            .as_deref()
            .unwrap_or(&version.update_id);
        let identity = crate::gdk_backend::parse_gdk_package_identity_from_full_name(required_full_name)
            .ok_or_else(|| {
                BedrockError::NetworkError(format!(
                    "Version '{}' has no recorded GDK package identity. Refresh the version catalog while online.",
                    version.version_name
                ))
            })?;
        if !crate::gdk_backend::channel_matches_identity(version.channel, &identity) {
            return Err(BedrockError::InvalidPathOrTraversal(format!(
                "GDK package '{}' does not match channel '{}' family '{}'",
                identity.full_name,
                version.channel.label(),
                version.channel.package_family_name()
            )));
        }

        if !tokio::task::spawn_blocking(crate::gdk_backend::is_gaming_services_installed)
            .await
            .map_err(|err| {
                BedrockError::WinRtError(format!("Gaming Services probe failed: {err}"))
            })?
        {
            return Err(BedrockError::StoreLicenseOrDependencyMissing(
                "Microsoft Gaming Services is not installed. Install Gaming Services from Microsoft Store and retry."
                    .to_string(),
            ));
        }

        let query_family = identity.family_name.clone();
        let installed_packages = tokio::task::spawn_blocking(move || {
            crate::uwp_backend::UwpAppxBackend::query_installed_packages_for_family(&query_family)
        })
        .await
        .map_err(|err| BedrockError::WinRtError(format!("Package query worker failed: {err}")))??;

        let eval = crate::gdk_backend::evaluate_gdk_install(&identity, &installed_packages);
        if eval == crate::gdk_backend::GdkInstallStatus::Exact {
            let exact = &installed_packages[0];
            let now = Utc::now().to_rfc3339();
            sqlx::query(
                "UPDATE bedrock_versions
                 SET status = ?,
                     install_dir = ?,
                     package_full_name = ?,
                     installed_at = COALESCE(installed_at, ?),
                     updated_at = ?
                 WHERE uuid = ?",
            )
            .bind(BedrockVersionStatus::Installed.as_str())
            .bind(&exact.installed_location)
            .bind(&identity.full_name)
            .bind(&now)
            .bind(&now)
            .bind(&version.uuid)
            .execute(pool)
            .await?;
            return Ok(());
        }

        let buffer_bytes = (settings.download_buffer_bytes as usize)
            .clamp(MIN_DOWNLOAD_BUFFER_BYTES as usize, MAX_DOWNLOAD_BUFFER_BYTES as usize);

        let msixvc_path = match find_cached_msixvc(versions_root, &version.uuid, &identity.full_name) {
            Some(path) => path,
            None => {
                let urls = crate::versions::fetch_gdk_urls(pool, &version.uuid).await?;
                if urls.is_empty() {
                    return Err(BedrockError::NetworkError(format!(
                        "No GDK CDN download URLs are catalogued for '{}' ({}). Refresh the version catalog while online.",
                        version.version_name, identity.full_name
                    )));
                }
                download_gdk_msixvc_streaming(
                    client,
                    &urls,
                    versions_root,
                    &version.uuid,
                    &identity.full_name,
                    buffer_bytes,
                    task_id,
                    cancel,
                    Arc::clone(&sink),
                )
                .await?
            }
        };

        let package_size = tokio::fs::metadata(to_windows_long_path(&msixvc_path))
            .await
            .map(|meta| i64::try_from(meta.len()).unwrap_or(i64::MAX))
            .ok();

        drop(permit);

        let extract_permit = tokio::select! {
            biased;
            () = cancel.cancelled() => {
                return Err(BedrockError::DownloadCancelled(
                    "Task cancelled while waiting for installation slot".to_string(),
                ));
            }
            acquired = task_manager.extract_semaphore.clone().acquire_owned() => acquired.map_err(|_| {
                BedrockError::WinRtError("Installation concurrency semaphore closed".to_string())
            })?,
        };

        let _launch_guard = if acquire_launch_lock {
            Some(launch_lock.try_lock().map_err(|_| {
                BedrockError::IoLocked(
                    "Another Bedrock launch, backup, restore, or deletion operation is already in progress"
                        .to_string(),
                )
            })?)
        } else {
            None
        };

        update_version_status(pool, &version.uuid, BedrockVersionStatus::Extracting).await?;
        sink.on_extract_progress(BedrockExtractProgressEvent {
            task_id: task_id.to_string(),
            version_uuid: version.uuid.clone(),
            processed_entries: 0,
            total_entries: 1,
            extracted_bytes: 0,
        });

        let fresh_family = identity.family_name.clone();
        let (fresh_packages, bedrock_running) = tokio::task::spawn_blocking(move || {
            let packages =
                crate::uwp_backend::UwpAppxBackend::query_installed_packages_for_family(
                    &fresh_family,
                )?;
            let running = crate::system::is_bedrock_running();
            Ok::<_, BedrockError>((packages, running))
        })
        .await
        .map_err(|err| BedrockError::WinRtError(format!("Package query worker failed: {err}")))??;

        let fresh_eval = crate::gdk_backend::evaluate_gdk_install(&identity, &fresh_packages);
        if fresh_eval == crate::gdk_backend::GdkInstallStatus::Exact {
            let exact = &fresh_packages[0];
            let now = Utc::now().to_rfc3339();
            sqlx::query(
                "UPDATE bedrock_versions
                 SET status = ?,
                     install_dir = ?,
                     package_full_name = ?,
                     installed_at = COALESCE(installed_at, ?),
                     updated_at = ?
                 WHERE uuid = ?",
            )
            .bind(BedrockVersionStatus::Installed.as_str())
            .bind(&exact.installed_location)
            .bind(&identity.full_name)
            .bind(&now)
            .bind(&now)
            .bind(&version.uuid)
            .execute(pool)
            .await?;
            return Ok(());
        }
        if bedrock_running {
            return Err(BedrockError::GameAlreadyRunning(
                "Close Minecraft Bedrock Edition before installing a GDK package".to_string(),
            ));
        }

        let deploy_result = crate::gdk_backend::deploy_gdk_package_with_recovery(
            &identity,
            &fresh_packages,
            fresh_eval,
            &msixvc_path,
            settings.keep_downloaded_packages,
            |_stage, _pct| {},
        )
        .await;

        drop(extract_permit);
        drop(_launch_guard);
        let verified = deploy_result?;

        sink.on_extract_progress(BedrockExtractProgressEvent {
            task_id: task_id.to_string(),
            version_uuid: version.uuid.clone(),
            processed_entries: 1,
            total_entries: 1,
            extracted_bytes: package_size.unwrap_or(0).max(0) as u64,
        });

        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "UPDATE bedrock_versions
             SET status = ?,
                 install_dir = ?,
                 package_size_bytes = COALESCE(?, package_size_bytes),
                 package_full_name = ?,
                 installed_at = ?,
                 updated_at = ?
             WHERE uuid = ?",
        )
        .bind(BedrockVersionStatus::Installed.as_str())
        .bind(&verified.installed_location)
        .bind(package_size)
        .bind(&identity.full_name)
        .bind(&now)
        .bind(&now)
        .bind(&version.uuid)
        .execute(pool)
        .await?;

        crate::versions::invalidate_store_gdk_sync_cache();

        Ok(())
    }
}

pub async fn download_gdk_msixvc_streaming(
    client: &reqwest::Client,
    urls: &[String],
    versions_root: &Path,
    version_uuid: &str,
    package_full_name: &str,
    buffer_bytes: usize,
    task_id: &str,
    cancel: &CancellationToken,
    sink: Arc<dyn BedrockProgressSink>,
) -> Result<PathBuf> {
    validate_directory_name(version_uuid)?;
    let expected_identity =
        crate::gdk_backend::parse_gdk_package_identity_from_full_name(package_full_name)
            .ok_or_else(|| {
                BedrockError::InvalidPathOrTraversal(format!(
                    "Invalid GDK package identity '{package_full_name}'"
                ))
            })?;

    if urls.is_empty() {
        return Err(BedrockError::NetworkError(format!(
            "No CDN mirror URLs available for {}",
            expected_identity.full_name
        )));
    }

    let version_dir = versions_root.join(version_uuid);
    let long_version_dir = to_windows_long_path(&version_dir);
    tokio::fs::create_dir_all(&long_version_dir)
        .await
        .map_err(|err| map_download_io_error(&version_dir, err))?;

    let final_path = version_dir.join(format!("{}.msixvc", expected_identity.full_name));
    let part_path = version_dir.join(format!("{}.msixvc.part", expected_identity.full_name));
    let mut last_error: Option<BedrockError> = None;

    for raw_url in urls {
        if cancel.is_cancelled() {
            return Err(BedrockError::DownloadCancelled(
                "Download cancelled before trying next CDN mirror".to_string(),
            ));
        }

        let Some(url_identity) = crate::gdk_backend::parse_gdk_package_identity_from_url(raw_url)
        else {
            tracing::warn!(
                "Skipping invalid or untrusted GDK mirror URL '{raw_url}' for {}",
                expected_identity.full_name
            );
            continue;
        };
        if url_identity != expected_identity {
            tracing::warn!(
                "Skipping mismatched GDK mirror URL '{raw_url}' (expected {}, got {})",
                expected_identity.full_name,
                url_identity.full_name
            );
            continue;
        }

        match download_to_part_streaming_with_validator(
            client,
            raw_url,
            None,
            &part_path,
            &final_path,
            buffer_bytes,
            task_id,
            version_uuid,
            cancel,
            Arc::clone(&sink),
            UrlAllowlist::Gdk,
        )
        .await
        {
            Ok(_) => return Ok(final_path),
            Err(
                err @ (BedrockError::DownloadCancelled(_)
                | BedrockError::InsufficientDiskSpace(_)
                | BedrockError::InvalidPathOrTraversal(_)),
            ) => {
                return Err(err);
            }
            Err(err) => {
                tracing::warn!(
                    "GDK CDN mirror '{raw_url}' failed for {}: {err}",
                    expected_identity.full_name
                );
                remove_file_best_effort(&to_windows_long_path(&part_path)).await;
                last_error = Some(err);
            }
        }
    }

    Err(last_error.unwrap_or_else(|| {
        BedrockError::NetworkError(format!(
            "All GDK CDN mirrors failed for {}",
            expected_identity.full_name
        ))
    }))
}

async fn execute_download_and_extract(
    pool: &SqlitePool,
    paths: &BedrockPaths,
    client: &reqwest::Client,
    task_manager: &BedrockTaskManager,
    version_uuid: &str,
    update_id: &str,
    revision_number: i64,
    channel: crate::models::BedrockChannel,
    settings: &BedrockSettings,
    versions_root: &Path,
    task_id: &str,
    cancel: &CancellationToken,
    sink: Arc<dyn BedrockProgressSink>,
) -> Result<()> {
    let permit = task_manager
        .acquire_download_slot(settings.max_concurrent_downloads, cancel)
        .await?;

    sink.on_download_progress(BedrockDownloadProgressEvent {
        task_id: task_id.to_string(),
        version_uuid: version_uuid.to_string(),
        downloaded_bytes: 0,
        total_bytes: None,
        speed_bps: 0,
        phase: BedrockDownloadPhase::Resolving,
    });

    let location = tokio::select! {
        biased;
        () = cancel.cancelled() => {
            return Err(BedrockError::DownloadCancelled(
                "Task cancelled while resolving download URL".to_string(),
            ));
        }
        resolved = resolve_release_package_location(client, update_id, revision_number) => {
            match resolved {
                Ok(loc) => loc,
                Err(BedrockError::StoreLicenseOrDependencyMissing(msg))
                    if channel == crate::models::BedrockChannel::Beta =>
                {
                    return Err(BedrockError::StoreLicenseOrDependencyMissing(format!(
                        "{msg} Legacy UWP Beta builds on Microsoft Store FE3 may require Xbox Insider authentication (Release and Preview resolve directly)."
                    )));
                }
                Err(err) => return Err(err),
            }
        }
    };

    if crate::gdk_backend::is_msixvc_hint(&location.url) {
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "UPDATE bedrock_versions SET package_format = ?, updated_at = ? WHERE uuid = ?",
        )
        .bind(BedrockPackageFormat::GdkMsixvc.as_str())
        .bind(&now)
        .bind(version_uuid)
        .execute(pool)
        .await?;
        return Err(BedrockError::NetworkError(
            "Resolved download URL is a GDK .msixvc package. Refresh the version catalog and retry."
                .to_string(),
        ));
    }

    let downloads_dir = paths.downloads_dir();
    let part_path = downloads_dir.join(format!("{version_uuid}.appx.part"));
    let final_path = downloads_dir.join(format!("{version_uuid}.appx"));
    let buffer_bytes = (settings.download_buffer_bytes as usize)
        .clamp(MIN_DOWNLOAD_BUFFER_BYTES as usize, MAX_DOWNLOAD_BUFFER_BYTES as usize);

    let reused_cached_appx = if settings.keep_downloaded_packages {
        let check_path = final_path.clone();
        let expected_digest = location.file_digest_base64.clone();
        tokio::task::spawn_blocking(move || {
            verify_cached_appx(&check_path, expected_digest.as_deref(), buffer_bytes)
        })
        .await
        .unwrap_or(false)
    } else {
        false
    };

    if !reused_cached_appx {
        download_to_part_streaming_with_digest(
            client,
            &location.url,
            location.file_digest_base64.as_deref(),
            &part_path,
            &final_path,
            buffer_bytes,
            task_id,
            version_uuid,
            cancel,
            Arc::clone(&sink),
        )
        .await?;
    }

    drop(permit);

    let extract_permit = tokio::select! {
        biased;
        () = cancel.cancelled() => {
            if !settings.keep_downloaded_packages {
                remove_file_best_effort(&final_path).await;
            }
            return Err(BedrockError::DownloadCancelled(
                "Task cancelled while waiting for extraction slot".to_string(),
            ));
        }
        acquired = task_manager.extract_semaphore.clone().acquire_owned() => acquired.map_err(|_| {
            BedrockError::NetworkError("Extraction concurrency semaphore closed".to_string())
        })?,
    };

    update_version_status(pool, version_uuid, BedrockVersionStatus::Extracting).await?;

    let archive_path = final_path.clone();
    let extract_root = versions_root.to_path_buf();
    let extract_uuid = version_uuid.to_string();
    let extract_task_id = task_id.to_string();
    let extract_cancel = cancel.clone();
    let extract_sink = Arc::clone(&sink);

    let extract_result = tokio::task::spawn_blocking(move || {
        extract_appx_streaming(
            &archive_path,
            &extract_root,
            &extract_uuid,
            &extract_task_id,
            buffer_bytes,
            &extract_cancel,
            extract_sink.as_ref(),
        )
    })
    .await
    .map_err(|err| BedrockError::NetworkError(format!("Extraction worker failed: {err}")))?;

    drop(extract_permit);

    let extracted_bytes = match extract_result {
        Ok(size) => size,
        Err(err) => {
            let should_delete = !settings.keep_downloaded_packages
                || matches!(err, BedrockError::ZipSlipDetected(_));
            if should_delete {
                remove_file_best_effort(&final_path).await;
            }
            return Err(err);
        }
    };

    let install_dir = versions_root.join(version_uuid);
    let install_dir_str = install_dir.to_string_lossy().into_owned();
    let package_size = i64::try_from(extracted_bytes).unwrap_or(i64::MAX);
    let now = Utc::now().to_rfc3339();

    sqlx::query(
        "UPDATE bedrock_versions
         SET status = ?,
             install_dir = ?,
             package_size_bytes = ?,
             installed_at = ?,
             updated_at = ?
         WHERE uuid = ?",
    )
    .bind(BedrockVersionStatus::Installed.as_str())
    .bind(&install_dir_str)
    .bind(package_size)
    .bind(&now)
    .bind(&now)
    .bind(version_uuid)
    .execute(pool)
    .await?;

    if !settings.keep_downloaded_packages {
        remove_file_best_effort(&final_path).await;
    }

    crate::versions::invalidate_store_gdk_sync_cache();

    Ok(())
}

fn verify_cached_appx(path: &Path, expected_digest_b64: Option<&str>, buffer_bytes: usize) -> bool {
    let long_path = to_windows_long_path(path);
    let Ok(meta) = std::fs::symlink_metadata(&long_path) else {
        return false;
    };
    if is_reparse_point_or_symlink(&meta) || !meta.is_file() || meta.len() == 0 {
        return false;
    }
    let Ok(mut file) = File::open(&long_path) else {
        return false;
    };
    match expected_digest_b64 {
        Some(digest_b64) => {
            let Ok(mut digest) = StreamDigest::from_base64(digest_b64) else {
                return false;
            };
            let clamped = buffer_bytes
                .clamp(MIN_DOWNLOAD_BUFFER_BYTES as usize, MAX_DOWNLOAD_BUFFER_BYTES as usize);
            let mut buffer = vec![0_u8; clamped];
            loop {
                let Ok(read_len) = file.read(&mut buffer) else {
                    return false;
                };
                if read_len == 0 {
                    break;
                }
                digest.update(&buffer[..read_len]);
            }
            digest.verify().is_ok()
        }
        None => {
            let reader = BufReader::with_capacity(256 * 1024, file);
            ZipArchive::new(reader).is_ok()
        }
    }
}

enum StreamHasher {
    Sha1(Sha1, [u8; 20]),
    Sha256(Sha256, [u8; 32]),
}

pub(crate) struct StreamDigest {
    inner: StreamHasher,
}

impl StreamDigest {
    pub(crate) fn from_base64(digest_b64: &str) -> Result<Self> {
        let decoded = BASE64_STANDARD.decode(digest_b64.trim()).map_err(|err| {
            BedrockError::NetworkError(format!(
                "Invalid base64 FileDigest in package metadata: {err}"
            ))
        })?;
        match decoded.len() {
            20 => {
                let mut expected = [0_u8; 20];
                expected.copy_from_slice(&decoded);
                Ok(Self {
                    inner: StreamHasher::Sha1(Sha1::new(), expected),
                })
            }
            32 => {
                let mut expected = [0_u8; 32];
                expected.copy_from_slice(&decoded);
                Ok(Self {
                    inner: StreamHasher::Sha256(Sha256::new(), expected),
                })
            }
            len => Err(BedrockError::NetworkError(format!(
                "Unsupported FileDigest length {len} bytes (expected 20 for SHA-1 or 32 for SHA-256)"
            ))),
        }
    }

    pub(crate) fn update(&mut self, bytes: &[u8]) {
        match &mut self.inner {
            StreamHasher::Sha1(hasher, _) => hasher.update(bytes),
            StreamHasher::Sha256(hasher, _) => hasher.update(bytes),
        }
    }

    pub(crate) fn reset(&mut self) {
        match &mut self.inner {
            StreamHasher::Sha1(hasher, _) => *hasher = Sha1::new(),
            StreamHasher::Sha256(hasher, _) => *hasher = Sha256::new(),
        }
    }

    pub(crate) fn verify(self) -> Result<()> {
        let matches = match self.inner {
            StreamHasher::Sha1(hasher, expected) => {
                let actual = hasher.digest().bytes();
                constant_time_eq(&actual, &expected)
            }
            StreamHasher::Sha256(hasher, expected) => {
                let actual: [u8; 32] = hasher.finalize().into();
                constant_time_eq(&actual, &expected)
            }
        };
        if matches {
            Ok(())
        } else {
            Err(BedrockError::NetworkError(
                "Downloaded package failed integrity digest verification".to_string(),
            ))
        }
    }
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0_u8;
    for (&a, &b) in left.iter().zip(right.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

pub(crate) fn validate_package_content_type(content_type: Option<&str>) -> Result<()> {
    let Some(raw) = content_type else {
        return Ok(());
    };
    let mime = raw
        .split_once(';')
        .map_or(raw, |(before, _)| before)
        .trim()
        .to_ascii_lowercase();
    if matches!(
        mime.as_str(),
        "text/html" | "application/json" | "text/xml" | "application/xml"
    ) {
        return Err(BedrockError::NetworkError(format!(
            "Rejected unexpected package Content-Type '{mime}'"
        )));
    }
    Ok(())
}

pub(crate) fn parse_content_range_start(header: &str) -> Option<(u64, Option<u64>)> {
    let trimmed = header.trim();
    let rest = if trimmed.len() >= 6 && trimmed[..6].eq_ignore_ascii_case("bytes ") {
        trimmed[6..].trim()
    } else {
        return None;
    };
    let (range_spec, total_spec) = rest.split_once('/')?;
    if range_spec.trim() == "*" {
        return None;
    }
    let (start_s, end_s) = range_spec.split_once('-')?;
    let start = parse_strict_u64(start_s)?;
    let end = parse_strict_u64(end_s)?;
    if end < start {
        return None;
    }
    let total_trimmed = total_spec.trim();
    let total = if total_trimmed == "*" {
        None
    } else {
        let parsed = parse_strict_u64(total_trimmed)?;
        if end.checked_add(1) != Some(parsed) {
            return None;
        }
        Some(parsed)
    };
    Some((start, total))
}

fn parse_strict_u64(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    trimmed.parse::<u64>().ok()
}

pub async fn download_to_part_streaming(
    client: &reqwest::Client,
    url: &str,
    part_path: &Path,
    final_path: &Path,
    buffer_bytes: usize,
    task_id: &str,
    version_uuid: &str,
    cancel: &CancellationToken,
    sink: Arc<dyn BedrockProgressSink>,
) -> Result<u64> {
    download_to_part_streaming_with_digest(
        client,
        url,
        None,
        part_path,
        final_path,
        buffer_bytes,
        task_id,
        version_uuid,
        cancel,
        sink,
    )
    .await
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum UrlAllowlist {
    Uwp,
    Gdk,
}

impl UrlAllowlist {
    fn allows(self, parsed: &Url) -> bool {
        match self {
            Self::Uwp => is_allowed_cdn_url(parsed),
            Self::Gdk => crate::gdk_backend::is_allowed_gdk_cdn_url(parsed),
        }
    }
}

pub async fn download_to_part_streaming_with_digest(
    client: &reqwest::Client,
    url: &str,
    expected_digest_b64: Option<&str>,
    part_path: &Path,
    final_path: &Path,
    buffer_bytes: usize,
    task_id: &str,
    version_uuid: &str,
    cancel: &CancellationToken,
    sink: Arc<dyn BedrockProgressSink>,
) -> Result<u64> {
    download_to_part_streaming_with_validator(
        client,
        url,
        expected_digest_b64,
        part_path,
        final_path,
        buffer_bytes,
        task_id,
        version_uuid,
        cancel,
        sink,
        UrlAllowlist::Uwp,
    )
    .await
}

async fn download_to_part_streaming_with_validator(
    client: &reqwest::Client,
    url: &str,
    expected_digest_b64: Option<&str>,
    part_path: &Path,
    final_path: &Path,
    buffer_bytes: usize,
    task_id: &str,
    version_uuid: &str,
    cancel: &CancellationToken,
    sink: Arc<dyn BedrockProgressSink>,
    allowlist: UrlAllowlist,
) -> Result<u64> {
    if cancel.is_cancelled() {
        return Err(BedrockError::DownloadCancelled(
            "Download cancelled before starting".to_string(),
        ));
    }

    let parsed = Url::parse(url).map_err(|err| {
        BedrockError::NetworkError(format!("Invalid package download URL: {err}"))
    })?;
    if !allowlist.allows(&parsed) {
        return Err(BedrockError::NetworkError(format!(
            "Blocked untrusted package download URL host or scheme '{}'",
            parsed.scheme()
        )));
    }

    let parent = part_path.parent().ok_or_else(|| {
        BedrockError::InvalidPathOrTraversal("Download part path has no parent directory".to_string())
    })?;
    let long_parent = to_windows_long_path(parent);
    let long_part_path = to_windows_long_path(part_path);
    let long_final_path = to_windows_long_path(final_path);

    tokio::fs::create_dir_all(&long_parent)
        .await
        .map_err(|err| map_download_io_error(parent, err))?;
    let parent_meta = tokio::fs::symlink_metadata(&long_parent)
        .await
        .map_err(|err| map_download_io_error(parent, err))?;
    if is_reparse_point_or_symlink(&parent_meta) {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Refusing to download into symlinked or reparse directory '{}'",
            parent.display()
        )));
    }

    let mut digest = match expected_digest_b64 {
        Some(raw) => Some(StreamDigest::from_base64(raw)?),
        None => None,
    };

    let clamped_buffer = buffer_bytes
        .clamp(MIN_DOWNLOAD_BUFFER_BYTES as usize, MAX_DOWNLOAD_BUFFER_BYTES as usize);

    let result: std::result::Result<u64, (BedrockError, bool)> = async {
        for attempt in 0_u8..2 {
            let existing_len = match tokio::fs::symlink_metadata(&long_part_path).await {
                Ok(part_meta) => {
                    if is_reparse_point_or_symlink(&part_meta) || !part_meta.is_file() {
                        return Err((
                            BedrockError::InvalidPathOrTraversal(format!(
                                "Refusing to overwrite symlinked or reparse part file '{}'",
                                part_path.display()
                            )),
                            false,
                        ));
                    }
                    part_meta.len()
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => 0,
                Err(err) => return Err((map_download_io_error(part_path, err), false)),
            };

            let free_bytes = find_free_disk_bytes_opt(parent);
            if let Some(free) = free_bytes
                && free < MIN_FREE_DISK_FLOOR_BYTES
            {
                return Err((
                    BedrockError::InsufficientDiskSpace(format!(
                        "At least {MIN_FREE_DISK_FLOOR_BYTES} bytes of free space are required, found {free}"
                    )),
                    true,
                ));
            }

            let mut request = client
                .get(parsed.clone())
                .header(reqwest::header::ACCEPT_ENCODING, "identity");
            if existing_len > 0 {
                request = request.header(reqwest::header::RANGE, format!("bytes={existing_len}-"));
            }

            let response = tokio::select! {
                biased;
                () = cancel.cancelled() => {
                    return Err((
                        BedrockError::DownloadCancelled(
                            "Download cancelled while connecting".to_string(),
                        ),
                        true,
                    ));
                }
                res = request.send() => res.map_err(|err| {
                    (
                        BedrockError::NetworkError(format!("Failed to start package download: {err}")),
                        false,
                    )
                })?,
            };

            let status = response.status();
            if status == StatusCode::RANGE_NOT_SATISFIABLE && existing_len > 0 && attempt == 0 {
                remove_file_best_effort(&long_part_path).await;
                continue;
            }
            if status != StatusCode::OK && status != StatusCode::PARTIAL_CONTENT {
                return Err((
                    BedrockError::NetworkError(format!("Package download returned HTTP {status}")),
                    false,
                ));
            }

            let content_type = response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok());
            if let Err(err) = validate_package_content_type(content_type) {
                return Err((err, true));
            }

            let (resumed_offset, total_bytes, file) =
                if status == StatusCode::PARTIAL_CONTENT && existing_len > 0 {
                    let content_range = response
                        .headers()
                        .get(reqwest::header::CONTENT_RANGE)
                        .and_then(|value| value.to_str().ok())
                        .ok_or_else(|| {
                            (
                                BedrockError::NetworkError(
                                    "Server returned HTTP 206 without a Content-Range header"
                                        .to_string(),
                                ),
                                true,
                            )
                        })?;
                    let (range_start, range_total) = parse_content_range_start(content_range)
                        .ok_or_else(|| {
                            (
                                BedrockError::NetworkError(format!(
                                    "Invalid Content-Range header '{content_range}'"
                                )),
                                true,
                            )
                        })?;
                    if range_start != existing_len {
                        return Err((
                            BedrockError::NetworkError(format!(
                                "Content-Range start {range_start} did not match partial file length {existing_len}"
                            )),
                            true,
                        ));
                    }

                    let total_bytes = range_total
                        .or_else(|| response.content_length().map(|rem| existing_len.saturating_add(rem)));
                    if let Some(expected_len) = total_bytes {
                        let remaining = expected_len.saturating_sub(existing_len);
                        let required = remaining
                            .saturating_add(expected_len)
                            .saturating_add(EXTRACT_HEADROOM_BYTES);
                        if let Some(free) = free_bytes
                            && free < required
                        {
                            return Err((
                                BedrockError::InsufficientDiskSpace(format!(
                                    "Need at least {required} bytes free to resume and extract, found {free}"
                                )),
                                true,
                            ));
                        }
                    }

                    if let Some(ref mut hasher) = digest {
                        hasher.reset();
                        let mut existing_file = tokio::fs::File::open(&long_part_path)
                            .await
                            .map_err(|err| (map_download_io_error(part_path, err), false))?;
                        let mut hash_buf = vec![0_u8; clamped_buffer];
                        let mut hashed_bytes: u64 = 0;
                        loop {
                            if cancel.is_cancelled() {
                                return Err((
                                    BedrockError::DownloadCancelled(
                                        "Download cancelled while verifying partial file"
                                            .to_string(),
                                    ),
                                    true,
                                ));
                            }
                            let read_len = existing_file
                                .read(&mut hash_buf)
                                .await
                                .map_err(|err| (map_download_io_error(part_path, err), false))?;
                            if read_len == 0 {
                                break;
                            }
                            hasher.update(&hash_buf[..read_len]);
                            hashed_bytes = hashed_bytes.saturating_add(read_len as u64);
                        }
                        if hashed_bytes != existing_len {
                            return Err((
                                BedrockError::NetworkError(format!(
                                    "Partial file changed during resume verification: expected {existing_len} bytes, hashed {hashed_bytes}"
                                )),
                                true,
                            ));
                        }
                    }

                    let opened = tokio::fs::OpenOptions::new()
                        .write(true)
                        .append(true)
                        .open(&long_part_path)
                        .await
                        .map_err(|err| (map_download_io_error(part_path, err), false))?;
                    (existing_len, total_bytes, opened)
                } else if status == StatusCode::OK {
                    let total_bytes = response.content_length();
                    if let Some(expected_len) = total_bytes {
                        let required = expected_len
                            .saturating_mul(2)
                            .saturating_add(EXTRACT_HEADROOM_BYTES);
                        if let Some(free) = free_bytes
                            && free < required
                        {
                            return Err((
                                BedrockError::InsufficientDiskSpace(format!(
                                    "Need at least {required} bytes free for download and extraction, found {free}"
                                )),
                                true,
                            ));
                        }
                    }
                    if let Some(ref mut hasher) = digest {
                        hasher.reset();
                    }
                    let created = tokio::fs::File::create(&long_part_path)
                        .await
                        .map_err(|err| (map_download_io_error(part_path, err), false))?;
                    (0_u64, total_bytes, created)
                } else {
                    return Err((
                        BedrockError::NetworkError(
                            "Server returned unexpected HTTP 206 for a fresh download".to_string(),
                        ),
                        true,
                    ));
                };

            let mut writer = BufWriter::with_capacity(clamped_buffer, file);
            let mut stream = response.bytes_stream();
            let mut downloaded_bytes = resumed_offset;
            let mut session_bytes: u64 = 0;
            let started = Instant::now();
            let mut last_emit = Instant::now();

            sink.on_download_progress(BedrockDownloadProgressEvent {
                task_id: task_id.to_string(),
                version_uuid: version_uuid.to_string(),
                downloaded_bytes,
                total_bytes,
                speed_bps: 0,
                phase: BedrockDownloadPhase::Downloading,
            });

            loop {
                let next_item = tokio::select! {
                    biased;
                    () = cancel.cancelled() => {
                        return Err((
                            BedrockError::DownloadCancelled("Download cancelled by user".to_string()),
                            true,
                        ));
                    }
                    item = stream.next() => item,
                };

                let Some(chunk_result) = next_item else {
                    break;
                };

                let chunk = chunk_result.map_err(|err| {
                    (
                        BedrockError::NetworkError(format!("Download stream interrupted: {err}")),
                        false,
                    )
                })?;
                if let Some(ref mut hasher) = digest {
                    hasher.update(&chunk);
                }
                writer.write_all(&chunk).await.map_err(|err| {
                    let mapped = map_download_io_error(part_path, err);
                    let delete_part = matches!(mapped, BedrockError::InsufficientDiskSpace(_));
                    (mapped, delete_part)
                })?;
                let chunk_len = chunk.len() as u64;
                downloaded_bytes = downloaded_bytes.saturating_add(chunk_len);
                session_bytes = session_bytes.saturating_add(chunk_len);

                if last_emit.elapsed() >= PROGRESS_THROTTLE {
                    let speed_bps = compute_speed_bps(session_bytes, started.elapsed());
                    sink.on_download_progress(BedrockDownloadProgressEvent {
                        task_id: task_id.to_string(),
                        version_uuid: version_uuid.to_string(),
                        downloaded_bytes,
                        total_bytes,
                        speed_bps,
                        phase: BedrockDownloadPhase::Downloading,
                    });
                    last_emit = Instant::now();
                }
            }

            let speed_bps = compute_speed_bps(session_bytes, started.elapsed());
            sink.on_download_progress(BedrockDownloadProgressEvent {
                task_id: task_id.to_string(),
                version_uuid: version_uuid.to_string(),
                downloaded_bytes,
                total_bytes,
                speed_bps,
                phase: BedrockDownloadPhase::Downloading,
            });

            writer.flush().await.map_err(|err| {
                let mapped = map_download_io_error(part_path, err);
                let delete_part = matches!(mapped, BedrockError::InsufficientDiskSpace(_));
                (mapped, delete_part)
            })?;
            writer
                .get_ref()
                .sync_all()
                .await
                .map_err(|err| (map_download_io_error(part_path, err), false))?;
            drop(writer);

            if cancel.is_cancelled() {
                return Err((
                    BedrockError::DownloadCancelled(
                        "Download cancelled before finalizing file".to_string(),
                    ),
                    true,
                ));
            }

            sink.on_download_progress(BedrockDownloadProgressEvent {
                task_id: task_id.to_string(),
                version_uuid: version_uuid.to_string(),
                downloaded_bytes,
                total_bytes,
                speed_bps,
                phase: BedrockDownloadPhase::Verifying,
            });

            let part_meta = tokio::fs::metadata(&long_part_path)
                .await
                .map_err(|err| (map_download_io_error(part_path, err), false))?;
            if part_meta.len() == 0 {
                return Err((
                    BedrockError::NetworkError("Downloaded package file is empty".to_string()),
                    true,
                ));
            }
            if let Some(expected_len) = total_bytes
                && part_meta.len() != expected_len
            {
                return Err((
                    BedrockError::NetworkError(format!(
                        "Downloaded package size mismatch: expected {expected_len} bytes, got {}",
                        part_meta.len()
                    )),
                    true,
                ));
            }
            if let Some(hasher) = digest
                && let Err(err) = hasher.verify()
            {
                return Err((err, true));
            }

            tokio::fs::rename(&long_part_path, &long_final_path)
                .await
                .map_err(|err| (map_download_io_error(final_path, err), false))?;
            return Ok(downloaded_bytes);
        }

        Err((
            BedrockError::NetworkError("Package download range retry exhausted".to_string()),
            true,
        ))
    }
    .await;

    match result {
        Ok(bytes) => Ok(bytes),
        Err((err, delete_part)) => {
            if delete_part {
                remove_file_best_effort(&long_part_path).await;
            }
            Err(err)
        }
    }
}

pub(crate) struct CleanupDirGuard {
    path: Option<PathBuf>,
}

impl CleanupDirGuard {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    pub(crate) fn disarm(&mut self) {
        self.path = None;
    }
}

impl Drop for CleanupDirGuard {
    fn drop(&mut self) {
        if let Some(ref path) = self.path {
            let long_path = to_windows_long_path(path);
            if long_path.exists()
                && let Err(err) = std::fs::remove_dir_all(&long_path)
            {
                tracing::warn!(
                    "Failed to clean up staging directory '{}': {err}",
                    path.display()
                );
            }
        }
    }
}

fn is_resource_or_split_package(lower_file_name: &str) -> bool {
    lower_file_name.contains("scale-")
        || lower_file_name.contains("language-")
        || lower_file_name.contains("split")
        || lower_file_name.contains(".resource")
}

fn select_nested_bundle_package(staging_dir: &Path) -> Result<PathBuf> {
    let long_staging = to_windows_long_path(staging_dir);
    let entries = std::fs::read_dir(&long_staging)
        .map_err(|err| map_download_io_error(staging_dir, err))?;
    let mut saw_encrypted = false;
    let mut best: Option<((u8, u8), PathBuf)> = None;

    for item in entries {
        let entry = item.map_err(|err| map_download_io_error(staging_dir, err))?;
        let candidate_path = staging_dir.join(entry.file_name());
        let long_candidate = to_windows_long_path(&candidate_path);
        let meta = std::fs::symlink_metadata(&long_candidate)
            .map_err(|err| map_download_io_error(&candidate_path, err))?;
        if is_reparse_point_or_symlink(&meta) || !meta.is_file() {
            continue;
        }

        let lower_name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if lower_name.ends_with(".eappx") || lower_name.ends_with(".emsix") {
            saw_encrypted = true;
            continue;
        }
        if !lower_name.ends_with(".appx") && !lower_name.ends_with(".msix") {
            continue;
        }

        let is_main = u8::from(!is_resource_or_split_package(&lower_name));
        let arch_rank = package_arch_rank(&lower_name, false);
        let rank = (is_main, arch_rank);
        let should_replace = match best {
            None => true,
            Some((existing_rank, _)) => rank > existing_rank,
        };
        if should_replace {
            best = Some((rank, candidate_path));
        }
    }

    if let Some((_, selected)) = best {
        return Ok(selected);
    }

    if saw_encrypted {
        return Err(BedrockError::StoreLicenseOrDependencyMissing(
            "Bundle contains only encrypted nested packages (.eappx/.emsix), which cannot be extracted loosely."
                .to_string(),
        ));
    }

    Err(BedrockError::NetworkError(
        "Bundle does not contain an extractable nested .appx or .msix package".to_string(),
    ))
}

fn extract_single_zip_to_dir(
    archive_path: &Path,
    staging_dir: &Path,
    canonical_staging: &Path,
    task_id: &str,
    version_uuid: &str,
    buffer_bytes: usize,
    prior_extracted_bytes: u64,
    cancel: &CancellationToken,
    sink: &dyn BedrockProgressSink,
) -> Result<u64> {
    let archive_file = File::open(to_windows_long_path(archive_path))
        .map_err(|err| map_download_io_error(archive_path, err))?;
    let archive_reader = BufReader::with_capacity(256 * 1024, archive_file);
    let mut archive = ZipArchive::new(archive_reader).map_err(|err| {
        BedrockError::NetworkError(format!("Failed to open downloaded package archive: {err}"))
    })?;

    let total_entries = archive.len() as u64;
    let mut declared_uncompressed: u64 = 0;
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index).map_err(|err| {
            BedrockError::NetworkError(format!("Failed to inspect archive entry {index}: {err}"))
        })?;
        declared_uncompressed = declared_uncompressed.saturating_add(entry.size());
        if prior_extracted_bytes.saturating_add(declared_uncompressed)
            > MAX_UNCOMPRESSED_EXTRACT_BYTES
        {
            return Err(BedrockError::InsufficientDiskSpace(format!(
                "Archive exceeds maximum allowed extracted size of {MAX_UNCOMPRESSED_EXTRACT_BYTES} bytes"
            )));
        }
    }
    let versions_free_bytes = find_free_disk_bytes_opt(staging_dir);
    let extract_required = declared_uncompressed.saturating_add(EXTRACT_HEADROOM_BYTES);
    if let Some(free) = versions_free_bytes
        && free < extract_required
    {
        return Err(BedrockError::InsufficientDiskSpace(format!(
            "Need at least {extract_required} bytes free on versions drive, found {free}"
        )));
    }

    let clamped_buffer = buffer_bytes
        .clamp(MIN_DOWNLOAD_BUFFER_BYTES as usize, MAX_DOWNLOAD_BUFFER_BYTES as usize);
    let mut buffer = vec![0_u8; clamped_buffer];
    let mut verified_dirs: HashSet<PathBuf> = HashSet::new();
    let mut processed_entries: u64 = 0;
    let mut extracted_bytes: u64 = 0;
    let mut last_emit = Instant::now();

    for index in 0..archive.len() {
        if cancel.is_cancelled() {
            return Err(BedrockError::DownloadCancelled(
                "Extraction cancelled by user".to_string(),
            ));
        }

        let mut entry = archive.by_index(index).map_err(|err| {
            BedrockError::NetworkError(format!("Failed to read archive entry {index}: {err}"))
        })?;
        let raw_name = entry
            .name()
            .map_err(|err| {
                BedrockError::ZipSlipDetected(format!(
                    "Archive entry {index} has invalid filename encoding: {err}"
                ))
            })?
            .into_owned();

        validate_zip_entry_name(&raw_name)?;
        if entry.is_symlink() {
            return Err(BedrockError::ZipSlipDetected(format!(
                "Archive entry '{raw_name}' is a symbolic link"
            )));
        }

        let relative = entry.enclosed_name().ok_or_else(|| {
            BedrockError::ZipSlipDetected(format!(
                "Archive entry '{raw_name}' attempts to escape destination root"
            ))
        })?;

        if relative.as_os_str().is_empty() {
            processed_entries = processed_entries.saturating_add(1);
            continue;
        }

        if !entry.is_dir() && is_top_level_appx_signature(&relative) {
            processed_entries = processed_entries.saturating_add(1);
            continue;
        }

        let out_path = staging_dir.join(&relative);
        if !out_path.starts_with(staging_dir) {
            return Err(BedrockError::ZipSlipDetected(format!(
                "Archive entry '{raw_name}' escaped staging directory"
            )));
        }

        if entry.is_dir() || raw_name.ends_with('/') || raw_name.ends_with('\\') {
            if !verified_dirs.contains(&out_path) {
                ensure_safe_dir_inside(staging_dir, canonical_staging, &out_path, &raw_name)?;
                verified_dirs.insert(out_path);
            }
        } else {
            let parent = out_path.parent().ok_or_else(|| {
                BedrockError::ZipSlipDetected(format!(
                    "Archive entry '{raw_name}' has no parent directory"
                ))
            })?;
            if !verified_dirs.contains(parent) {
                ensure_safe_dir_inside(staging_dir, canonical_staging, parent, &raw_name)?;
                verified_dirs.insert(parent.to_path_buf());
            }

            let long_out_path = to_windows_long_path(&out_path);
            if let Ok(existing_meta) = std::fs::symlink_metadata(&long_out_path)
                && is_reparse_point_or_symlink(&existing_meta)
            {
                return Err(BedrockError::ZipSlipDetected(format!(
                    "Target output path for '{raw_name}' is a symlink or reparse point"
                )));
            }

            let mut out_file = File::create(&long_out_path)
                .map_err(|err| map_download_io_error(&out_path, err))?;

            loop {
                if cancel.is_cancelled() {
                    return Err(BedrockError::DownloadCancelled(
                        "Extraction cancelled by user".to_string(),
                    ));
                }
                let bytes_read = entry.read(&mut buffer).map_err(|err| {
                    BedrockError::NetworkError(format!(
                        "Failed while extracting archive entry '{raw_name}': {err}"
                    ))
                })?;
                if bytes_read == 0 {
                    break;
                }
                out_file
                    .write_all(&buffer[..bytes_read])
                    .map_err(|err| map_download_io_error(&out_path, err))?;
                extracted_bytes = extracted_bytes.saturating_add(bytes_read as u64);
                if prior_extracted_bytes.saturating_add(extracted_bytes)
                    > MAX_UNCOMPRESSED_EXTRACT_BYTES
                {
                    return Err(BedrockError::InsufficientDiskSpace(format!(
                        "Archive exceeded maximum allowed extracted size of {MAX_UNCOMPRESSED_EXTRACT_BYTES} bytes"
                    )));
                }

                if last_emit.elapsed() >= PROGRESS_THROTTLE {
                    sink.on_extract_progress(BedrockExtractProgressEvent {
                        task_id: task_id.to_string(),
                        version_uuid: version_uuid.to_string(),
                        processed_entries,
                        total_entries,
                        extracted_bytes,
                    });
                    last_emit = Instant::now();
                }
            }
        }

        processed_entries = processed_entries.saturating_add(1);
        if last_emit.elapsed() >= PROGRESS_THROTTLE {
            sink.on_extract_progress(BedrockExtractProgressEvent {
                task_id: task_id.to_string(),
                version_uuid: version_uuid.to_string(),
                processed_entries,
                total_entries,
                extracted_bytes,
            });
            last_emit = Instant::now();
        }
    }

    sink.on_extract_progress(BedrockExtractProgressEvent {
        task_id: task_id.to_string(),
        version_uuid: version_uuid.to_string(),
        processed_entries,
        total_entries,
        extracted_bytes,
    });

    Ok(extracted_bytes)
}

pub fn extract_appx_streaming(
    archive_path: &Path,
    versions_root: &Path,
    version_uuid: &str,
    task_id: &str,
    buffer_bytes: usize,
    cancel: &CancellationToken,
    sink: &dyn BedrockProgressSink,
) -> Result<u64> {
    validate_directory_name(version_uuid)?;
    validate_directory_name(task_id)?;

    if cancel.is_cancelled() {
        return Err(BedrockError::DownloadCancelled(
            "Extraction cancelled before starting".to_string(),
        ));
    }

    let long_versions_root = to_windows_long_path(versions_root);
    std::fs::create_dir_all(&long_versions_root)
        .map_err(|err| map_download_io_error(versions_root, err))?;
    let root_meta = std::fs::symlink_metadata(&long_versions_root)
        .map_err(|err| map_download_io_error(versions_root, err))?;
    if is_reparse_point_or_symlink(&root_meta) {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Refusing to extract into symlinked or reparse versions root '{}'",
            versions_root.display()
        )));
    }

    let staging_dir = versions_root.join(format!(".extracting-{task_id}"));
    let long_staging_dir = to_windows_long_path(&staging_dir);
    let target_dir = versions_root.join(version_uuid);
    let long_target_dir = to_windows_long_path(&target_dir);

    if let Ok(meta) = std::fs::symlink_metadata(&long_staging_dir) {
        if is_reparse_point_or_symlink(&meta) {
            return Err(BedrockError::InvalidPathOrTraversal(format!(
                "Staging path '{}' is a symlink or reparse point",
                staging_dir.display()
            )));
        }
        std::fs::remove_dir_all(&long_staging_dir)
            .map_err(|err| map_download_io_error(&staging_dir, err))?;
    }

    std::fs::create_dir_all(&long_staging_dir)
        .map_err(|err| map_download_io_error(&staging_dir, err))?;
    let mut staging_guard = CleanupDirGuard::new(staging_dir.clone());
    let canonical_staging = std::fs::canonicalize(&long_staging_dir)
        .map_err(|err| map_download_io_error(&staging_dir, err))?;

    let mut extracted_bytes = extract_single_zip_to_dir(
        archive_path,
        &staging_dir,
        &canonical_staging,
        task_id,
        version_uuid,
        buffer_bytes,
        0,
        cancel,
        sink,
    )?;

    let has_appx_manifest = to_windows_long_path(&staging_dir.join("AppxManifest.xml")).is_file();
    let has_bundle_manifest = to_windows_long_path(
        &staging_dir
            .join("AppxMetadata")
            .join("AppxBundleManifest.xml"),
    )
    .is_file();

    if !has_appx_manifest && has_bundle_manifest {
        let nested_package = select_nested_bundle_package(&staging_dir)?;
        let inner_id = Uuid::new_v4();
        let inner_staging = versions_root.join(format!(".inner-extract-{inner_id}"));
        let long_inner_staging = to_windows_long_path(&inner_staging);
        std::fs::create_dir_all(&long_inner_staging)
            .map_err(|err| map_download_io_error(&inner_staging, err))?;
        let mut inner_guard = CleanupDirGuard::new(inner_staging.clone());
        let canonical_inner = std::fs::canonicalize(&long_inner_staging)
            .map_err(|err| map_download_io_error(&inner_staging, err))?;

        let inner_extracted = extract_single_zip_to_dir(
            &nested_package,
            &inner_staging,
            &canonical_inner,
            task_id,
            version_uuid,
            buffer_bytes,
            extracted_bytes,
            cancel,
            sink,
        )?;

        if !to_windows_long_path(&inner_staging.join("AppxManifest.xml")).is_file() {
            return Err(BedrockError::NetworkError(
                "Extracted nested package is missing AppxManifest.xml".to_string(),
            ));
        }

        let outer_backup = versions_root.join(format!(".bundle-outer-{inner_id}"));
        let long_outer_backup = to_windows_long_path(&outer_backup);
        std::fs::rename(&long_staging_dir, &long_outer_backup)
            .map_err(|err| map_download_io_error(&staging_dir, err))?;
        let mut outer_guard = CleanupDirGuard::new(outer_backup.clone());
        if let Err(err) = std::fs::rename(&long_inner_staging, &long_staging_dir) {
            if let Err(restore_err) = std::fs::rename(&long_outer_backup, &long_staging_dir) {
                tracing::warn!(
                    "Failed to restore outer bundle staging directory '{}' from '{}': {restore_err}",
                    staging_dir.display(),
                    outer_backup.display()
                );
            } else {
                outer_guard.disarm();
            }
            return Err(map_download_io_error(&staging_dir, err));
        }
        inner_guard.disarm();
        drop(outer_guard);
        extracted_bytes = inner_extracted;
    }

    if !to_windows_long_path(&staging_dir.join("AppxManifest.xml")).is_file() {
        if to_windows_long_path(&staging_dir.join("MicrosoftGame.config")).is_file() {
            return Err(BedrockError::NetworkError(
                "Extracted archive is a GDK package rather than a UWP .appx package. Refresh the version catalog and retry."
                    .to_string(),
            ));
        }
        return Err(BedrockError::NetworkError(
            "Extracted package is missing AppxManifest.xml".to_string(),
        ));
    }

    if cancel.is_cancelled() {
        return Err(BedrockError::DownloadCancelled(
            "Extraction cancelled before committing version directory".to_string(),
        ));
    }

    let mut replacing_dir: Option<PathBuf> = None;
    match std::fs::symlink_metadata(&long_target_dir) {
        Ok(meta) => {
            if is_reparse_point_or_symlink(&meta) {
                return Err(BedrockError::InvalidPathOrTraversal(format!(
                    "Refusing to overwrite symlinked or reparse version directory '{}'",
                    target_dir.display()
                )));
            }
            let backup_path = versions_root.join(format!(".replacing-{task_id}"));
            std::fs::rename(&long_target_dir, to_windows_long_path(&backup_path))
                .map_err(|err| map_download_io_error(&target_dir, err))?;
            replacing_dir = Some(backup_path);
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(map_download_io_error(&target_dir, err)),
    }

    if let Err(err) = std::fs::rename(&long_staging_dir, &long_target_dir) {
        if let Some(ref backup_path) = replacing_dir
            && let Err(restore_err) =
                std::fs::rename(to_windows_long_path(backup_path), &long_target_dir)
        {
            tracing::warn!(
                "Failed to restore previous version directory '{}' from '{}': {restore_err}",
                target_dir.display(),
                backup_path.display()
            );
            let msg = format!(
                "Failed to commit '{}' ({err}) and failed to restore previous version from '{}' ({restore_err})",
                target_dir.display(),
                backup_path.display()
            );
            return Err(if is_io_locked_or_access_denied(&err) {
                BedrockError::IoLocked(msg)
            } else {
                BedrockError::NetworkError(msg)
            });
        }
        return Err(map_download_io_error(&target_dir, err));
    }

    staging_guard.disarm();

    if let Some(ref backup_path) = replacing_dir
        && let Err(err) = std::fs::remove_dir_all(to_windows_long_path(backup_path))
    {
        tracing::warn!(
            "Failed to clean up replaced version directory '{}': {err}",
            backup_path.display()
        );
    }

    Ok(extracted_bytes)
}

pub(crate) fn validate_zip_entry_name(raw_name: &str) -> Result<()> {
    if raw_name.contains('\0') {
        return Err(BedrockError::ZipSlipDetected(
            "Archive entry name contains null byte".to_string(),
        ));
    }
    if raw_name.starts_with('/') || raw_name.starts_with('\\') {
        return Err(BedrockError::ZipSlipDetected(format!(
            "Archive entry '{raw_name}' uses an absolute path"
        )));
    }
    if raw_name.contains(':') {
        return Err(BedrockError::ZipSlipDetected(format!(
            "Archive entry '{raw_name}' contains a forbidden colon or drive prefix"
        )));
    }
    for segment in raw_name.split(['/', '\\']) {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return Err(BedrockError::ZipSlipDetected(format!(
                "Archive entry '{raw_name}' contains parent directory traversal"
            )));
        }
        if segment.ends_with('.') || segment.ends_with(' ') {
            return Err(BedrockError::ZipSlipDetected(format!(
                "Archive entry '{raw_name}' contains a segment ending with a dot or space"
            )));
        }
        let stem = segment.split('.').next().unwrap_or(segment);
        if RESERVED_WINDOWS_NAMES.contains(&stem.to_ascii_uppercase().as_str()) {
            return Err(BedrockError::ZipSlipDetected(format!(
                "Archive entry '{raw_name}' uses a reserved Windows device name"
            )));
        }
    }
    Ok(())
}

fn is_top_level_appx_signature(relative: &Path) -> bool {
    let mut normal_components = relative
        .components()
        .filter(|component| !matches!(component, std::path::Component::CurDir));
    matches!(
        (normal_components.next(), normal_components.next()),
        (Some(std::path::Component::Normal(name)), None)
            if name.to_string_lossy().eq_ignore_ascii_case("AppxSignature.p7x")
    )
}

pub(crate) fn ensure_safe_dir_inside(
    staging_dir: &Path,
    canonical_staging: &Path,
    dir: &Path,
    raw_name: &str,
) -> Result<()> {
    let relative = dir.strip_prefix(staging_dir).map_err(|_| {
        BedrockError::ZipSlipDetected(format!(
            "Archive entry '{raw_name}' escaped staging directory"
        ))
    })?;

    let mut current = staging_dir.to_path_buf();
    for component in relative.components() {
        current.push(component);
        let long_current = to_windows_long_path(&current);
        if let Ok(meta) = std::fs::symlink_metadata(&long_current)
            && is_reparse_point_or_symlink(&meta)
        {
            return Err(BedrockError::ZipSlipDetected(format!(
                "Archive entry '{raw_name}' traverses a symlink or reparse point"
            )));
        }
    }

    let long_dir = to_windows_long_path(dir);
    std::fs::create_dir_all(&long_dir).map_err(|err| map_download_io_error(dir, err))?;
    let canonical_dir =
        std::fs::canonicalize(&long_dir).map_err(|err| map_download_io_error(dir, err))?;
    if !canonical_dir.starts_with(canonical_staging) {
        return Err(BedrockError::ZipSlipDetected(format!(
            "Resolved directory for archive entry '{raw_name}' escapes staging root"
        )));
    }
    Ok(())
}

pub(crate) async fn update_version_status(
    pool: &SqlitePool,
    version_uuid: &str,
    status: BedrockVersionStatus,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    sqlx::query("UPDATE bedrock_versions SET status = ?, updated_at = ? WHERE uuid = ?")
        .bind(status.as_str())
        .bind(&now)
        .bind(version_uuid)
        .execute(pool)
        .await?;
    Ok(())
}

pub(crate) async fn remove_file_best_effort(path: &Path) {
    match tokio::fs::remove_file(path).await {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            tracing::warn!("Failed to remove file '{}': {err}", path.display());
        }
    }
}

fn compute_speed_bps(downloaded_bytes: u64, elapsed: Duration) -> u64 {
    let elapsed_secs = elapsed.as_secs_f64();
    if elapsed_secs > 0.001 {
        (downloaded_bytes as f64 / elapsed_secs) as u64
    } else {
        0
    }
}

pub(crate) fn map_download_io_error(path: &Path, err: std::io::Error) -> BedrockError {
    if is_io_locked_or_access_denied(&err) {
        BedrockError::IoLocked(format!("Path '{}' is locked: {err}", path.display()))
    } else if err.kind() == std::io::ErrorKind::StorageFull || err.raw_os_error() == Some(112) {
        BedrockError::InsufficientDiskSpace(format!(
            "Insufficient disk space at '{}': {err}",
            path.display()
        ))
    } else {
        BedrockError::NetworkError(format!(
            "I/O failure at '{}': {err}",
            path.display()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use tempfile::TempDir;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    struct NoopSink;

    impl BedrockProgressSink for NoopSink {
        fn on_download_progress(&self, _event: BedrockDownloadProgressEvent) {}
        fn on_extract_progress(&self, _event: BedrockExtractProgressEvent) {}
        fn on_task_finished(&self, _event: BedrockTaskFinishedEvent) {}
    }

    fn build_zip_bytes(
        entries: &[(&str, &[u8])],
    ) -> std::result::Result<Vec<u8>, Box<dyn std::error::Error>> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, content) in entries {
            writer.start_file(*name, options)?;
            writer.write_all(content)?;
        }
        Ok(writer.finish()?.into_inner())
    }

    #[test]
    fn extract_appx_streaming_unpacks_nested_x64_appx_from_bundle()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new()?;
        let versions_root = tmp.path().join("versions");
        let bundle_path = tmp.path().join("minecraft.appxbundle");
        let version_uuid = "11111111-2222-3333-4444-555555555555";
        let task_id = "66666666-7777-8888-9999-000000000000";

        let arm64_bytes = build_zip_bytes(&[("arm64_dummy.txt", b"wrong-arch")])?;
        let x64_bytes = build_zip_bytes(&[
            ("AppxManifest.xml", b"<Package/>"),
            ("Minecraft.Windows.exe", b"MZ-minecraft-x64"),
        ])?;
        let bundle_bytes = build_zip_bytes(&[
            ("AppxMetadata/AppxBundleManifest.xml", b"<Bundle/>"),
            ("Minecraft_arm64.appx", &arm64_bytes),
            ("Minecraft_x64.appx", &x64_bytes),
        ])?;
        std::fs::write(&bundle_path, bundle_bytes)?;

        let sink = NoopSink;
        let cancel = CancellationToken::new();
        let extracted = extract_appx_streaming(
            &bundle_path,
            &versions_root,
            version_uuid,
            task_id,
            65_536,
            &cancel,
            &sink,
        )?;

        let final_dir = versions_root.join(version_uuid);
        assert!(final_dir.join("AppxManifest.xml").is_file());
        assert_eq!(
            std::fs::read(final_dir.join("Minecraft.Windows.exe"))?,
            b"MZ-minecraft-x64"
        );
        assert_eq!(
            extracted,
            (b"<Package/>".len() + b"MZ-minecraft-x64".len()) as u64
        );
        assert!(!versions_root.join(format!(".extracting-{task_id}")).exists());
        for entry in std::fs::read_dir(&versions_root)? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            assert!(!name.starts_with(".inner-extract-"));
            assert!(!name.starts_with(".bundle-outer-"));
        }
        Ok(())
    }
}
