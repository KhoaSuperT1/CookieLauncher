use crate::BedrockState;
use crate::backend::BedrockPackageBackend;
use crate::downloader::BedrockProgressSink;
use crate::error::{BedrockError, Result};
use crate::installations::{fetch_installation, is_reparse_point_or_symlink};
use crate::models::{
    BedrockLaunchResult, BedrockPackageFormat, BedrockPackageProgressEvent, BedrockPackageStage,
    BedrockVersionStatus,
};
use crate::mojang_data::{
    ProgressCallback, default_uwp_com_mojang_dir, maybe_auto_backup_live_com_mojang_with_progress,
    sync_com_mojang_for_installation_with_progress,
};
use crate::paths::validate_no_parent_traversal;
use crate::system::{is_bedrock_running, is_developer_mode_enabled};
use crate::uwp_backend::UwpAppxBackend;
use crate::versions::{normalize_path_for_compare, resolve_concrete_version};
use chrono::Utc;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const LAUNCH_POLL_ATTEMPTS: usize = 10;
const LAUNCH_POLL_INTERVAL: Duration = Duration::from_millis(350);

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
        if !is_developer_mode_enabled() {
            return Err(BedrockError::DevModeDisabled(
                "Enable Windows Developer Mode before launching Minecraft Bedrock Edition"
                    .to_string(),
            ));
        }

        if is_bedrock_running() {
            return Err(BedrockError::GameAlreadyRunning(
                "Close Minecraft Bedrock Edition before launching another installation".to_string(),
            ));
        }

        let mut conn = state.db.pool().acquire().await?;
        let installation = fetch_installation(&mut conn, installation_id).await?;
        drop(conn);

        let version =
            resolve_concrete_version(state.db.pool(), &installation.version_uuid).await?;
        let _version_reservation = state
            .task_manager
            .reserve_version(&version.uuid, "launch")?;
        let backend: Arc<dyn BedrockPackageBackend> =
            Arc::from(crate::gdk_backend::backend_for_format(version.package_format));
        if !backend.supports_loose_registration() {
            return Err(crate::gdk_backend::gdk_pending_error());
        }

        if version.status != BedrockVersionStatus::Installed {
            return Err(BedrockError::VersionNotInstalled(format!(
                "Version '{}' is not downloaded yet. Download it from the Versions tab first.",
                version.version_name
            )));
        }

        let install_dir_str = version.install_dir.as_deref().ok_or_else(|| {
            BedrockError::VersionNotInstalled(format!(
                "Version '{}' has no extracted package directory. Download it from the Versions tab first.",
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
            .execute(state.db.pool())
            .await?;
            return Err(crate::gdk_backend::gdk_pending_error());
        }
        validate_install_manifest(&install_dir, backend.as_ref(), &version.version_name)?;

        let installed_packages =
            tokio::task::spawn_blocking(UwpAppxBackend::query_installed_packages)
                .await
                .map_err(|err| {
                    BedrockError::WinRtError(format!("Package query worker failed: {err}"))
                })??;

        let target_norm = normalize_path_for_compare(&install_dir);
        let already_registered = installed_packages.len() == 1
            && installed_packages[0].is_development_mode
            && installed_packages[0]
                .installed_location
                .as_deref()
                .is_some_and(|loc| normalize_path_for_compare(Path::new(loc)) == target_norm);
        let needs_switch = !already_registered;

        let settings = state.get_settings().await?;
        let live_com_mojang_dir = default_uwp_com_mojang_dir()?;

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
        let backup_progress =
            make_stage_progress_cb(&sink, &installation.id, &version.uuid, BedrockPackageStage::BackingUp);
        let backup_id = maybe_auto_backup_live_com_mojang_with_progress(
            state.db.pool(),
            &state.paths,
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
            state.db.pool(),
            &state.paths,
            &settings,
            &installation,
            &live_com_mojang_dir,
            false,
            Some(sync_progress),
        )
        .await?;
        let post_packages =
            tokio::task::spawn_blocking(UwpAppxBackend::query_installed_packages)
                .await
                .map_err(|err| {
                    BedrockError::WinRtError(format!("Package verify worker failed: {err}"))
                })??;
        let package_full_name = post_packages
            .into_iter()
            .next()
            .map(|pkg| pkg.full_name)
            .ok_or_else(|| {
                BedrockError::WinRtError(
                    "Minecraft Bedrock package could not be verified after registration".to_string(),
                )
            })?;

        emit_stage(
            sink.as_ref(),
            &installation.id,
            &version.uuid,
            BedrockPackageStage::Launching,
            92,
        );
        let launch_backend = Arc::clone(&backend);
        tokio::task::spawn_blocking(move || launch_backend.launch_app())
            .await
            .map_err(|err| BedrockError::WinRtError(format!("Launch worker failed: {err}")))??;

        let launched = wait_for_bedrock_running().await;

        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "UPDATE bedrock_installations
             SET last_played_at = ?, updated_at = ?
             WHERE id = ?",
        )
        .bind(&now)
        .bind(&now)
        .bind(&installation.id)
        .execute(state.db.pool())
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
}

#[cfg(windows)]
async fn wait_for_bedrock_running() -> bool {
    for attempt in 0..LAUNCH_POLL_ATTEMPTS {
        let running = tokio::task::spawn_blocking(is_bedrock_running)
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
) -> ProgressCallback {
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
