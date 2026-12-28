use crate::BedrockState;
use crate::backend::BedrockPackageBackend;
use crate::downloader::BedrockProgressSink;
use crate::error::{BedrockError, Result};
use crate::installations::{fetch_installation, is_reparse_point_or_symlink};
use crate::models::{
    BedrockDownloadProgressEvent, BedrockExtractProgressEvent, BedrockInstallation,
    BedrockLaunchResult, BedrockPackageFormat, BedrockPackageProgressEvent, BedrockPackageStage,
    BedrockTaskFinishedEvent, BedrockVersion, BedrockVersionStatus,
};
use crate::paths::validate_no_parent_traversal;
use crate::system::is_bedrock_running_async;
use crate::versions::resolve_concrete_version;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

const LAUNCH_POLL_ATTEMPTS: usize = 30;
const LAUNCH_POLL_INTERVAL: Duration = Duration::from_millis(500);

pub async fn launch_installation(
    state: &BedrockState,
    installation_id: &str,
    sink: Arc<dyn BedrockProgressSink>,
) -> Result<BedrockLaunchResult> {
    let _launch_guard = state.launch_lock.try_lock().map_err(|_| {
        BedrockError::IoLocked(
            "Another Bedrock launch, backup, or restore operation is already in progress"
                .to_string(),
        )
    })?;

    #[cfg(not(windows))]
    {
        let _ = (installation_id, sink);
        Err(BedrockError::UnsupportedPlatform(
            "Launching Minecraft Bedrock Edition is only supported on Windows".to_string(),
        ))
    }

    #[cfg(windows)]
    {
        if is_bedrock_running_async().await {
            return Err(BedrockError::GameAlreadyRunning(
                "Close Minecraft Bedrock Edition before launching another installation".to_string(),
            ));
        }

        let (db, paths) = {
            let storage = state.storage_read().await?;
            (storage.db.clone(), storage.paths.clone())
        };

        let mut conn = db.pool().acquire().await?;
        let installation = fetch_installation(&mut conn, installation_id).await?;
        drop(conn);

        let version = resolve_concrete_version(db.pool(), &installation.version_uuid).await?;
        let _version_reservation = state
            .task_manager
            .reserve_version(&version.uuid, "launch")?;

        match version.package_format {
            BedrockPackageFormat::UwpAppx => {
                launch_uwp_installation(state, &db, &paths, installation, version, sink).await
            }
            BedrockPackageFormat::GdkMsixvc => {
                launch_gdk_installation(state, &db, &paths, installation, version, sink).await
            }
        }
    }
}

#[cfg(windows)]
async fn launch_uwp_installation(
    state: &BedrockState,
    db: &crate::db::BedrockDb,
    paths: &crate::paths::BedrockPaths,
    installation: BedrockInstallation,
    mut version: BedrockVersion,
    sink: Arc<dyn BedrockProgressSink>,
) -> Result<BedrockLaunchResult> {
    use crate::mojang_data::{
        default_uwp_com_mojang_dir_for_channel, maybe_auto_backup_live_com_mojang_with_progress,
        sync_com_mojang_for_installation_with_progress,
    };
    use crate::system::is_developer_mode_enabled;
    use crate::uwp_backend::UwpAppxBackend;
    use crate::versions::normalize_path_for_compare;
    use chrono::Utc;
    use std::path::PathBuf;

    if !is_developer_mode_enabled() {
        return Err(BedrockError::DevModeDisabled(
            "Enable Windows Developer Mode before launching Minecraft Bedrock UWP packages"
                .to_string(),
        ));
    }

    let backend: Arc<dyn BedrockPackageBackend> =
        Arc::from(crate::gdk_backend::backend_for_format(BedrockPackageFormat::UwpAppx));

    let needs_download = version.status != BedrockVersionStatus::Installed
        || version
            .install_dir
            .as_deref()
            .is_none_or(|dir| !has_valid_uwp_install(dir, backend.as_ref()));

    if needs_download {
        version = crate::downloader::download_and_extract_uwp_inline(
            state,
            db,
            paths,
            &version,
            &installation.id,
            Arc::clone(&sink),
        )
        .await?;
    }

    let install_dir_str = version.install_dir.as_deref().ok_or_else(|| {
        BedrockError::VersionNotInstalled(format!(
            "Version '{}' has no extracted package directory after download.",
            version.version_name
        ))
    })?;
    validate_no_parent_traversal(install_dir_str)?;
    let install_dir = PathBuf::from(install_dir_str);
    validate_install_dir_exists(&install_dir, &version.version_name)?;
    if crate::gdk_backend::detect_package_format_on_disk(&install_dir)
        == BedrockPackageFormat::GdkMsixvc
    {
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "UPDATE bedrock_versions SET package_format = ?, updated_at = ? WHERE uuid = ?",
        )
        .bind(BedrockPackageFormat::GdkMsixvc.as_str())
        .bind(&now)
        .bind(&version.uuid)
        .execute(db.pool())
        .await?;
        return Err(BedrockError::NetworkError(format!(
            "Version '{}' is a GDK package rather than UWP. Refresh the version catalog and retry.",
            version.version_name
        )));
    }
    validate_install_manifest(&install_dir, backend.as_ref(), &version.version_name)?;

    let family_name = version.channel.package_family_name();
    let query_family = family_name.to_string();
    let installed_packages = tokio::task::spawn_blocking(move || {
        UwpAppxBackend::query_installed_packages_for_family(&query_family)
    })
    .await
    .map_err(|err| BedrockError::WinRtError(format!("Package query worker failed: {err}")))??;

    let target_norm = normalize_path_for_compare(&install_dir);
    let already_registered = installed_packages.len() == 1
        && installed_packages[0].is_development_mode
        && installed_packages[0]
            .installed_location
            .as_deref()
            .is_some_and(|loc| normalize_path_for_compare(Path::new(loc)) == target_norm);
    let needs_switch = !already_registered;

    let settings = crate::settings::get_settings(db.pool()).await?;
    let live_com_mojang_dir = default_uwp_com_mojang_dir_for_channel(version.channel)?;

    let previous_dev_location = installed_packages
        .iter()
        .find(|pkg| pkg.is_development_mode)
        .and_then(|pkg| pkg.installed_location.as_deref())
        .map(PathBuf::from);

    emit_stage(
        sink.as_ref(),
        &installation.id,
        &version.uuid,
        BedrockPackageStage::BackingUp,
        10,
    );
    let backup_progress = make_stage_progress_cb(
        &sink,
        &installation.id,
        &version.uuid,
        BedrockPackageStage::BackingUp,
    );
    let backup_id = maybe_auto_backup_live_com_mojang_with_progress(
        db.pool(),
        paths,
        &settings,
        &installation,
        &live_com_mojang_dir,
        Some(backup_progress),
    )
    .await?;

    if needs_switch {
        emit_stage(
            sink.as_ref(),
            &installation.id,
            &version.uuid,
            BedrockPackageStage::RemovingOld,
            35,
        );
        for package in installed_packages {
            let full_name = package.full_name;
            let remove_backend = Arc::clone(&backend);
            tokio::task::spawn_blocking(move || {
                remove_backend.unregister_preserving_data(&full_name)
            })
            .await
            .map_err(|err| {
                BedrockError::WinRtError(format!("Package removal worker failed: {err}"))
            })??;
        }

        emit_stage(
            sink.as_ref(),
            &installation.id,
            &version.uuid,
            BedrockPackageStage::Registering,
            65,
        );
        let register_dir = install_dir.clone();
        let register_backend = Arc::clone(&backend);
        let register_result = tokio::task::spawn_blocking(move || {
            register_backend.register_loose_package(&register_dir)
        })
        .await
        .map_err(|err| {
            BedrockError::WinRtError(format!("Package registration worker failed: {err}"))
        })?;

        if let Err(err) = register_result {
            if let Some(prev_loc) = previous_dev_location
                && backend.manifest_path(&prev_loc).is_file()
            {
                let rollback_backend = Arc::clone(&backend);
                let rollback_res = tokio::task::spawn_blocking(move || {
                    rollback_backend.register_loose_package(&prev_loc)
                })
                .await;
                if let Ok(Err(rollback_err)) = rollback_res {
                    tracing::warn!(
                        "Failed to re-register previous Minecraft package after error: {rollback_err}"
                    );
                }
            }
            return Err(err);
        }
    }

    emit_stage(
        sink.as_ref(),
        &installation.id,
        &version.uuid,
        BedrockPackageStage::SyncingData,
        72,
    );
    let sync_progress = make_stage_progress_cb(
        &sink,
        &installation.id,
        &version.uuid,
        BedrockPackageStage::SyncingData,
    );
    sync_com_mojang_for_installation_with_progress(
        db.pool(),
        paths,
        &settings,
        &installation,
        &live_com_mojang_dir,
        false,
        Some(sync_progress),
    )
    .await?;

    let verify_family = family_name.to_string();
    let post_packages = tokio::task::spawn_blocking(move || {
        UwpAppxBackend::query_installed_packages_for_family(&verify_family)
    })
    .await
    .map_err(|err| BedrockError::WinRtError(format!("Package verify worker failed: {err}")))??;
    let active_pkg = post_packages.into_iter().next().ok_or_else(|| {
        BedrockError::WinRtError(
            "Minecraft Bedrock package could not be verified after registration".to_string(),
        )
    })?;
    let package_full_name = active_pkg.full_name;
    let app_id = active_pkg
        .installed_location
        .as_deref()
        .map(|loc| crate::gdk_backend::read_application_id_with_default(Path::new(loc), "App"))
        .unwrap_or_else(|| "App".to_string());

    emit_stage(
        sink.as_ref(),
        &installation.id,
        &version.uuid,
        BedrockPackageStage::Launching,
        92,
    );
    let launch_family = family_name.to_string();
    let activated_pid = tokio::task::spawn_blocking(move || {
        crate::gdk_backend::activate_package_com(&launch_family, &app_id)
    })
    .await
    .map_err(|err| BedrockError::WinRtError(format!("Launch worker failed: {err}")))??;

    let launched = wait_for_bedrock_running(activated_pid).await;

    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "UPDATE bedrock_installations
         SET last_played_at = ?, updated_at = ?
         WHERE id = ?",
    )
    .bind(&now)
    .bind(&now)
    .bind(&installation.id)
    .execute(db.pool())
    .await?;

    if launched {
        emit_stage(
            sink.as_ref(),
            &installation.id,
            &version.uuid,
            BedrockPackageStage::Running,
            100,
        );
    }

    Ok(BedrockLaunchResult {
        installation_id: installation.id,
        version_uuid: version.uuid,
        package_full_name,
        launched,
        backup_id,
    })
}

#[cfg(windows)]
async fn launch_gdk_installation(
    state: &BedrockState,
    db: &crate::db::BedrockDb,
    paths: &crate::paths::BedrockPaths,
    installation: BedrockInstallation,
    version: BedrockVersion,
    sink: Arc<dyn BedrockProgressSink>,
) -> Result<BedrockLaunchResult> {
    use crate::downloader::{
        download_gdk_msixvc_streaming, emit_task_finished, find_cached_msixvc,
        resolve_versions_root, update_version_status,
    };
    use crate::gdk_backend::{
        GdkInstallStatus, activate_package_com, channel_matches_identity,
        deploy_gdk_package_with_recovery, evaluate_gdk_install, is_gaming_services_installed,
        parse_gdk_package_identity_from_full_name, read_application_id,
    };
    use crate::models::{
        MAX_DOWNLOAD_BUFFER_BYTES, MIN_DOWNLOAD_BUFFER_BYTES,
    };
    use crate::mojang_data::{
        default_gdk_com_mojang_dir_for_channel, ensure_live_com_mojang_not_reparse,
        gdk_user_com_mojang_dirs_for_channel, installation_has_com_mojang_data,
        maybe_auto_backup_live_com_mojang_with_progress,
        sync_com_mojang_for_installation_with_progress,
    };
    use crate::paths::to_windows_long_path;
    use crate::uwp_backend::UwpAppxBackend;
    use chrono::Utc;
    use tokio_util::sync::CancellationToken;
    use uuid::Uuid;

    let required_raw = version
        .package_full_name
        .as_deref()
        .unwrap_or(&version.update_id);
    let required = parse_gdk_package_identity_from_full_name(required_raw).ok_or_else(|| {
        BedrockError::NetworkError(format!(
            "Version '{}' has no recorded GDK package identity. Refresh the version catalog while online.",
            version.version_name
        ))
    })?;
    if !channel_matches_identity(version.channel, &required) {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "GDK package '{}' does not match channel '{}' family '{}'",
            required.full_name,
            version.channel.label(),
            version.channel.package_family_name()
        )));
    }

    let query_family = required.family_name.clone();
    let installed_packages = tokio::task::spawn_blocking(move || {
        UwpAppxBackend::query_installed_packages_for_family(&query_family)
    })
    .await
    .map_err(|err| BedrockError::WinRtError(format!("Package query worker failed: {err}")))??;

    let eval = evaluate_gdk_install(&required, &installed_packages);
    let settings = crate::settings::get_settings(db.pool()).await?;
    let versions_root = resolve_versions_root(paths, &settings)?;
    let live_com_mojang_dir = default_gdk_com_mojang_dir_for_channel(version.channel)?;

    let live_gdk_user_dirs = gdk_user_com_mojang_dirs_for_channel(version.channel)?;
    let has_live_gdk_data = live_com_mojang_dir.exists() || !live_gdk_user_dirs.is_empty();

    let mut backup_id: Option<String> = None;
    let active_pkg = if eval == GdkInstallStatus::Exact {
        let exact = installed_packages[0].clone();
        let now = Utc::now().to_rfc3339();
        let _ = sqlx::query(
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
        .bind(&required.full_name)
        .bind(&now)
        .bind(&now)
        .bind(&version.uuid)
        .execute(db.pool())
        .await;

        if has_live_gdk_data {
            emit_stage(
                sink.as_ref(),
                &installation.id,
                &version.uuid,
                BedrockPackageStage::BackingUp,
                10,
            );
            let backup_progress = make_stage_progress_cb(
                &sink,
                &installation.id,
                &version.uuid,
                BedrockPackageStage::BackingUp,
            );
            backup_id = maybe_auto_backup_live_com_mojang_with_progress(
                db.pool(),
                paths,
                &settings,
                &installation,
                &live_com_mojang_dir,
                Some(backup_progress),
            )
            .await?;
        }
        exact
    } else {
        if !tokio::task::spawn_blocking(is_gaming_services_installed)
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

        let http_client = state.http_client().await?;
        let buffer_bytes = (settings.download_buffer_bytes as usize)
            .clamp(MIN_DOWNLOAD_BUFFER_BYTES as usize, MAX_DOWNLOAD_BUFFER_BYTES as usize);

        let msixvc_path = match find_cached_msixvc(&versions_root, &version.uuid, &required.full_name) {
            Some(cached) => cached,
            None => {
                let urls = crate::versions::fetch_gdk_urls(db.pool(), &version.uuid).await?;
                if urls.is_empty() {
                    return Err(BedrockError::NetworkError(format!(
                        "No GDK CDN download URLs are catalogued for '{}' ({}). Refresh the version catalog while online.",
                        version.version_name, required.full_name
                    )));
                }
                let prev_status = version.status;
                let task_id = Uuid::new_v4().to_string();
                let cancel = CancellationToken::new();
                let task_guard = state
                    .task_manager
                    .register_inline_task(task_id.clone(), cancel.clone());
                if prev_status != BedrockVersionStatus::Installed {
                    let _ = update_version_status(
                        db.pool(),
                        &version.uuid,
                        BedrockVersionStatus::Downloading,
                    )
                    .await;
                }
                emit_stage(
                    sink.as_ref(),
                    &installation.id,
                    &version.uuid,
                    BedrockPackageStage::Downloading,
                    0,
                );
                let dl_sink: Arc<dyn BedrockProgressSink> = Arc::new(GdkLaunchDownloadSink {
                    inner: Arc::clone(&sink),
                    installation_id: installation.id.clone(),
                    version_uuid: version.uuid.clone(),
                    last_percent: AtomicU8::new(u8::MAX),
                });
                let dl_result = download_gdk_msixvc_streaming(
                    &http_client,
                    &urls,
                    &versions_root,
                    &version.uuid,
                    &required.full_name,
                    buffer_bytes,
                    &task_id,
                    &cancel,
                    dl_sink,
                )
                .await;
                drop(task_guard);
                emit_task_finished(sink.as_ref(), &task_id, &dl_result);
                match dl_result {
                    Ok(path) => path,
                    Err(err) => {
                        let next_status = if matches!(err, BedrockError::DownloadCancelled(_)) {
                            if prev_status == BedrockVersionStatus::Installed {
                                BedrockVersionStatus::Installed
                            } else {
                                BedrockVersionStatus::Remote
                            }
                        } else if prev_status == BedrockVersionStatus::Installed {
                            BedrockVersionStatus::Installed
                        } else {
                            BedrockVersionStatus::Failed
                        };
                        let _ = update_version_status(db.pool(), &version.uuid, next_status)
                            .await;
                        return Err(err);
                    }
                }
            }
        };

        let package_size = tokio::fs::metadata(to_windows_long_path(&msixvc_path))
            .await
            .map(|meta| i64::try_from(meta.len()).unwrap_or(i64::MAX))
            .ok();

        if has_live_gdk_data {
            emit_stage(
                sink.as_ref(),
                &installation.id,
                &version.uuid,
                BedrockPackageStage::BackingUp,
                40,
            );
            let backup_progress = make_stage_progress_cb(
                &sink,
                &installation.id,
                &version.uuid,
                BedrockPackageStage::BackingUp,
            );
            backup_id = maybe_auto_backup_live_com_mojang_with_progress(
                db.pool(),
                paths,
                &settings,
                &installation,
                &live_com_mojang_dir,
                Some(backup_progress),
            )
            .await?;
        }

        let verified = deploy_gdk_package_with_recovery(
            &required,
            &installed_packages,
            eval,
            &msixvc_path,
            settings.keep_downloaded_packages,
            |stage, pct| emit_stage(sink.as_ref(), &installation.id, &version.uuid, stage, pct),
        )
        .await?;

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
        .bind(&required.full_name)
        .bind(&now)
        .bind(&now)
        .bind(&version.uuid)
        .execute(db.pool())
        .await?;

        crate::versions::invalidate_store_gdk_sync_cache();

        verified
    };

    ensure_live_com_mojang_not_reparse(&live_com_mojang_dir)?;
    let has_profile_data =
        installation_has_com_mojang_data(paths, &installation.directory_name);
    if has_live_gdk_data || has_profile_data {
        emit_stage(
            sink.as_ref(),
            &installation.id,
            &version.uuid,
            BedrockPackageStage::SyncingData,
            82,
        );
        let sync_progress = make_stage_progress_cb(
            &sink,
            &installation.id,
            &version.uuid,
            BedrockPackageStage::SyncingData,
        );
        sync_com_mojang_for_installation_with_progress(
            db.pool(),
            paths,
            &settings,
            &installation,
            &live_com_mojang_dir,
            false,
            Some(sync_progress),
        )
        .await?;
    }

    let app_id = active_pkg
        .installed_location
        .as_deref()
        .map(|loc| read_application_id(Path::new(loc)))
        .unwrap_or_else(|| "Game".to_string());

    emit_stage(
        sink.as_ref(),
        &installation.id,
        &version.uuid,
        BedrockPackageStage::Launching,
        92,
    );
    let launch_family = required.family_name.clone();
    let activated_pid =
        tokio::task::spawn_blocking(move || activate_package_com(&launch_family, &app_id))
            .await
            .map_err(|err| BedrockError::WinRtError(format!("Launch worker failed: {err}")))??;

    let launched = wait_for_bedrock_running(activated_pid).await;

    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "UPDATE bedrock_installations
         SET last_played_at = ?, updated_at = ?
         WHERE id = ?",
    )
    .bind(&now)
    .bind(&now)
    .bind(&installation.id)
    .execute(db.pool())
    .await?;

    if launched {
        emit_stage(
            sink.as_ref(),
            &installation.id,
            &version.uuid,
            BedrockPackageStage::Running,
            100,
        );
    }

    Ok(BedrockLaunchResult {
        installation_id: installation.id,
        version_uuid: version.uuid,
        package_full_name: active_pkg.full_name,
        launched,
        backup_id,
    })
}

#[cfg(windows)]
struct GdkLaunchDownloadSink {
    inner: Arc<dyn BedrockProgressSink>,
    installation_id: String,
    version_uuid: String,
    last_percent: AtomicU8,
}

#[cfg(windows)]
impl BedrockProgressSink for GdkLaunchDownloadSink {
    fn on_download_progress(&self, event: BedrockDownloadProgressEvent) {
        let percent = event
            .total_bytes
            .filter(|total| *total > 0)
            .map(|total| ((event.downloaded_bytes.min(total) as u128 * 100) / total as u128) as u8)
            .unwrap_or(0)
            .min(99);
        self.inner.on_download_progress(event);
        if self.last_percent.swap(percent, Ordering::AcqRel) != percent {
            self.inner.on_package_progress(BedrockPackageProgressEvent {
                installation_id: self.installation_id.clone(),
                version_uuid: self.version_uuid.clone(),
                stage: BedrockPackageStage::Downloading,
                percent,
            });
        }
    }

    fn on_extract_progress(&self, event: BedrockExtractProgressEvent) {
        self.inner.on_extract_progress(event);
    }

    fn on_package_progress(&self, event: BedrockPackageProgressEvent) {
        self.inner.on_package_progress(event);
    }

    fn on_task_finished(&self, event: BedrockTaskFinishedEvent) {
        self.inner.on_task_finished(event);
    }
}

#[cfg(windows)]
fn has_valid_uwp_install(install_dir_str: &str, backend: &dyn BedrockPackageBackend) -> bool {
    if validate_no_parent_traversal(install_dir_str).is_err() {
        return false;
    }
    let dir = Path::new(install_dir_str);
    let Ok(dir_meta) = std::fs::symlink_metadata(dir) else {
        return false;
    };
    if is_reparse_point_or_symlink(&dir_meta) || !dir_meta.is_dir() {
        return false;
    }
    let manifest_path = backend.manifest_path(dir);
    std::fs::symlink_metadata(manifest_path)
        .is_ok_and(|meta| !is_reparse_point_or_symlink(&meta) && meta.is_file())
}

#[cfg(windows)]
async fn wait_for_bedrock_running(activated_pid: Option<u32>) -> bool {
    for attempt in 0..LAUNCH_POLL_ATTEMPTS {
        let running = tokio::task::spawn_blocking(move || {
            if let Some(pid) = activated_pid
                && crate::system::is_process_id_running(pid)
            {
                return true;
            }
            crate::system::is_bedrock_running()
        })
        .await
        .unwrap_or(false);
        if running {
            return true;
        }
        if attempt + 1 < LAUNCH_POLL_ATTEMPTS {
            tokio::time::sleep(LAUNCH_POLL_INTERVAL).await;
        }
    }
    false
}

#[cfg(windows)]
fn make_stage_progress_cb(
    sink: &Arc<dyn BedrockProgressSink>,
    installation_id: &str,
    version_uuid: &str,
    stage: BedrockPackageStage,
) -> crate::mojang_data::ProgressCallback {
    let sink_clone = Arc::clone(sink);
    let inst_id = installation_id.to_string();
    let ver_uuid = version_uuid.to_string();
    Arc::new(move |percent| {
        sink_clone.on_package_progress(BedrockPackageProgressEvent {
            installation_id: inst_id.clone(),
            version_uuid: ver_uuid.clone(),
            stage,
            percent,
        });
    })
}

#[cfg(windows)]
fn validate_install_dir_exists(install_dir: &Path, version_name: &str) -> Result<()> {
    let dir_meta = std::fs::symlink_metadata(install_dir).map_err(|err| {
        BedrockError::VersionNotInstalled(format!(
            "Version '{version_name}' files are missing at '{}' ({err}). Download it from the Versions tab first.",
            install_dir.display()
        ))
    })?;
    if is_reparse_point_or_symlink(&dir_meta) || !dir_meta.is_dir() {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Version '{version_name}' directory '{}' must be a regular directory",
            install_dir.display()
        )));
    }
    Ok(())
}

#[cfg(windows)]
fn validate_install_manifest(
    install_dir: &Path,
    backend: &dyn BedrockPackageBackend,
    version_name: &str,
) -> Result<()> {
    let manifest_path = backend.manifest_path(install_dir);
    let manifest_meta = std::fs::symlink_metadata(&manifest_path).map_err(|err| {
        BedrockError::VersionNotInstalled(format!(
            "Version '{version_name}' AppxManifest.xml is missing ({err}). Re-download it from the Versions tab."
        ))
    })?;
    if is_reparse_point_or_symlink(&manifest_meta) || !manifest_meta.is_file() {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Version '{version_name}' AppxManifest.xml must be a regular file"
        )));
    }

    Ok(())
}

#[cfg(windows)]
fn emit_stage(
    sink: &dyn BedrockProgressSink,
    installation_id: &str,
    version_uuid: &str,
    stage: BedrockPackageStage,
    percent: u8,
) {
    sink.on_package_progress(BedrockPackageProgressEvent {
        installation_id: installation_id.to_string(),
        version_uuid: version_uuid.to_string(),
        stage,
        percent,
    });
}
