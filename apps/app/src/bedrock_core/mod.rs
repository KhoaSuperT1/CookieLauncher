use bedrock_core::{
    BedrockBackup, BedrockClearCacheResult, BedrockDirectoryKind, BedrockDirectoryMigrationPlan,
    BedrockDirectoryMigrationProgressEvent, BedrockDirectoryMigrationResult,
    BedrockDownloadProgressEvent, BedrockErrorPayload, BedrockExtractProgressEvent,
    BedrockImportResult, BedrockInstallation, BedrockLaunchResult, BedrockPackageCacheStats,
    BedrockPackageProgressEvent, BedrockProgressSink, BedrockSettings, BedrockSettingsPatch,
    BedrockState, BedrockSystemStatus, BedrockTaskFinishedEvent, BedrockTaskHandle,
    BedrockVersion, CreateInstallationInput, UpdateInstallationInput,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tauri::Emitter;
use tokio::sync::OnceCell;

static BEDROCK_WATCH_GENERATION: AtomicU64 = AtomicU64::new(0);

fn spawn_bedrock_exit_watcher(app: tauri::AppHandle) {
    let generation = BEDROCK_WATCH_GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(4)).await;
        let mut saw_running = false;
        let mut not_running_streak = 0u32;
        let mut startup_polls = 0u32;

        loop {
            if BEDROCK_WATCH_GENERATION.load(Ordering::Acquire) != generation {
                break;
            }
            if !crate::performance::is_hidden_to_tray() {
                break;
            }

            if bedrock_core::is_bedrock_running_async().await {
                saw_running = true;
                not_running_streak = 0;
            } else if saw_running {
                not_running_streak += 1;
                if not_running_streak >= 2 {
                    crate::performance::restore_window_from_tray(&app);
                    break;
                }
            } else {
                startup_polls += 1;
                if startup_polls >= 10 {
                    crate::performance::restore_window_from_tray(&app);
                    break;
                }
            }

            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    });
}

struct TauriProgressSink(tauri::AppHandle);

impl BedrockProgressSink for TauriProgressSink {
    fn on_download_progress(&self, event: BedrockDownloadProgressEvent) {
        if let Err(err) = self.0.emit("bedrock://download-progress", event) {
            tracing::debug!("Failed to emit bedrock://download-progress: {err}");
        }
    }

    fn on_extract_progress(&self, event: BedrockExtractProgressEvent) {
        if let Err(err) = self.0.emit("bedrock://extract-progress", event) {
            tracing::debug!("Failed to emit bedrock://extract-progress: {err}");
        }
    }

    fn on_package_progress(&self, event: BedrockPackageProgressEvent) {
        if let Err(err) = self.0.emit("bedrock://package-progress", event) {
            tracing::debug!("Failed to emit bedrock://package-progress: {err}");
        }
    }

    fn on_task_finished(&self, event: BedrockTaskFinishedEvent) {
        if let Err(err) = self.0.emit("bedrock://task-finished", event) {
            tracing::debug!("Failed to emit bedrock://task-finished: {err}");
        }
    }

    fn on_migration_progress(&self, event: BedrockDirectoryMigrationProgressEvent) {
        if let Err(err) = self.0.emit("bedrock://migration-progress", event) {
            tracing::debug!("Failed to emit bedrock://migration-progress: {err}");
        }
    }
}

static BEDROCK_STATE: OnceCell<Arc<BedrockState>> = OnceCell::const_new();

pub async fn shutdown_if_initialized() {
    if let Some(state) = BEDROCK_STATE.get() {
        state.shutdown().await;
    }
}

pub fn is_busy_if_initialized() -> bool {
    let Some(state) = BEDROCK_STATE.get() else {
        return false;
    };
    state.task_manager.has_active_tasks() || state.launch_lock.try_lock().is_err()
}

async fn get_state() -> std::result::Result<Arc<BedrockState>, BedrockErrorPayload> {
    BEDROCK_STATE
        .get_or_try_init(|| async { BedrockState::init_default().await.map(Arc::new) })
        .await
        .cloned()
        .map_err(BedrockErrorPayload::from)
}

#[tauri::command]
pub async fn bedrock_get_system_status()
-> std::result::Result<BedrockSystemStatus, BedrockErrorPayload> {
    let state = get_state().await?;
    state
        .get_system_status()
        .await
        .map_err(BedrockErrorPayload::from)
}

#[tauri::command]
pub async fn bedrock_open_developer_settings() -> std::result::Result<(), BedrockErrorPayload> {
    tokio::task::spawn_blocking(bedrock_core::system::open_developer_settings)
        .await
        .map_err(|err| BedrockErrorPayload {
            code: "WINRT_ERROR".to_string(),
            message: format!("Failed to run developer settings task: {err}"),
            recoverable: true,
            action_hint: None,
        })?
        .map_err(BedrockErrorPayload::from)
}

#[tauri::command]
pub async fn bedrock_get_settings() -> std::result::Result<BedrockSettings, BedrockErrorPayload> {
    let state = get_state().await?;
    state
        .get_settings()
        .await
        .map_err(BedrockErrorPayload::from)
}

#[tauri::command]
pub async fn bedrock_update_settings(
    patch: BedrockSettingsPatch,
) -> std::result::Result<BedrockSettings, BedrockErrorPayload> {
    let state = get_state().await?;
    state
        .update_settings(patch)
        .await
        .map_err(BedrockErrorPayload::from)
}

#[tauri::command]
pub async fn bedrock_list_installations()
-> std::result::Result<Vec<BedrockInstallation>, BedrockErrorPayload> {
    let state = get_state().await?;
    state
        .list_installations()
        .await
        .map_err(BedrockErrorPayload::from)
}

#[tauri::command]
pub async fn bedrock_create_installation(
    input: CreateInstallationInput,
) -> std::result::Result<BedrockInstallation, BedrockErrorPayload> {
    let state = get_state().await?;
    state
        .create_installation(input)
        .await
        .map_err(BedrockErrorPayload::from)
}

#[tauri::command]
pub async fn bedrock_update_installation(
    input: UpdateInstallationInput,
) -> std::result::Result<BedrockInstallation, BedrockErrorPayload> {
    let state = get_state().await?;
    state
        .update_installation(input)
        .await
        .map_err(BedrockErrorPayload::from)
}

#[tauri::command]
pub async fn bedrock_delete_installation(
    id: String,
    delete_data: bool,
) -> std::result::Result<(), BedrockErrorPayload> {
    let state = get_state().await?;
    state
        .delete_installation(id, delete_data)
        .await
        .map_err(BedrockErrorPayload::from)
}

#[tauri::command]
pub async fn bedrock_refresh_version_catalog()
-> std::result::Result<Vec<BedrockVersion>, BedrockErrorPayload> {
    let state = get_state().await?;
    state
        .refresh_version_catalog()
        .await
        .map_err(BedrockErrorPayload::from)
}

#[tauri::command]
pub async fn bedrock_list_versions(
    query: Option<String>,
    installed_only: Option<bool>,
) -> std::result::Result<Vec<BedrockVersion>, BedrockErrorPayload> {
    let state = get_state().await?;
    state
        .list_versions(query, installed_only)
        .await
        .map_err(BedrockErrorPayload::from)
}

#[tauri::command]
pub async fn bedrock_download_and_extract_version(
    app: tauri::AppHandle,
    uuid: String,
) -> std::result::Result<BedrockTaskHandle, BedrockErrorPayload> {
    let state = get_state().await?;
    let sink: Arc<dyn BedrockProgressSink> = Arc::new(TauriProgressSink(app));
    state
        .download_and_extract_version(uuid, sink)
        .await
        .map_err(BedrockErrorPayload::from)
}

#[tauri::command]
pub async fn bedrock_cancel_task(
    task_id: String,
) -> std::result::Result<(), BedrockErrorPayload> {
    let state = get_state().await?;
    state
        .cancel_task(&task_id)
        .map_err(BedrockErrorPayload::from)
}

#[tauri::command]
pub async fn bedrock_remove_version_files(
    uuid: String,
) -> std::result::Result<(), BedrockErrorPayload> {
    let state = get_state().await?;
    state
        .remove_version_files(&uuid)
        .await
        .map_err(BedrockErrorPayload::from)
}

#[tauri::command]
pub async fn bedrock_get_package_cache_stats()
-> std::result::Result<BedrockPackageCacheStats, BedrockErrorPayload> {
    let state = get_state().await?;
    state
        .get_package_cache_stats()
        .await
        .map_err(BedrockErrorPayload::from)
}

#[tauri::command]
pub async fn bedrock_clear_package_cache()
-> std::result::Result<BedrockClearCacheResult, BedrockErrorPayload> {
    let state = get_state().await?;
    state
        .clear_package_cache()
        .await
        .map_err(BedrockErrorPayload::from)
}

#[tauri::command]
pub async fn bedrock_launch_installation(
    app: tauri::AppHandle,
    installation_id: String,
) -> std::result::Result<BedrockLaunchResult, BedrockErrorPayload> {
    let state = get_state().await?;
    let sink: Arc<dyn BedrockProgressSink> = Arc::new(TauriProgressSink(app.clone()));
    let result = state
        .launch_installation(installation_id, sink)
        .await
        .map_err(BedrockErrorPayload::from)?;
    let should_hide = state
        .get_settings()
        .await
        .map(|settings| settings.hide_on_launch)
        .unwrap_or(true);
    if should_hide {
        crate::performance::hide_window_to_tray(&app);
        spawn_bedrock_exit_watcher(app);
    }
    Ok(result)
}

#[tauri::command]
pub async fn bedrock_list_backups(
    installation_id: Option<String>,
) -> std::result::Result<Vec<BedrockBackup>, BedrockErrorPayload> {
    let state = get_state().await?;
    state
        .list_backups(installation_id)
        .await
        .map_err(BedrockErrorPayload::from)
}

#[tauri::command]
pub async fn bedrock_create_com_mojang_backup(
    installation_id: Option<String>,
    label: String,
) -> std::result::Result<BedrockBackup, BedrockErrorPayload> {
    let state = get_state().await?;
    state
        .create_com_mojang_backup(installation_id, label)
        .await
        .map_err(BedrockErrorPayload::from)
}

#[tauri::command]
pub async fn bedrock_restore_com_mojang_backup(
    backup_id: String,
) -> std::result::Result<(), BedrockErrorPayload> {
    let state = get_state().await?;
    state
        .restore_com_mojang_backup(backup_id)
        .await
        .map_err(BedrockErrorPayload::from)
}

#[tauri::command]
pub async fn bedrock_open_data_folder(
    target: String,
) -> std::result::Result<(), BedrockErrorPayload> {
    let state = get_state().await?;
    state
        .open_data_folder(target)
        .await
        .map_err(BedrockErrorPayload::from)
}

#[tauri::command]
pub async fn bedrock_preview_directory_migration(
    kind: BedrockDirectoryKind,
    destination_dir: Option<String>,
) -> std::result::Result<BedrockDirectoryMigrationPlan, BedrockErrorPayload> {
    let state = get_state().await?;
    state
        .preview_directory_migration(kind, destination_dir)
        .await
        .map_err(BedrockErrorPayload::from)
}

#[tauri::command]
pub async fn bedrock_migrate_directory(
    app: tauri::AppHandle,
    kind: BedrockDirectoryKind,
    destination_dir: Option<String>,
) -> std::result::Result<BedrockDirectoryMigrationResult, BedrockErrorPayload> {
    let state = get_state().await?;
    let sink: Arc<dyn BedrockProgressSink> = Arc::new(TauriProgressSink(app));
    state
        .migrate_directory(kind, destination_dir, sink)
        .await
        .map_err(BedrockErrorPayload::from)
}

#[tauri::command]
pub async fn bedrock_import_content(
    installation_id: String,
    file_path: String,
) -> std::result::Result<BedrockImportResult, BedrockErrorPayload> {
    let state = get_state().await?;
    state
        .import_content(installation_id, file_path)
        .await
        .map_err(BedrockErrorPayload::from)
}
