pub mod backend;
pub mod content_import;
pub mod db;
pub mod dir_migration;
pub mod downloader;
pub mod error;
pub mod gdk_backend;
pub mod installations;
pub mod launch;
pub mod models;
pub mod mojang_data;
pub mod paths;
pub mod settings;
pub mod system;
pub mod uwp_backend;
pub mod versions;
pub mod wu_soap;

pub use backend::{BedrockPackageBackend, InstalledPackageInfo};
pub use db::{
    BedrockDb, LATEST_BETA_UUID, LATEST_PREVIEW_UUID, LATEST_RELEASE_UUID, SCHEMA_VERSION,
    backup_db_before_migration,
};
pub use downloader::{BedrockProgressSink, BedrockTaskManager, build_http_client};
pub use error::{BedrockError, BedrockErrorPayload, Result};
pub use gdk_backend::{
    GAMING_SERVICES_PFN, GDK_CDN_HOSTS, GDK_LINKS_URLS, GDK_TRANSITION_VERSION, GdkCatalogEntry,
    GdkMsixvcBackend, GdkPackageIdentity, activate_package_com, backend_for_format,
    channel_matches_identity, classify_package_format, decode_gdk_package_version,
    default_gdk_data_dir, detect_package_format_on_disk, encode_gdk_package_version,
    install_msixvc_package, is_allowed_gdk_cdn_url, is_gaming_services_installed,
    is_gdk_installed_package, parse_gdk_links_json, parse_gdk_package_identity_from_full_name,
    parse_gdk_package_identity_from_url, read_application_id, stable_gdk_uuid,
    stable_gdk_uuid_for_channel,
};
pub use mojang_data::{
    default_gdk_com_mojang_dir, default_gdk_com_mojang_dir_for_channel,
    default_gdk_users_dir_for_channel, default_uwp_com_mojang_dir_for_channel,
    resolve_active_com_mojang_dir, resolve_active_com_mojang_dir_for_channel,
};
pub use models::{
    BedrockBackup, BedrockChannel, BedrockClearCacheResult, BedrockContentKind,
    BedrockDirectoryKind, BedrockDirectoryMigrationPlan, BedrockDirectoryMigrationProgressEvent,
    BedrockDirectoryMigrationResult, BedrockDownloadPhase, BedrockDownloadProgressEvent,
    BedrockExtractProgressEvent, BedrockImportResult, BedrockImportedItem, BedrockInstallation,
    BedrockLaunchResult, BedrockMigrationStage, BedrockPackageCacheStats, BedrockPackageFormat,
    BedrockPackageProgressEvent, BedrockPackageStage, BedrockSettings, BedrockSettingsPatch,
    BedrockSystemStatus, BedrockTaskFinishedEvent, BedrockTaskHandle, BedrockTaskStatus,
    BedrockVersion, BedrockVersionStatus, CreateInstallationInput, UpdateInstallationInput,
};
pub use paths::{BedrockPaths, slugify_directory_name, validate_directory_name};
pub use system::{MINECRAFT_PREVIEW_PFN, MINECRAFT_RELEASE_PFN, is_bedrock_running_async};
pub use uwp_backend::{MINECRAFT_PREVIEW_AUMID, MINECRAFT_RELEASE_AUMID, UwpAppxBackend};

use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::OnceCell;

#[derive(Debug, Clone)]
pub(crate) struct BedrockStorage {
    pub(crate) paths: BedrockPaths,
    pub(crate) db: BedrockDb,
}

#[derive(Debug, Clone)]
pub struct BedrockState {
    pub(crate) default_root: PathBuf,
    pub(crate) root_config_path: Option<PathBuf>,
    pub(crate) storage: Arc<tokio::sync::RwLock<Option<BedrockStorage>>>,
    pub task_manager: Arc<BedrockTaskManager>,
    pub launch_lock: Arc<tokio::sync::Mutex<()>>,
    http_client: Arc<OnceCell<reqwest::Client>>,
}

impl BedrockState {
    pub async fn init_default() -> Result<Self> {
        let default_root = BedrockPaths::default_paths()?.root().to_path_buf();
        let config_path = BedrockPaths::default_root_config_path()?;
        Self::init_with_root_and_config(default_root, config_path).await
    }

    pub async fn init_with_root(root: PathBuf) -> Result<Self> {
        let paths = BedrockPaths::from_root(root.clone());
        Self::init_inner(root, None, paths).await
    }

    pub async fn init_with_root_and_config(
        default_root: PathBuf,
        config_path: PathBuf,
    ) -> Result<Self> {
        let (paths, _is_custom) =
            paths::resolve_effective_paths(default_root.clone(), Some(&config_path))?;
        Self::init_inner(default_root, Some(config_path), paths).await
    }

    async fn init_inner(
        default_root: PathBuf,
        root_config_path: Option<PathBuf>,
        paths: BedrockPaths,
    ) -> Result<Self> {
        let db = BedrockDb::open(&paths).await?;
        Ok(Self {
            default_root,
            root_config_path,
            storage: Arc::new(tokio::sync::RwLock::new(Some(BedrockStorage { paths, db }))),
            task_manager: Arc::new(BedrockTaskManager::new()),
            launch_lock: Arc::new(tokio::sync::Mutex::new(())),
            http_client: Arc::new(OnceCell::new()),
        })
    }

    pub(crate) async fn storage_read(
        &self,
    ) -> Result<tokio::sync::RwLockReadGuard<'_, BedrockStorage>> {
        let guard = self.storage.read().await;
        tokio::sync::RwLockReadGuard::try_map(guard, |opt| opt.as_ref())
            .map_err(|_| BedrockError::DbError("Bedrock storage is closed".to_string()))
    }

    pub async fn current_paths(&self) -> Result<BedrockPaths> {
        Ok(self.storage_read().await?.paths.clone())
    }

    pub async fn current_db(&self) -> Result<BedrockDb> {
        Ok(self.storage_read().await?.db.clone())
    }

    pub async fn http_client(&self) -> Result<reqwest::Client> {
        self.http_client
            .get_or_try_init(|| async { downloader::build_http_client() })
            .await
            .cloned()
    }

    pub async fn get_system_status(&self) -> Result<BedrockSystemStatus> {
        let storage = self.storage_read().await?;
        let mut status = system::get_system_status(&storage.paths, &self.default_root).await?;
        if let Ok(settings) = settings::get_settings(storage.db.pool()).await {
            if let Ok(versions_dir) =
                downloader::resolve_versions_root(&storage.paths, &settings)
            {
                status.versions_dir_path = versions_dir.to_string_lossy().into_owned();
            }
            if let Ok(backups_dir) = mojang_data::resolve_backups_root(&storage.paths, &settings) {
                status.backups_dir_path = backups_dir.to_string_lossy().into_owned();
            }
        }
        Ok(status)
    }

    pub fn open_developer_settings(&self) -> Result<()> {
        system::open_developer_settings()
    }

    pub async fn get_settings(&self) -> Result<BedrockSettings> {
        let storage = self.storage_read().await?;
        settings::get_settings(storage.db.pool()).await
    }

    pub async fn update_settings(&self, patch: BedrockSettingsPatch) -> Result<BedrockSettings> {
        let _guard = if patch.custom_versions_dir.is_some() || patch.custom_backups_dir.is_some() {
            let guard = self.launch_lock.try_lock().map_err(|_| {
                BedrockError::IoLocked(
                    "Cannot change custom directories while another Bedrock operation is in progress"
                        .to_string(),
                )
            })?;
            if self.task_manager.has_active_tasks() {
                return Err(BedrockError::IoLocked(
                    "Cannot change custom directories while Bedrock tasks are active".to_string(),
                ));
            }
            Some(guard)
        } else {
            None
        };
        let storage = self.storage_read().await?;
        settings::update_settings(storage.db.pool(), patch).await
    }

    pub async fn list_installations(&self) -> Result<Vec<BedrockInstallation>> {
        let storage = self.storage_read().await?;
        installations::list_installations(storage.db.pool()).await
    }

    pub async fn create_installation(
        &self,
        input: CreateInstallationInput,
    ) -> Result<BedrockInstallation> {
        let storage = self.storage_read().await?;
        installations::create_installation(storage.db.pool(), &storage.paths, input).await
    }

    pub async fn update_installation(
        &self,
        input: UpdateInstallationInput,
    ) -> Result<BedrockInstallation> {
        let _guard = self.launch_lock.try_lock().map_err(|_| {
            BedrockError::IoLocked(
                "Another Bedrock launch, backup, restore, or update operation is already in progress"
                    .to_string(),
            )
        })?;
        let storage = self.storage_read().await?;
        installations::update_installation(storage.db.pool(), input).await
    }

    pub async fn delete_installation(&self, id: String, delete_data: bool) -> Result<()> {
        let _guard = self.launch_lock.try_lock().map_err(|_| {
            BedrockError::IoLocked(
                "Another Bedrock launch, backup, restore, or deletion operation is already in progress"
                    .to_string(),
            )
        })?;
        let storage = self.storage_read().await?;
        installations::delete_installation(storage.db.pool(), &storage.paths, &id, delete_data)
            .await
    }

    pub async fn refresh_version_catalog(&self) -> Result<Vec<BedrockVersion>> {
        let client = self.http_client().await?;
        let fetched = versions::fetch_catalogs(&client).await?;
        let storage = self.storage_read().await?;
        versions::apply_fetched_catalogs_with_paths(storage.db.pool(), &storage.paths, fetched)
            .await
    }

    pub async fn list_versions(
        &self,
        query: Option<String>,
        installed_only: Option<bool>,
    ) -> Result<Vec<BedrockVersion>> {
        let storage = self.storage_read().await?;
        if let Err(err) =
            versions::sync_installed_store_gdk_into_db(storage.db.pool(), &storage.paths).await
        {
            tracing::warn!("Installed GDK store sync failed: {err}");
        }
        versions::list_versions(storage.db.pool(), query, installed_only).await
    }

    pub async fn download_and_extract_version(
        &self,
        uuid: String,
        sink: Arc<dyn BedrockProgressSink>,
    ) -> Result<BedrockTaskHandle> {
        downloader::start_download_and_extract(self, &uuid, sink).await
    }

    pub fn cancel_task(&self, task_id: &str) -> Result<()> {
        self.task_manager.cancel_task(task_id)
    }

    pub async fn shutdown(&self) {
        self.task_manager.cancel_all();
        let mut guard = self.storage.write().await;
        if let Some(storage) = guard.take() {
            storage.db.close().await;
        }
    }

    pub async fn remove_version_files(&self, uuid: &str) -> Result<()> {
        let _guard = self.launch_lock.try_lock().map_err(|_| {
            BedrockError::IoLocked(
                "Another Bedrock launch, backup, restore, or removal operation is already in progress"
                    .to_string(),
            )
        })?;
        let storage = self.storage_read().await?;
        let settings = settings::get_settings(storage.db.pool()).await?;
        versions::remove_version_files(
            storage.db.pool(),
            &storage.paths,
            &settings,
            &self.task_manager,
            uuid,
        )
        .await
    }

    pub async fn get_package_cache_stats(&self) -> Result<BedrockPackageCacheStats> {
        let storage = self.storage_read().await?;
        let settings = settings::get_settings(storage.db.pool()).await?;
        versions::get_package_cache_stats(&storage.paths, &settings).await
    }

    pub async fn clear_package_cache(&self) -> Result<BedrockClearCacheResult> {
        let _guard = self.launch_lock.try_lock().map_err(|_| {
            BedrockError::IoLocked(
                "Another Bedrock launch, backup, restore, or file operation is already in progress"
                    .to_string(),
            )
        })?;
        if self.task_manager.has_active_tasks() {
            return Err(BedrockError::IoLocked(
                "Wait for active Bedrock download or file operations to finish before clearing the package cache"
                    .to_string(),
            ));
        }
        if system::is_bedrock_running_async().await {
            return Err(BedrockError::GameAlreadyRunning(
                "Close Minecraft Bedrock Edition before clearing the package cache".to_string(),
            ));
        }
        let storage = self.storage_read().await?;
        let settings = settings::get_settings(storage.db.pool()).await?;
        versions::clear_package_cache(&storage.paths, &settings).await
    }

    pub async fn launch_installation(
        &self,
        installation_id: String,
        sink: Arc<dyn BedrockProgressSink>,
    ) -> Result<BedrockLaunchResult> {
        launch::launch_installation(self, &installation_id, sink).await
    }

    pub async fn list_backups(
        &self,
        installation_id: Option<String>,
    ) -> Result<Vec<BedrockBackup>> {
        let storage = self.storage_read().await?;
        mojang_data::list_backups(storage.db.pool(), installation_id).await
    }

    pub async fn create_com_mojang_backup(
        &self,
        installation_id: Option<String>,
        label: String,
    ) -> Result<BedrockBackup> {
        mojang_data::create_com_mojang_backup(self, installation_id, label).await
    }

    pub async fn restore_com_mojang_backup(&self, backup_id: String) -> Result<()> {
        mojang_data::restore_com_mojang_backup(self, &backup_id).await
    }

    pub async fn open_data_folder(&self, target: String) -> Result<()> {
        let storage = self.storage_read().await?;
        mojang_data::open_data_folder(storage.db.pool(), &storage.paths, &target).await
    }

    pub async fn preview_directory_migration(
        &self,
        kind: BedrockDirectoryKind,
        destination_dir: Option<String>,
    ) -> Result<BedrockDirectoryMigrationPlan> {
        dir_migration::preview_directory_migration(self, kind, destination_dir).await
    }

    pub async fn migrate_directory(
        &self,
        kind: BedrockDirectoryKind,
        destination_dir: Option<String>,
        sink: Arc<dyn BedrockProgressSink>,
    ) -> Result<BedrockDirectoryMigrationResult> {
        dir_migration::migrate_directory(self, kind, destination_dir, sink).await
    }

    pub async fn import_content(
        &self,
        installation_id: String,
        file_path: String,
    ) -> Result<BedrockImportResult> {
        content_import::import_content(self, &installation_id, &file_path).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::Row;
    use tempfile::TempDir;

    type TestResult = std::result::Result<(), Box<dyn std::error::Error>>;

    #[tokio::test]
    async fn db_init_sets_wal_seeds_defaults_and_reopens_idempotently() -> TestResult {
        let tmp = TempDir::new()?;
        let root = tmp.path().join("bedrock");

        let state = BedrockState::init_with_root(root.clone()).await?;

        let journal_mode: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(state.current_db().await?.pool())
            .await?;
        assert_eq!(journal_mode.to_ascii_lowercase(), "wal");

        let foreign_keys: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(state.current_db().await?.pool())
            .await?;
        assert_eq!(foreign_keys, 1);

        let version_row = sqlx::query(
            "SELECT uuid, version_name, update_id, channel, package_format, status
             FROM bedrock_versions
             WHERE uuid = ?",
        )
        .bind(LATEST_RELEASE_UUID)
        .fetch_one(state.current_db().await?.pool())
        .await?;
        assert_eq!(version_row.try_get::<String, _>("uuid")?, "latest-release");
        assert_eq!(
            version_row.try_get::<String, _>("version_name")?,
            "Latest Release"
        );
        assert_eq!(version_row.try_get::<String, _>("channel")?, "release");
        assert_eq!(
            version_row.try_get::<String, _>("package_format")?,
            "uwp_appx"
        );
        assert_eq!(version_row.try_get::<String, _>("status")?, "remote");

        let installations = state.list_installations().await?;
        assert_eq!(installations.len(), 1);
        assert_eq!(installations[0].name, "Latest Release");
        assert_eq!(installations[0].directory_name, "latest-release");
        assert_eq!(installations[0].version_uuid, "latest-release");
        assert!(state.current_paths().await?.installations_dir().join("latest-release").is_dir());

        let backups_before = std::fs::read_dir(state.current_paths().await?.db_backups_dir())?.count();
        assert_eq!(backups_before, 0);

        state.shutdown().await;

        let reopened = BedrockState::init_with_root(root).await?;
        let reopened_installations = reopened.list_installations().await?;
        assert_eq!(reopened_installations.len(), 1);
        let backups_after = std::fs::read_dir(reopened.current_paths().await?.db_backups_dir())?.count();
        assert_eq!(backups_after, 0);

        reopened.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn db_backup_helper_and_pre_migration_backup_create_snapshots() -> TestResult {
        let tmp = TempDir::new()?;
        let paths = BedrockPaths::from_root(tmp.path().join("bedrock"));

        assert!(backup_db_before_migration(&paths, 1).await?.is_none());

        paths.ensure_layout().await?;
        std::fs::write(paths.db_path(), b"")?;

        let manual_backup = backup_db_before_migration(&paths, 2).await?;
        let manual_path = manual_backup.ok_or("expected backup file path")?;
        assert!(manual_path.is_file());
        let file_name = manual_path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("missing backup filename")?;
        assert!(file_name.starts_with("bedrock-before-v2-"));
        assert!(file_name.ends_with(".db"));

        let db = BedrockDb::open(&paths).await?;
        let entries: Vec<String> = std::fs::read_dir(paths.db_backups_dir())?
            .filter_map(std::result::Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect();
        assert!(entries.iter().any(|name| name.starts_with("bedrock-before-v3-")));

        db.close().await;
        Ok(())
    }

    #[tokio::test]
    async fn settings_defaults_updates_clamping_and_validation() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;

        let defaults = state.get_settings().await?;
        assert!(defaults.auto_backup_before_switch);
        assert_eq!(defaults.keep_backups_limit, 5);
        assert!(defaults.hide_on_launch);
        assert_eq!(defaults.max_concurrent_downloads, 2);
        assert_eq!(defaults.download_buffer_bytes, 131_072);
        assert!(!defaults.keep_downloaded_packages);
        assert!(defaults.custom_versions_dir.is_none());
        assert!(defaults.custom_backups_dir.is_none());
        assert!(defaults.default_installation_id.is_none());

        let existing_installations = state.list_installations().await?;
        let default_inst_id = existing_installations[0].id.clone();

        let updated = state
            .update_settings(BedrockSettingsPatch {
                auto_backup_before_switch: Some(false),
                hide_on_launch: Some(false),
                keep_backups_limit: Some(999),
                max_concurrent_downloads: Some(10),
                download_buffer_bytes: Some(1024),
                keep_downloaded_packages: Some(true),
                custom_versions_dir: Some(Some("C:\\BedrockVersions".to_string())),
                custom_backups_dir: Some(Some("C:\\BedrockBackups".to_string())),
                default_installation_id: Some(Some(default_inst_id.clone())),
            })
            .await?;

        assert!(!updated.auto_backup_before_switch);
        assert!(!updated.hide_on_launch);
        assert_eq!(updated.keep_backups_limit, 50);
        assert_eq!(updated.max_concurrent_downloads, 2);
        assert_eq!(updated.download_buffer_bytes, 65_536);
        assert!(updated.keep_downloaded_packages);
        assert_eq!(
            updated.custom_versions_dir.as_deref(),
            Some("C:\\BedrockVersions")
        );
        assert_eq!(
            updated.custom_backups_dir.as_deref(),
            Some("C:\\BedrockBackups")
        );
        assert_eq!(
            updated.default_installation_id.as_deref(),
            Some(default_inst_id.as_str())
        );

        let missing_default_err = state
            .update_settings(BedrockSettingsPatch {
                default_installation_id: Some(Some("missing-id".to_string())),
                ..Default::default()
            })
            .await;
        assert!(matches!(missing_default_err, Err(BedrockError::NotFound(_))));

        let relative_dir_err = state
            .update_settings(BedrockSettingsPatch {
                custom_versions_dir: Some(Some("relative\\dir".to_string())),
                ..Default::default()
            })
            .await;
        assert!(matches!(
            relative_dir_err,
            Err(BedrockError::InvalidPathOrTraversal(_))
        ));

        let device_dir_err = state
            .update_settings(BedrockSettingsPatch {
                custom_versions_dir: Some(Some("\\\\.\\pipe\\bedrock".to_string())),
                ..Default::default()
            })
            .await;
        assert!(matches!(
            device_dir_err,
            Err(BedrockError::InvalidPathOrTraversal(_))
        ));

        let clamped_upper = state
            .update_settings(BedrockSettingsPatch {
                keep_backups_limit: Some(0),
                max_concurrent_downloads: Some(0),
                download_buffer_bytes: Some(1_000_000),
                ..Default::default()
            })
            .await?;
        assert_eq!(clamped_upper.keep_backups_limit, 1);
        assert_eq!(clamped_upper.max_concurrent_downloads, 1);
        assert_eq!(clamped_upper.download_buffer_bytes, 262_144);

        let cleared: BedrockSettingsPatch = serde_json::from_str(
            r#"{"custom_versions_dir": null, "custom_backups_dir": null, "default_installation_id": null}"#,
        )?;
        let after_clear = state.update_settings(cleared).await?;
        assert!(after_clear.custom_versions_dir.is_none());
        assert!(after_clear.custom_backups_dir.is_none());
        assert!(after_clear.default_installation_id.is_none());

        let backups_traversal_err = state
            .update_settings(BedrockSettingsPatch {
                custom_backups_dir: Some(Some("..\\outside".to_string())),
                ..Default::default()
            })
            .await;
        assert!(matches!(
            backups_traversal_err,
            Err(BedrockError::InvalidPathOrTraversal(_))
        ));

        let traversal_err = state
            .update_settings(BedrockSettingsPatch {
                custom_versions_dir: Some(Some("..\\outside".to_string())),
                ..Default::default()
            })
            .await;
        assert!(matches!(
            traversal_err,
            Err(BedrockError::InvalidPathOrTraversal(_))
        ));

        let temp_inst = state
            .create_installation(CreateInstallationInput {
                name: "Temp Default".to_string(),
                version_uuid: LATEST_RELEASE_UUID.to_string(),
                icon: None,
                directory_name: Some("temp-default".to_string()),
            })
            .await?;
        state
            .update_settings(BedrockSettingsPatch {
                default_installation_id: Some(Some(temp_inst.id.clone())),
                ..Default::default()
            })
            .await?;
        state.delete_installation(temp_inst.id, true).await?;
        let after_delete_default = state.get_settings().await?;
        assert!(after_delete_default.default_installation_id.is_none());

        state.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn installations_crud_validation_and_deletion() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;

        for invalid in ["../x", "CON", "a/b", "bad.", "a b", "", "com1", "aux", "a\\b", "a:b"] {
            assert!(
                validate_directory_name(invalid).is_err(),
                "expected invalid directory name: {invalid:?}"
            );
            let err = state
                .create_installation(CreateInstallationInput {
                    name: "Bad".to_string(),
                    version_uuid: LATEST_RELEASE_UUID.to_string(),
                    icon: None,
                    directory_name: Some(invalid.to_string()),
                })
                .await;
            assert!(matches!(err, Err(BedrockError::InvalidPathOrTraversal(_))));
        }

        let missing_version = state
            .create_installation(CreateInstallationInput {
                name: "Missing".to_string(),
                version_uuid: "does-not-exist".to_string(),
                icon: None,
                directory_name: Some("missing-version".to_string()),
            })
            .await;
        assert!(matches!(missing_version, Err(BedrockError::NotFound(_))));

        let first = state
            .create_installation(CreateInstallationInput {
                name: "Survival World!".to_string(),
                version_uuid: LATEST_RELEASE_UUID.to_string(),
                icon: Some("grass".to_string()),
                directory_name: None,
            })
            .await?;
        assert_eq!(first.directory_name, "survival-world");
        assert!(state.current_paths().await?.installations_dir().join(&first.directory_name).is_dir());

        let second = state
            .create_installation(CreateInstallationInput {
                name: "Survival World!".to_string(),
                version_uuid: LATEST_RELEASE_UUID.to_string(),
                icon: None,
                directory_name: None,
            })
            .await?;
        assert_eq!(second.directory_name, "survival-world-2");

        let duplicate = state
            .create_installation(CreateInstallationInput {
                name: "Dup".to_string(),
                version_uuid: LATEST_RELEASE_UUID.to_string(),
                icon: None,
                directory_name: Some("survival-world".to_string()),
            })
            .await;
        assert!(matches!(duplicate, Err(BedrockError::AlreadyExists(_))));

        let updated = state
            .update_installation(UpdateInstallationInput {
                id: first.id.clone(),
                name: Some("Renamed Survival".to_string()),
                version_uuid: None,
                icon: Some(None),
            })
            .await?;
        assert_eq!(updated.name, "Renamed Survival");
        assert!(updated.icon.is_none());

        let kept_dir = state.current_paths().await?.installations_dir().join(&first.directory_name);
        state.delete_installation(first.id, false).await?;
        assert!(kept_dir.is_dir());

        let removed_dir = state.current_paths().await?.installations_dir().join(&second.directory_name);
        state.delete_installation(second.id, true).await?;
        assert!(!removed_dir.exists());

        state.shutdown().await;
        Ok(())
    }

    #[test]
    fn error_payload_serialization_matches_contract() -> TestResult {
        let cases = [
            (
                BedrockError::DevModeDisabled("off".to_string()),
                "DEV_MODE_DISABLED",
                true,
            ),
            (
                BedrockError::GameAlreadyRunning("running".to_string()),
                "GAME_ALREADY_RUNNING",
                true,
            ),
            (
                BedrockError::InvalidPathOrTraversal("bad".to_string()),
                "INVALID_PATH_OR_TRAVERSAL",
                false,
            ),
            (
                BedrockError::ZipSlipDetected("escape".to_string()),
                "ZIP_SLIP_DETECTED",
                false,
            ),
            (
                BedrockError::GdkFormatPending("pending".to_string()),
                "GDK_FORMAT_PENDING",
                true,
            ),
        ];

        for (error, expected_code, expected_recoverable) in cases {
            let payload = BedrockErrorPayload::from(&error);
            let value = serde_json::to_value(&payload)?;
            assert_eq!(value["code"], expected_code);
            assert_eq!(value["recoverable"], expected_recoverable);
            assert!(value.get("message").is_some());
            assert!(value.get("action_hint").is_some());
        }

        Ok(())
    }

    #[tokio::test]
    async fn system_status_smoke_test() -> TestResult {
        let tmp = TempDir::new()?;
        let paths = BedrockPaths::from_root(tmp.path().join("bedrock"));
        let status = system::get_system_status(&paths, paths.root()).await?;
        assert!(!status.windows_version.is_empty());
        assert!(status.total_ram_bytes > 0);
        assert!(!status.data_root_path.is_empty());
        assert!(!paths.db_path().exists());
        Ok(())
    }

    struct RecordingSink {
        extract_events: std::sync::Mutex<Vec<BedrockExtractProgressEvent>>,
    }

    impl RecordingSink {
        fn new() -> Self {
            Self {
                extract_events: std::sync::Mutex::new(Vec::new()),
            }
        }
    }

    impl BedrockProgressSink for RecordingSink {
        fn on_download_progress(&self, _event: BedrockDownloadProgressEvent) {}

        fn on_extract_progress(&self, event: BedrockExtractProgressEvent) {
            if let Ok(mut guard) = self.extract_events.lock() {
                guard.push(event);
            }
        }

        fn on_task_finished(&self, _event: BedrockTaskFinishedEvent) {}
    }

    fn write_zip_entries(path: &std::path::Path, entries: &[(&str, &[u8])]) -> TestResult {
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};

        let file = std::fs::File::create(path)?;
        let mut writer = ZipWriter::new(file);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, bytes) in entries {
            writer.start_file(*name, options)?;
            writer.write_all(bytes)?;
        }
        writer.finish()?;
        Ok(())
    }

    #[test]
    fn parse_version_db_filters_release_only_and_drops_malformed() -> TestResult {
        let raw = r#"[
            ["1.21.51.1", "AAAAAAAA-BBBB-CCCC-DDDD-111111111111", 0],
            ["1.21.60.20", "bbbbbbbb-bbbb-cccc-dddd-222222222222", 1],
            ["1.21.70.21", "cccccccc-bbbb-cccc-dddd-333333333333", 2],
            ["1.21.114.1", "dddddddd-bbbb-cccc-dddd-444444444444", 0],
            ["1.21.115.1", "ffffffff-bbbb-cccc-dddd-666666666666", 9],
            ["", "eeeeeeee-bbbb-cccc-dddd-555555555555", 0],
            ["1.21.50.1", "bad<xml>id", 0],
            ["1.21.50.2", "aaaaaaaa-bbbb-cccc-dddd-111111111111", 0],
            ["broken-tuple", 0],
            "not-an-array"
        ]"#;

        let parsed = versions::parse_version_db_json(raw)?;
        assert_eq!(parsed.len(), 4);
        assert_eq!(parsed[0].version_name, "1.21.51.1");
        assert_eq!(parsed[0].uuid, "aaaaaaaa-bbbb-cccc-dddd-111111111111");
        assert_eq!(parsed[0].update_id, "AAAAAAAA-BBBB-CCCC-DDDD-111111111111");
        assert_eq!(parsed[0].channel, BedrockChannel::Release);
        assert_eq!(parsed[0].revision_number, 1);
        assert_eq!(parsed[1].version_name, "1.21.60.20");
        assert_eq!(parsed[1].channel, BedrockChannel::Beta);
        assert_eq!(parsed[2].version_name, "1.21.70.21");
        assert_eq!(parsed[2].channel, BedrockChannel::Preview);
        assert_eq!(parsed[3].version_name, "1.21.114.1");
        assert_eq!(parsed[3].uuid, "dddddddd-bbbb-cccc-dddd-444444444444");
        assert_eq!(parsed[3].channel, BedrockChannel::Release);
        Ok(())
    }

    #[tokio::test]
    async fn version_sort_order_and_upsert_preserves_installed_state() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;

        let initial = vec![
            versions::ParsedVersionEntry {
                uuid: "11111111-1111-1111-1111-111111111111".to_string(),
                version_name: "0.13.0.0".to_string(),
                update_id: "11111111-1111-1111-1111-111111111111".to_string(),
                revision_number: 1,
                channel: BedrockChannel::Release,
                package_format: BedrockPackageFormat::UwpAppx,
            },
            versions::ParsedVersionEntry {
                uuid: "22222222-2222-2222-2222-222222222222".to_string(),
                version_name: "1.9.0.15".to_string(),
                update_id: "22222222-2222-2222-2222-222222222222".to_string(),
                revision_number: 1,
                channel: BedrockChannel::Release,
                package_format: BedrockPackageFormat::UwpAppx,
            },
            versions::ParsedVersionEntry {
                uuid: "33333333-3333-3333-3333-333333333333".to_string(),
                version_name: "1.21.51.1".to_string(),
                update_id: "33333333-3333-3333-3333-333333333333".to_string(),
                revision_number: 1,
                channel: BedrockChannel::Release,
                package_format: BedrockPackageFormat::UwpAppx,
            },
            versions::ParsedVersionEntry {
                uuid: "44444444-4444-4444-4444-444444444444".to_string(),
                version_name: "1.21.114.1".to_string(),
                update_id: "44444444-4444-4444-4444-444444444444".to_string(),
                revision_number: 1,
                channel: BedrockChannel::Release,
                package_format: BedrockPackageFormat::UwpAppx,
            },
        ];

        versions::upsert_version_entries(state.current_db().await?.pool(), &initial).await?;

        let installed_dir = state
            .current_paths()
            .await?
            .versions_dir()
            .join("33333333-3333-3333-3333-333333333333");
        let installed_dir_str = installed_dir.to_string_lossy().into_owned();
        sqlx::query(
            "UPDATE bedrock_versions
             SET status = 'installed', install_dir = ?, package_size_bytes = 4096, installed_at = '2026-12-25T00:00:00Z'
             WHERE uuid = '33333333-3333-3333-3333-333333333333'",
        )
        .bind(&installed_dir_str)
        .execute(state.current_db().await?.pool())
        .await?;

        let refreshed = vec![versions::ParsedVersionEntry {
            uuid: "33333333-3333-3333-3333-333333333333".to_string(),
            version_name: "1.21.51.1".to_string(),
            update_id: "33333333-3333-3333-3333-333333333333".to_string(),
            revision_number: 2,
            channel: BedrockChannel::Release,
            package_format: BedrockPackageFormat::UwpAppx,
        }];
        versions::upsert_version_entries(state.current_db().await?.pool(), &refreshed).await?;

        let list = versions::list_versions(state.current_db().await?.pool(), None, None).await?;
        let names: Vec<&str> = list.iter().map(|v| v.version_name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "Latest Release",
                "Latest Preview",
                "Latest Beta",
                "1.21.114.1",
                "1.21.51.1",
                "1.9.0.15",
                "0.13.0.0"
            ]
        );

        let preserved = versions::fetch_version(
            state.current_db().await?.pool(),
            "33333333-3333-3333-3333-333333333333",
        )
        .await?;
        assert_eq!(preserved.status, BedrockVersionStatus::Installed);
        assert_eq!(preserved.install_dir.as_deref(), Some(installed_dir_str.as_str()));
        assert_eq!(preserved.package_size_bytes, Some(4096));
        assert_eq!(preserved.installed_at.as_deref(), Some("2026-12-25T00:00:00Z"));
        assert_eq!(preserved.revision_number, 2);

        let installed_only = versions::list_versions(state.current_db().await?.pool(), None, Some(true)).await?;
        assert_eq!(installed_only.len(), 1);
        assert_eq!(installed_only[0].uuid, "33333333-3333-3333-3333-333333333333");

        let resolved_latest =
            versions::resolve_concrete_version(state.current_db().await?.pool(), LATEST_RELEASE_UUID).await?;
        assert_eq!(resolved_latest.version_name, "1.21.114.1");

        state.shutdown().await;
        Ok(())
    }

    #[test]
    fn wu_soap_envelope_and_injection_guard() -> TestResult {
        let now = chrono::Utc::now();
        let xml = wu_soap::build_extended_update_info_envelope(
            "11111111-2222-3333-4444-555555555555",
            1,
            now,
        )?;
        assert!(xml.contains("GetExtendedUpdateInfo2"));
        assert!(xml.contains("<UpdateID>11111111-2222-3333-4444-555555555555</UpdateID>"));
        assert!(xml.contains("<RevisionNumber>1</RevisionNumber>"));
        assert!(xml.contains("<XmlUpdateFragmentType>FileUrl</XmlUpdateFragmentType>"));
        assert!(xml.contains(wu_soap::WU_SOAP_ENDPOINT));

        let bad_id = wu_soap::build_extended_update_info_envelope(
            "11111111-2222-3333-4444-555555555555</UpdateID><Evil/>",
            1,
            now,
        );
        assert!(matches!(bad_id, Err(BedrockError::InvalidPathOrTraversal(_))));
        Ok(())
    }

    #[test]
    fn wu_soap_response_parser_prefers_tlu_fallback_and_ssrf_guards() -> TestResult {
        let preferred_xml = r#"<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope">
            <s:Body><GetExtendedUpdateInfo2Response><GetExtendedUpdateInfo2Result><FileLocations>
                <FileLocation><Url>https://dl.delivery.mp.microsoft.com/filestreamingservice/files/a?P1=1&amp;P2=2</Url></FileLocation>
                <FileLocation><Url>https://tlu.dl.delivery.mp.microsoft.com/filestreamingservice/files/b?P1=3&amp;P2=4</Url></FileLocation>
            </FileLocations></GetExtendedUpdateInfo2Result></GetExtendedUpdateInfo2Response></s:Body>
        </s:Envelope>"#;
        let chosen = wu_soap::parse_download_url_from_soap_response(preferred_xml)?;
        assert_eq!(
            chosen,
            "https://tlu.dl.delivery.mp.microsoft.com/filestreamingservice/files/b?P1=3&P2=4"
        );

        let fallback_xml = r#"<FileLocations>
            <FileLocation><Url>https://dl.delivery.mp.microsoft.com/pkg?x=1&amp;y=2</Url></FileLocation>
        </FileLocations>"#;
        let fallback = wu_soap::parse_download_url_from_soap_response(fallback_xml)?;
        assert_eq!(fallback, "https://dl.delivery.mp.microsoft.com/pkg?x=1&y=2");

        let evil_xml = r#"<FileLocations>
            <FileLocation><Url>https://evil.example.com/pkg.appx</Url></FileLocation>
            <FileLocation><Url>file:///C:/Windows/System32/cmd.exe</Url></FileLocation>
        </FileLocations>"#;
        let evil_result = wu_soap::parse_download_url_from_soap_response(evil_xml);
        assert!(matches!(evil_result, Err(BedrockError::NetworkError(_))));

        let empty_xml = r#"<FileLocations></FileLocations>"#;
        let empty_result = wu_soap::parse_download_url_from_soap_response(empty_xml);
        assert!(matches!(
            empty_result,
            Err(BedrockError::StoreLicenseOrDependencyMissing(_))
        ));
        Ok(())
    }

    #[test]
    fn extract_appx_valid_strips_signature_and_emits_progress() -> TestResult {
        let tmp = TempDir::new()?;
        let archive_path = tmp.path().join("pkg.appx");
        let versions_root = tmp.path().join("versions");
        let version_uuid = "aaaaaaaa-1111-2222-3333-444444444444";
        let task_id = "bbbbbbbb-1111-2222-3333-444444444444";

        write_zip_entries(
            &archive_path,
            &[
                ("AppxManifest.xml", b"<Package/>"),
                ("AppxSignature.p7x", b"sig"),
                ("data/resource.txt", b"hello-bedrock"),
            ],
        )?;

        let sink = RecordingSink::new();
        let cancel = tokio_util::sync::CancellationToken::new();
        let extracted = downloader::extract_appx_streaming(
            &archive_path,
            &versions_root,
            version_uuid,
            task_id,
            65_536,
            &cancel,
            &sink,
        )?;

        let target_dir = versions_root.join(version_uuid);
        assert!(target_dir.join("AppxManifest.xml").is_file());
        assert!(!target_dir.join("AppxSignature.p7x").exists());
        assert_eq!(
            std::fs::read_to_string(target_dir.join("data").join("resource.txt"))?,
            "hello-bedrock"
        );
        assert!(!versions_root.join(format!(".extracting-{task_id}")).exists());
        assert_eq!(extracted, b"<Package/>".len() as u64 + b"hello-bedrock".len() as u64);

        let events = sink.extract_events.lock().map_err(|_| "mutex poisoned")?;
        assert!(!events.is_empty());
        assert_eq!(events[events.len() - 1].processed_entries, 3);
        assert_eq!(events[events.len() - 1].total_entries, 3);
        Ok(())
    }

    #[test]
    fn extract_appx_rejects_zip_slip_and_writes_nothing_outside() -> TestResult {
        let tmp = TempDir::new()?;
        let archive_path = tmp.path().join("slip.appx");
        let versions_root = tmp.path().join("versions");
        let version_uuid = "cccccccc-1111-2222-3333-444444444444";
        let task_id = "dddddddd-1111-2222-3333-444444444444";

        write_zip_entries(
            &archive_path,
            &[("AppxManifest.xml", b"<Package/>"), ("../evil.txt", b"boom")],
        )?;

        let sink = RecordingSink::new();
        let cancel = tokio_util::sync::CancellationToken::new();
        let err = downloader::extract_appx_streaming(
            &archive_path,
            &versions_root,
            version_uuid,
            task_id,
            65_536,
            &cancel,
            &sink,
        );
        assert!(matches!(err, Err(BedrockError::ZipSlipDetected(_))));
        assert!(!tmp.path().join("evil.txt").exists());
        assert!(!versions_root.join("evil.txt").exists());
        assert!(!versions_root.join(format!(".extracting-{task_id}")).exists());
        assert!(!versions_root.join(version_uuid).exists());
        Ok(())
    }

    #[test]
    fn extract_appx_cancelled_cleans_up_staging() -> TestResult {
        let tmp = TempDir::new()?;
        let archive_path = tmp.path().join("cancel.appx");
        let versions_root = tmp.path().join("versions");
        let version_uuid = "eeeeeeee-1111-2222-3333-444444444444";
        let task_id = "ffffffff-1111-2222-3333-444444444444";

        write_zip_entries(&archive_path, &[("AppxManifest.xml", b"<Package/>")])?;

        let sink = RecordingSink::new();
        let cancel = tokio_util::sync::CancellationToken::new();
        cancel.cancel();

        let err = downloader::extract_appx_streaming(
            &archive_path,
            &versions_root,
            version_uuid,
            task_id,
            65_536,
            &cancel,
            &sink,
        );
        assert!(matches!(err, Err(BedrockError::DownloadCancelled(_))));
        assert!(!versions_root.join(format!(".extracting-{task_id}")).exists());
        assert!(!versions_root.join(version_uuid).exists());
        Ok(())
    }

    #[tokio::test]
    async fn remove_version_files_guards_and_symlink_protection() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;

        let latest_err = state.remove_version_files(LATEST_RELEASE_UUID).await;
        assert!(matches!(
            latest_err,
            Err(BedrockError::InvalidPathOrTraversal(_))
        ));

        let uuid = "12345678-1234-1234-1234-1234567890ab";
        versions::upsert_version_entries(
            state.current_db().await?.pool(),
            &[versions::ParsedVersionEntry {
                uuid: uuid.to_string(),
                version_name: "1.21.50.7".to_string(),
                update_id: uuid.to_string(),
                revision_number: 1,
                channel: BedrockChannel::Release,
                package_format: BedrockPackageFormat::UwpAppx,
            }],
        )
        .await?;

        let install_dir = state.current_paths().await?.versions_dir().join(uuid);
        std::fs::create_dir_all(&install_dir)?;
        std::fs::write(install_dir.join("AppxManifest.xml"), b"<Package/>")?;
        let cached_appx = state.current_paths().await?.downloads_dir().join(format!("{uuid}.appx"));
        std::fs::write(&cached_appx, b"pkg")?;

        sqlx::query(
            "UPDATE bedrock_versions
             SET status = 'installed', install_dir = ?, package_size_bytes = 10, installed_at = '2026-12-25T00:00:00Z'
             WHERE uuid = ?",
        )
        .bind(install_dir.to_string_lossy().as_ref())
        .bind(uuid)
        .execute(state.current_db().await?.pool())
        .await?;

        {
            let _guard = state.task_manager.reserve_version(uuid, "busy")?;
            let busy_err = state.remove_version_files(uuid).await;
            assert!(matches!(busy_err, Err(BedrockError::IoLocked(_))));
        }

        state.remove_version_files(uuid).await?;
        assert!(!install_dir.exists());
        assert!(!cached_appx.exists());
        let after = versions::fetch_version(state.current_db().await?.pool(), uuid).await?;
        assert_eq!(after.status, BedrockVersionStatus::Remote);
        assert!(after.install_dir.is_none());
        assert!(after.installed_at.is_none());

        let symlink_uuid = "87654321-4321-4321-4321-ba0987654321";
        let external_target = tmp.path().join("outside");
        std::fs::create_dir_all(&external_target)?;
        let symlink_path = state.current_paths().await?.versions_dir().join(symlink_uuid);

        #[cfg(windows)]
        let symlink_created =
            std::os::windows::fs::symlink_dir(&external_target, &symlink_path).is_ok();
        #[cfg(not(windows))]
        let symlink_created =
            std::os::unix::fs::symlink(&external_target, &symlink_path).is_ok();

        if symlink_created {
            versions::upsert_version_entries(
                state.current_db().await?.pool(),
                &[versions::ParsedVersionEntry {
                    uuid: symlink_uuid.to_string(),
                    version_name: "1.21.40.1".to_string(),
                    update_id: symlink_uuid.to_string(),
                    revision_number: 1,
                    channel: BedrockChannel::Release,
                    package_format: BedrockPackageFormat::UwpAppx,
                }],
            )
            .await?;
            sqlx::query(
                "UPDATE bedrock_versions
                 SET status = 'installed', install_dir = ?, package_size_bytes = 10
                 WHERE uuid = ?",
            )
            .bind(symlink_path.to_string_lossy().as_ref())
            .bind(symlink_uuid)
            .execute(state.current_db().await?.pool())
            .await?;

            let sym_err = state.remove_version_files(symlink_uuid).await;
            assert!(matches!(
                sym_err,
                Err(BedrockError::InvalidPathOrTraversal(_))
            ));
            assert!(external_target.exists());
        }

        state.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn reconcile_interrupted_versions_resets_stale_states_on_reopen() -> TestResult {
        let tmp = TempDir::new()?;
        let root = tmp.path().join("bedrock");
        let state = BedrockState::init_with_root(root.clone()).await?;

        let downloading_uuid = "aaaa1111-1111-1111-1111-111111111111";
        let extracting_uuid = "bbbb2222-2222-2222-2222-222222222222";
        versions::upsert_version_entries(
            state.current_db().await?.pool(),
            &[
                versions::ParsedVersionEntry {
                    uuid: downloading_uuid.to_string(),
                    version_name: "1.21.50.1".to_string(),
                    update_id: downloading_uuid.to_string(),
                    revision_number: 1,
                    channel: BedrockChannel::Release,
                    package_format: BedrockPackageFormat::UwpAppx,
                },
                versions::ParsedVersionEntry {
                    uuid: extracting_uuid.to_string(),
                    version_name: "1.21.50.2".to_string(),
                    update_id: extracting_uuid.to_string(),
                    revision_number: 1,
                    channel: BedrockChannel::Release,
                    package_format: BedrockPackageFormat::UwpAppx,
                },
            ],
        )
        .await?;

        sqlx::query("UPDATE bedrock_versions SET status = 'downloading' WHERE uuid = ?")
            .bind(downloading_uuid)
            .execute(state.current_db().await?.pool())
            .await?;
        sqlx::query("UPDATE bedrock_versions SET status = 'extracting' WHERE uuid = ?")
            .bind(extracting_uuid)
            .execute(state.current_db().await?.pool())
            .await?;

        state.shutdown().await;

        let reopened = BedrockState::init_with_root(root).await?;
        let d = versions::fetch_version(reopened.current_db().await?.pool(), downloading_uuid).await?;
        let e = versions::fetch_version(reopened.current_db().await?.pool(), extracting_uuid).await?;
        assert_eq!(d.status, BedrockVersionStatus::Failed);
        assert_eq!(e.status, BedrockVersionStatus::Failed);

        reopened.shutdown().await;
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn path_to_file_uri_handles_spaces_unicode_specials_and_extended_prefixes() -> TestResult {
        let unicode = uwp_backend::path_to_file_uri(std::path::Path::new(
            "C:\\Users\\Chơi game\\pack #1 %20\\AppxManifest.xml",
        ))?;
        assert!(unicode.starts_with("file:///C:/Users/"));
        assert!(unicode.contains("Ch%C6%A1i%20game"));
        assert!(unicode.contains("pack%20%231%20%2520"));
        assert!(unicode.ends_with("/AppxManifest.xml"));

        let extended = uwp_backend::path_to_file_uri(std::path::Path::new(
            "\\\\?\\C:\\Bedrock Versions\\test\\AppxManifest.xml",
        ))?;
        assert_eq!(
            extended,
            "file:///C:/Bedrock%20Versions/test/AppxManifest.xml"
        );

        let unc = uwp_backend::path_to_file_uri(std::path::Path::new(
            "\\\\?\\UNC\\server\\share\\Bedrock\\AppxManifest.xml",
        ))?;
        assert_eq!(unc, "file://server/share/Bedrock/AppxManifest.xml");

        let relative = uwp_backend::path_to_file_uri(std::path::Path::new("relative\\AppxManifest.xml"));
        assert!(matches!(relative, Err(BedrockError::InvalidPathOrTraversal(_))));
        Ok(())
    }

    #[test]
    fn map_winrt_deployment_error_maps_known_and_unknown_hresults() {
        assert!(matches!(
            uwp_backend::map_winrt_deployment_error(0x8007_3CFF_u32 as i32, "dev mode off"),
            BedrockError::DevModeDisabled(msg) if msg.contains("0x80073CFF") && msg.contains("dev mode off")
        ));
        assert!(matches!(
            uwp_backend::map_winrt_deployment_error(0x8007_3CF3_u32 as i32, "vclibs missing"),
            BedrockError::StoreLicenseOrDependencyMissing(msg) if msg.contains("0x80073CF3")
        ));
        assert!(matches!(
            uwp_backend::map_winrt_deployment_error(0x8007_3CF0_u32 as i32, "package missing"),
            BedrockError::WinRtError(msg) if msg.contains("0x80073CF0")
        ));
        assert!(matches!(
            uwp_backend::map_winrt_deployment_error(0x8007_3D02_u32 as i32, "in use"),
            BedrockError::GameAlreadyRunning(msg) if msg.contains("0x80073D02")
        ));
        assert!(matches!(
            uwp_backend::map_winrt_deployment_error(0x8007_3CFD_u32 as i32, "conflict"),
            BedrockError::UwpPackageConflict(msg) if msg.contains("0x80073CFD")
        ));
        assert!(matches!(
            uwp_backend::map_winrt_deployment_error(0x8007_3CFB_u32 as i32, "exists"),
            BedrockError::UwpPackageConflict(msg) if msg.contains("0x80073CFB")
        ));
        assert!(matches!(
            uwp_backend::map_winrt_deployment_error(0x8000_4005_u32 as i32, "generic"),
            BedrockError::WinRtError(msg) if msg.contains("0x80004005") && msg.contains("generic")
        ));
    }

    #[tokio::test]
    async fn com_mojang_backup_and_restore_roundtrip() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;
        let live_dir = tmp.path().join("live").join("com.mojang");
        let world_dir = live_dir.join("minecraftWorlds").join("world-alpha");
        std::fs::create_dir_all(&world_dir)?;
        std::fs::write(world_dir.join("level.dat"), b"alpha-bytes-v1")?;
        std::fs::write(live_dir.join("options.txt"), b"gfx_vsync:1")?;

        let settings = state.get_settings().await?;
        let backup = mojang_data::create_com_mojang_backup_with_live_dir(
            state.current_db().await?.pool(),
            &state.current_paths().await?,
            &settings,
            None,
            "Manual Snapshot".to_string(),
            &live_dir,
        )
        .await?;

        assert_eq!(backup.label, "Manual Snapshot");
        assert!(backup.installation_id.is_none());
        assert!(backup.size_bytes > 0);
        assert!(std::path::Path::new(&backup.archive_path).is_file());

        let listed = state.list_backups(None).await?;
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, backup.id);

        std::fs::write(world_dir.join("level.dat"), b"corrupted")?;
        std::fs::write(live_dir.join("extra.txt"), b"should-disappear")?;

        mojang_data::restore_com_mojang_backup_with_live_dir(
            state.current_db().await?.pool(),
            &state.current_paths().await?,
            &settings,
            &backup.id,
            &live_dir,
        )
        .await?;

        assert_eq!(std::fs::read(world_dir.join("level.dat"))?, b"alpha-bytes-v1");
        assert_eq!(std::fs::read(live_dir.join("options.txt"))?, b"gfx_vsync:1");
        assert!(!live_dir.join("extra.txt").exists());

        state.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn com_mojang_restore_rejects_zip_slip_and_preserves_files() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;
        let live_dir = tmp.path().join("live").join("com.mojang");
        std::fs::create_dir_all(&live_dir)?;
        std::fs::write(live_dir.join("safe.txt"), b"intact")?;

        let evil_zip = state.current_paths().await?.com_mojang_backups_dir().join("evil-backup.zip");
        write_zip_entries(&evil_zip, &[("ok.txt", b"ok"), ("../escape.txt", b"bad")])?;

        sqlx::query(
            "INSERT INTO bedrock_backups (id, installation_id, label, archive_path, size_bytes, created_at)
             VALUES (?, NULL, ?, ?, 100, '2026-12-25T00:00:00Z')",
        )
        .bind("evil-backup-id")
        .bind("Evil")
        .bind(evil_zip.to_string_lossy().as_ref())
        .execute(state.current_db().await?.pool())
        .await?;

        let settings = state.get_settings().await?;
        let err = mojang_data::restore_com_mojang_backup_with_live_dir(
            state.current_db().await?.pool(),
            &state.current_paths().await?,
            &settings,
            "evil-backup-id",
            &live_dir,
        )
        .await;

        assert!(matches!(err, Err(BedrockError::ZipSlipDetected(_))));
        assert_eq!(std::fs::read(live_dir.join("safe.txt"))?, b"intact");
        assert!(!tmp.path().join("live").join("escape.txt").exists());

        state.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn com_mojang_profile_sync_adoption_pruning_and_roundtrip() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;
        let live_dir = tmp.path().join("live").join("com.mojang");
        std::fs::create_dir_all(live_dir.join("minecraftWorlds").join("world-a"))?;
        std::fs::write(
            live_dir.join("minecraftWorlds").join("world-a").join("level.dat"),
            b"world-a-original",
        )?;

        let settings = state
            .update_settings(BedrockSettingsPatch {
                auto_backup_before_switch: Some(true),
                keep_backups_limit: Some(2),
                ..Default::default()
            })
            .await?;

        let inst_a = state.list_installations().await?.remove(0);
        let inst_b = state
            .create_installation(CreateInstallationInput {
                name: "Profile B".to_string(),
                version_uuid: LATEST_RELEASE_UUID.to_string(),
                icon: None,
                directory_name: Some("profile-b".to_string()),
            })
            .await?;

        let adopted_backup = mojang_data::sync_com_mojang_for_installation(
            state.current_db().await?.pool(),
            &state.current_paths().await?,
            &settings,
            &inst_a,
            &live_dir,
            true,
        )
        .await?;
        assert!(adopted_backup.is_some());
        assert_eq!(
            std::fs::read(
                state
                    .current_paths()
                    .await?
                    .installations_dir()
                    .join(&inst_a.directory_name)
                    .join("com.mojang")
                    .join("minecraftWorlds")
                    .join("world-a")
                    .join("level.dat")
            )?,
            b"world-a-original"
        );

        let manual = mojang_data::create_com_mojang_backup_with_live_dir(
            state.current_db().await?.pool(),
            &state.current_paths().await?,
            &settings,
            Some(inst_a.id.clone()),
            "Keep This Manual Backup".to_string(),
            &live_dir,
        )
        .await?;

        std::fs::write(
            live_dir.join("minecraftWorlds").join("world-a").join("level.dat"),
            b"world-a-updated",
        )?;

        let reserved_label_err = mojang_data::create_com_mojang_backup_with_live_dir(
            state.current_db().await?.pool(),
            &state.current_paths().await?,
            &settings,
            Some(inst_a.id.clone()),
            "Auto backup before fake".to_string(),
            &live_dir,
        )
        .await;
        assert!(matches!(
            reserved_label_err,
            Err(BedrockError::InvalidPathOrTraversal(_))
        ));

        let switch_to_b_backup = mojang_data::sync_com_mojang_for_installation(
            state.current_db().await?.pool(),
            &state.current_paths().await?,
            &settings,
            &inst_b,
            &live_dir,
            true,
        )
        .await?;
        assert!(switch_to_b_backup.is_some());
        assert!(!live_dir.join("minecraftWorlds").join("world-a").exists());

        std::fs::create_dir_all(live_dir.join("minecraftWorlds").join("world-b"))?;
        std::fs::write(
            live_dir.join("minecraftWorlds").join("world-b").join("level.dat"),
            b"world-b-data",
        )?;

        let switch_to_a_backup = mojang_data::sync_com_mojang_for_installation(
            state.current_db().await?.pool(),
            &state.current_paths().await?,
            &settings,
            &inst_a,
            &live_dir,
            true,
        )
        .await?;
        assert!(switch_to_a_backup.is_some());
        assert_eq!(
            std::fs::read(live_dir.join("minecraftWorlds").join("world-a").join("level.dat"))?,
            b"world-a-updated"
        );
        assert!(!live_dir.join("minecraftWorlds").join("world-b").exists());

        let all_backups = state.list_backups(None).await?;
        let manual_present = all_backups.iter().any(|b| b.id == manual.id);
        let auto_backup_count = all_backups
            .iter()
            .filter(|b| b.label.starts_with(mojang_data::AUTO_BACKUP_LABEL_PREFIX))
            .count();
        assert!(manual_present);
        assert_eq!(auto_backup_count, 2);

        let same_backup = mojang_data::sync_com_mojang_for_installation(
            state.current_db().await?.pool(),
            &state.current_paths().await?,
            &settings,
            &inst_a,
            &live_dir,
            true,
        )
        .await?;
        assert!(same_backup.is_none());

        state.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn resolve_data_folder_target_enforces_allowlist_and_blocks_traversal() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;
        let inst = state.list_installations().await?.remove(0);

        let (root_path, root_create) =
            mojang_data::resolve_data_folder_target(state.current_db().await?.pool(), &state.current_paths().await?, "root").await?;
        assert_eq!(root_path, state.current_paths().await?.root());
        assert!(root_create);

        let (backups_path, backups_create) =
            mojang_data::resolve_data_folder_target(state.current_db().await?.pool(), &state.current_paths().await?, "backups")
                .await?;
        assert_eq!(backups_path, state.current_paths().await?.com_mojang_backups_dir());
        assert!(backups_create);

        let (versions_path, versions_create) =
            mojang_data::resolve_data_folder_target(state.current_db().await?.pool(), &state.current_paths().await?, "versions")
                .await?;
        assert_eq!(versions_path, state.current_paths().await?.versions_dir());
        assert!(versions_create);

        let (inst_path, inst_create) = mojang_data::resolve_data_folder_target(
            state.current_db().await?.pool(),
            &state.current_paths().await?,
            &format!("installation:{}", inst.id),
        )
        .await?;
        assert_eq!(
            inst_path,
            state
                .current_paths()
                .await?
                .installations_dir()
                .join(&inst.directory_name)
                .join("com.mojang")
        );
        assert!(inst_create);

        #[cfg(windows)]
        {
            let (mojang_path, mojang_create) = mojang_data::resolve_data_folder_target(
                state.current_db().await?.pool(),
                &state.current_paths().await?,
                "com_mojang",
            )
            .await?;
            assert!(mojang_path.ends_with("com.mojang"));
            assert!(!mojang_create);
        }

        for invalid in [
            "",
            "downloads",
            "installation:",
            "installation:../etc",
            "installation:a/b",
            "C:\\Windows\\System32",
        ] {
            let err = mojang_data::resolve_data_folder_target(
                state.current_db().await?.pool(),
                &state.current_paths().await?,
                invalid,
            )
            .await;
            assert!(
                matches!(err, Err(BedrockError::InvalidPathOrTraversal(_))),
                "expected traversal rejection for target {invalid:?}"
            );
        }

        let missing_inst_err = mojang_data::resolve_data_folder_target(
            state.current_db().await?.pool(),
            &state.current_paths().await?,
            "installation:missing-id",
        )
        .await;
        assert!(matches!(missing_inst_err, Err(BedrockError::NotFound(_))));

        state.shutdown().await;
        Ok(())
    }

    #[test]
    fn gdk_classify_package_format_distinguishes_uwp_and_gdk() {
        assert_eq!(GDK_TRANSITION_VERSION, [1, 21, 120]);
        assert_eq!(
            classify_package_format("0.13.0.0", None),
            BedrockPackageFormat::UwpAppx
        );
        assert_eq!(
            classify_package_format("1.21.114.1", None),
            BedrockPackageFormat::UwpAppx
        );
        assert_eq!(
            classify_package_format("1.21.120.0", None),
            BedrockPackageFormat::GdkMsixvc
        );
        assert_eq!(
            classify_package_format("1.21.120.4", None),
            BedrockPackageFormat::GdkMsixvc
        );
        assert_eq!(
            classify_package_format("1.22.0.1", None),
            BedrockPackageFormat::GdkMsixvc
        );
        assert_eq!(
            classify_package_format(
                "1.21.114.1",
                Some("https://tlu.dl.delivery.mp.microsoft.com/file.msixvc?P1=123#frag"),
            ),
            BedrockPackageFormat::GdkMsixvc
        );
        assert_eq!(
            classify_package_format(
                "1.21.114.1",
                Some("https://tlu.dl.delivery.mp.microsoft.com/file.appx?alt=a.msixvc#frag"),
            ),
            BedrockPackageFormat::UwpAppx
        );
    }

    #[test]
    fn gdk_detect_package_format_on_disk_reads_manifests() -> TestResult {
        let tmp = TempDir::new()?;

        let gdk_manifest_dir = tmp.path().join("gdk-manifest");
        std::fs::create_dir_all(&gdk_manifest_dir)?;
        std::fs::write(gdk_manifest_dir.join("MicrosoftGame.config"), b"<Game/>")?;
        assert_eq!(
            detect_package_format_on_disk(&gdk_manifest_dir),
            BedrockPackageFormat::GdkMsixvc
        );

        let uwp_manifest_dir = tmp.path().join("uwp-manifest");
        std::fs::create_dir_all(&uwp_manifest_dir)?;
        std::fs::write(uwp_manifest_dir.join("AppxManifest.xml"), b"<Package/>")?;
        assert_eq!(
            detect_package_format_on_disk(&uwp_manifest_dir),
            BedrockPackageFormat::UwpAppx
        );

        let msixvc_dir = tmp.path().join("msixvc-file");
        std::fs::create_dir_all(&msixvc_dir)?;
        std::fs::write(msixvc_dir.join("game.msixvc"), b"pkg")?;
        assert_eq!(
            detect_package_format_on_disk(&msixvc_dir),
            BedrockPackageFormat::GdkMsixvc
        );

        let empty_dir = tmp.path().join("empty");
        std::fs::create_dir_all(&empty_dir)?;
        assert_eq!(
            detect_package_format_on_disk(&empty_dir),
            BedrockPackageFormat::UwpAppx
        );
        assert_eq!(
            classify_package_format("v1.21.114.1", None),
            BedrockPackageFormat::UwpAppx
        );
        assert_eq!(
            classify_package_format("1.999999999999.114", None),
            BedrockPackageFormat::UwpAppx
        );
        assert!(!gdk_backend::is_msixvc_hint("https://example.com/.msixvc"));

        Ok(())
    }

    #[test]
    fn gdk_backend_factory_and_guard_behavior() -> TestResult {
        let sample_dir = std::path::Path::new("C:\\Bedrock\\sample");

        let uwp = backend_for_format(BedrockPackageFormat::UwpAppx);
        assert_eq!(uwp.format(), BedrockPackageFormat::UwpAppx);
        assert!(uwp.supports_loose_registration());
        assert_eq!(uwp.manifest_path(sample_dir), sample_dir.join("AppxManifest.xml"));

        let gdk = backend_for_format(BedrockPackageFormat::GdkMsixvc);
        assert_eq!(gdk.format(), BedrockPackageFormat::GdkMsixvc);
        assert!(!gdk.supports_loose_registration());
        assert_eq!(
            gdk.manifest_path(sample_dir),
            sample_dir.join("MicrosoftGame.config")
        );
        assert!(matches!(
            gdk.register_loose_package(sample_dir),
            Err(BedrockError::WinRtError(_))
        ));
        #[cfg(not(windows))]
        {
            assert!(matches!(
                gdk.query_installed(),
                Err(BedrockError::UnsupportedPlatform(_))
            ));
            assert!(matches!(
                gdk.unregister_preserving_data("Microsoft.MinecraftUWP_1.21.12004.0_x64__8wekyb3d8bbwe"),
                Err(BedrockError::UnsupportedPlatform(_))
            ));
            assert!(matches!(
                gdk.launch_app(),
                Err(BedrockError::UnsupportedPlatform(_))
            ));
        }

        Ok(())
    }

    #[tokio::test]
    async fn version_db_parser_tags_gdk_releases_and_keeps_release_only() -> TestResult {
        let raw = r#"[
            ["1.21.114.1", "AAAAAAAA-1111-2222-3333-444444444444", 0],
            ["1.21.120.4", "BBBBBBBB-1111-2222-3333-444444444444", 0],
            ["1.21.120.20", "CCCCCCCC-1111-2222-3333-444444444444", 1],
            ["1.21.120.21", "DDDDDDDD-1111-2222-3333-444444444444", 2]
        ]"#;

        let parsed = versions::parse_version_db_json(raw)?;
        assert_eq!(parsed.len(), 4);
        assert_eq!(parsed[0].version_name, "1.21.114.1");
        assert_eq!(parsed[0].channel, BedrockChannel::Release);
        assert_eq!(parsed[0].package_format, BedrockPackageFormat::UwpAppx);
        assert_eq!(parsed[1].version_name, "1.21.120.4");
        assert_eq!(parsed[1].channel, BedrockChannel::Release);
        assert_eq!(parsed[1].package_format, BedrockPackageFormat::GdkMsixvc);
        assert_eq!(parsed[2].version_name, "1.21.120.20");
        assert_eq!(parsed[2].channel, BedrockChannel::Beta);
        assert_eq!(parsed[3].version_name, "1.21.120.21");
        assert_eq!(parsed[3].channel, BedrockChannel::Preview);

        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;
        versions::upsert_version_entries(state.current_db().await?.pool(), &parsed).await?;

        let uwp_row = versions::fetch_version(
            state.current_db().await?.pool(),
            "aaaaaaaa-1111-2222-3333-444444444444",
        )
        .await?;
        let gdk_row = versions::fetch_version(
            state.current_db().await?.pool(),
            "bbbbbbbb-1111-2222-3333-444444444444",
        )
        .await?;
        let beta_row = versions::fetch_version(
            state.current_db().await?.pool(),
            "cccccccc-1111-2222-3333-444444444444",
        )
        .await?;
        let preview_row = versions::fetch_version(
            state.current_db().await?.pool(),
            "dddddddd-1111-2222-3333-444444444444",
        )
        .await?;
        assert_eq!(uwp_row.package_format, BedrockPackageFormat::UwpAppx);
        assert_eq!(gdk_row.package_format, BedrockPackageFormat::GdkMsixvc);
        assert_eq!(beta_row.channel, BedrockChannel::Beta);
        assert_eq!(preview_row.channel, BedrockChannel::Preview);

        let downgrade_attempt = vec![versions::ParsedVersionEntry {
            uuid: "bbbbbbbb-1111-2222-3333-444444444444".to_string(),
            version_name: "1.21.120.4".to_string(),
            update_id: "BBBBBBBB-1111-2222-3333-444444444444".to_string(),
            revision_number: 1,
            channel: BedrockChannel::Preview,
            package_format: BedrockPackageFormat::UwpAppx,
        }];
        versions::upsert_version_entries(state.current_db().await?.pool(), &downgrade_attempt).await?;
        let preserved_gdk = versions::fetch_version(
            state.current_db().await?.pool(),
            "bbbbbbbb-1111-2222-3333-444444444444",
        )
        .await?;
        assert_eq!(preserved_gdk.package_format, BedrockPackageFormat::GdkMsixvc);
        assert_eq!(preserved_gdk.channel, BedrockChannel::Release);

        state.shutdown().await;
        Ok(())
    }

    #[test]
    fn default_gdk_data_dir_resolves_minecraft_bedrock_folder() -> TestResult {
        #[cfg(windows)]
        {
            let dir = default_gdk_data_dir()?;
            assert!(dir.ends_with("Minecraft Bedrock"));
        }
        #[cfg(not(windows))]
        {
            assert!(matches!(
                default_gdk_data_dir(),
                Err(BedrockError::UnsupportedPlatform(_))
            ));
        }
        Ok(())
    }

    #[test]
    fn wu_soap_parses_file_digest_and_skips_blockmap_and_eappx() -> TestResult {
        let xml = r#"<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope">
            <s:Body><GetExtendedUpdateInfo2Response><GetExtendedUpdateInfo2Result><FileLocations>
                <FileLocation>
                    <FileDigest>AAAAAAAAAAAAAAAAAAAAAAAAAAA=</FileDigest>
                    <Url>https://tlu.dl.delivery.mp.microsoft.com/filestreamingservice/files/pkg.blockmap?P1=1</Url>
                </FileLocation>
                <FileLocation>
                    <FileDigest>BBBBBBBBBBBBBBBBBBBBBBBBBBB=</FileDigest>
                    <Url>https://tlu.dl.delivery.mp.microsoft.com/filestreamingservice/files/pkg.eappx?P1=2</Url>
                </FileLocation>
                <FileLocation>
                    <FileDigest>CCCCCCCCCCCCCCCCCCCCCCCCCCC=</FileDigest>
                    <Url>http://tlu.dl.delivery.mp.microsoft.com/filestreamingservice/files/pkg.appx?P1=3</Url>
                </FileLocation>
                <FileLocation>
                    <FileDigest>DDDDDDDDDDDDDDDDDDDDDDDDDDD=</FileDigest>
                    <Url>https://dl.delivery.mp.microsoft.com/filestreamingservice/files/pkg.appx?P1=4</Url>
                </FileLocation>
                <FileLocation>
                    <FileDigest>2jmj7l5rSw0yVb/vlWAYkK/YBwk=</FileDigest>
                    <Url>https://tlu.dl.delivery.mp.microsoft.com/filestreamingservice/files/pkg.appx?P1=5&amp;P2=6</Url>
                </FileLocation>
            </FileLocations></GetExtendedUpdateInfo2Result></GetExtendedUpdateInfo2Response></s:Body>
        </s:Envelope>"#;

        let loc = wu_soap::parse_package_location_from_soap_response(xml)?;
        assert_eq!(
            loc.url,
            "https://tlu.dl.delivery.mp.microsoft.com/filestreamingservice/files/pkg.appx?P1=5&P2=6"
        );
        assert_eq!(
            loc.file_digest_base64.as_deref(),
            Some("2jmj7l5rSw0yVb/vlWAYkK/YBwk=")
        );
        assert_eq!(
            wu_soap::parse_download_url_from_soap_response(xml)?,
            loc.url
        );
        Ok(())
    }

    #[test]
    fn stream_digest_sha1_and_sha256_pass_and_fail() -> TestResult {
        use base64::Engine;
        use base64::engine::general_purpose::STANDARD;
        use sha2::Digest;

        let payload = b"cookie-launcher-bedrock-digest";

        let mut s1 = sha1_smol::Sha1::new();
        s1.update(payload);
        let s1_b64 = STANDARD.encode(s1.digest().bytes());

        let mut d1_ok = downloader::StreamDigest::from_base64(&s1_b64)?;
        d1_ok.update(b"cookie-launcher-");
        d1_ok.update(b"bedrock-digest");
        assert!(d1_ok.verify().is_ok());

        let mut d1_bad = downloader::StreamDigest::from_base64(&s1_b64)?;
        d1_bad.update(b"tampered");
        assert!(matches!(d1_bad.verify(), Err(BedrockError::NetworkError(_))));

        let s2_bytes = sha2::Sha256::digest(payload);
        let s2_b64 = STANDARD.encode(s2_bytes);

        let mut d2_ok = downloader::StreamDigest::from_base64(&s2_b64)?;
        d2_ok.update(payload);
        assert!(d2_ok.verify().is_ok());

        let mut d2_bad = downloader::StreamDigest::from_base64(&s2_b64)?;
        d2_bad.update(b"wrong");
        assert!(matches!(d2_bad.verify(), Err(BedrockError::NetworkError(_))));

        assert!(downloader::StreamDigest::from_base64("!!!invalid!!!").is_err());
        assert!(downloader::StreamDigest::from_base64(&STANDARD.encode([1_u8; 16])).is_err());
        Ok(())
    }

    #[test]
    fn http_range_parser_and_content_type_rejection() {
        assert_eq!(
            downloader::parse_content_range_start("bytes 100-499/500"),
            Some((100, Some(500)))
        );
        assert_eq!(
            downloader::parse_content_range_start("Bytes 0-10/*"),
            Some((0, None))
        );
        assert_eq!(downloader::parse_content_range_start("bytes 10-19/100"), None);
        assert_eq!(downloader::parse_content_range_start("bytes +0-9/10"), None);
        assert_eq!(downloader::parse_content_range_start("bytes 0-+9/10"), None);
        assert_eq!(downloader::parse_content_range_start("bytes 0-9/+10"), None);
        assert_eq!(downloader::parse_content_range_start("bytes */500"), None);
        assert_eq!(downloader::parse_content_range_start("bytes 200-100/500"), None);
        assert_eq!(downloader::parse_content_range_start("bytes 100-500/500"), None);
        assert_eq!(downloader::parse_content_range_start("items 0-10/20"), None);

        assert!(downloader::validate_package_content_type(None).is_ok());
        assert!(downloader::validate_package_content_type(Some("application/octet-stream")).is_ok());
        assert!(downloader::validate_package_content_type(Some("application/zip; charset=binary")).is_ok());
        for bad in [
            "text/html",
            "TEXT/HTML; charset=utf-8",
            "application/json",
            "application/json; charset=utf-8",
            "text/xml",
            "application/xml; charset=utf-8",
        ] {
            assert!(
                matches!(
                    downloader::validate_package_content_type(Some(bad)),
                    Err(BedrockError::NetworkError(_))
                ),
                "expected rejection for content-type {bad:?}"
            );
        }
    }

    #[test]
    fn wu_soap_rejects_blockmap_only_and_encrypted_only() {
        let blockmap_only = r#"<FileLocations>
            <FileLocation>
                <Url>https://tlu.dl.delivery.mp.microsoft.com/files/pkg.blockmap?P1=1</Url>
            </FileLocation>
        </FileLocations>"#;
        assert!(matches!(
            wu_soap::parse_package_location_from_soap_response(blockmap_only),
            Err(BedrockError::NetworkError(_))
        ));

        for ext in [".eappx", ".eappxbundle", ".emsix", ".emsixbundle"] {
            let xml = format!(
                "<FileLocations><FileLocation><Url>https://tlu.dl.delivery.mp.microsoft.com/files/pkg{ext}?P1=1</Url></FileLocation></FileLocations>"
            );
            assert!(
                matches!(
                    wu_soap::parse_package_location_from_soap_response(&xml),
                    Err(BedrockError::StoreLicenseOrDependencyMissing(_))
                ),
                "expected StoreLicenseOrDependencyMissing for {ext}"
            );
        }

        let mixed = r#"<FileLocations>
            <FileLocation><Url>https://tlu.dl.delivery.mp.microsoft.com/files/pkg.blockmap?P1=1</Url></FileLocation>
            <FileLocation><Url>https://tlu.dl.delivery.mp.microsoft.com/files/pkg.eappxbundle?P1=2</Url></FileLocation>
            <FileLocation><Url>https://dl.delivery.mp.microsoft.com/files/pkg.appx?P1=3</Url></FileLocation>
        </FileLocations>"#;
        assert!(matches!(
            wu_soap::parse_package_location_from_soap_response(mixed),
            Ok(loc) if loc.url.contains("pkg.appx")
        ));
    }

    #[test]
    fn sweep_orphaned_temp_entries_with_extras_handles_custom_and_live_parent() -> TestResult {
        let tmp = TempDir::new()?;
        let paths = BedrockPaths::from_root(tmp.path().join("bedrock"));
        std::fs::create_dir_all(paths.versions_dir())?;

        let custom_dir = tmp.path().join("custom-versions");
        std::fs::create_dir_all(custom_dir.join(".extracting-c1"))?;
        std::fs::create_dir_all(custom_dir.join(".replacing-c2"))?;
        std::fs::create_dir_all(custom_dir.join(".deleting-c3"))?;
        std::fs::create_dir_all(custom_dir.join(".staging-c4"))?;
        std::fs::create_dir_all(custom_dir.join(".restoring-c5"))?;
        std::fs::create_dir_all(custom_dir.join(".rollback-keep-custom"))?;
        std::fs::create_dir_all(custom_dir.join("real-version"))?;

        let live_parent = tmp.path().join("live-games");
        let live_mojang = live_parent.join("com.mojang");
        std::fs::create_dir_all(&live_mojang)?;
        std::fs::write(live_mojang.join("options.txt"), b"live")?;
        std::fs::create_dir_all(live_parent.join(".staging-live"))?;
        std::fs::create_dir_all(live_parent.join(".restoring-live"))?;
        std::fs::create_dir_all(live_parent.join(".extracting-untouched"))?;
        std::fs::create_dir_all(live_parent.join(".rollback-live-keep"))?;
        std::fs::write(live_parent.join(".staging-file-keep"), b"keep")?;

        db::sweep_orphaned_temp_entries_with_extras(&paths, Some(&custom_dir), None, Some(&live_parent));

        for prefix in [".extracting-c1", ".replacing-c2", ".deleting-c3", ".staging-c4", ".restoring-c5"] {
            assert!(!custom_dir.join(prefix).exists());
        }
        assert!(custom_dir.join(".rollback-keep-custom").is_dir());
        assert!(custom_dir.join("real-version").is_dir());

        assert!(!live_parent.join(".staging-live").exists());
        assert!(!live_parent.join(".restoring-live").exists());
        assert!(live_parent.join(".extracting-untouched").is_dir());
        assert!(live_parent.join(".rollback-live-keep").is_dir());
        assert!(live_parent.join(".staging-file-keep").is_file());
        assert_eq!(std::fs::read(live_mojang.join("options.txt"))?, b"live");
        Ok(())
    }

    #[tokio::test]
    async fn cancel_missing_task_and_download_already_installed_use_semantic_errors() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;

        assert!(matches!(
            state.cancel_task("missing-task"),
            Err(BedrockError::NotFound(_))
        ));

        let uuid = "eeee5555-5555-5555-5555-555555555555";
        versions::upsert_version_entries(
            state.current_db().await?.pool(),
            &[versions::ParsedVersionEntry {
                uuid: uuid.to_string(),
                version_name: "1.21.55.1".to_string(),
                update_id: uuid.to_string(),
                revision_number: 1,
                channel: BedrockChannel::Release,
                package_format: BedrockPackageFormat::UwpAppx,
            }],
        )
        .await?;
        sqlx::query("UPDATE bedrock_versions SET status = 'installed' WHERE uuid = ?")
            .bind(uuid)
            .execute(state.current_db().await?.pool())
            .await?;

        let sink = std::sync::Arc::new(RecordingSink::new());
        let err = state.download_and_extract_version(uuid.to_string(), sink).await;
        assert!(matches!(err, Err(BedrockError::AlreadyExists(_))));

        state.shutdown().await;
        Ok(())
    }

    #[test]
    fn parse_version_db_streaming_and_sort_key_edges() -> TestResult {
        let raw = r#"[
            ["v1.21.51.1", "11111111-1111-1111-1111-111111111111", 0],
            ["V1.21.60.2", "22222222-2222-2222-2222-222222222222", 0],
            [{"nested": [1, 2]}, "33333333-3333-3333-3333-333333333333", 0],
            ["1.21.70.3", [4, 5], 0],
            ["1.21.80.4", "44444444-4444-4444-4444-444444444444", "0"],
            ["1.21.90.5", "55555555-5555-5555-5555-555555555555", 0, "extra", {"ignored": true}]
        ]"#;
        let parsed = versions::parse_version_db_json(raw)?;
        let names: Vec<&str> = parsed.iter().map(|entry| entry.version_name.as_str()).collect();
        assert_eq!(names, vec!["v1.21.51.1", "V1.21.60.2", "1.21.80.4", "1.21.90.5"]);

        assert_eq!(versions::parse_version_sort_key("v1.21.51.1"), vec![1, 21, 51, 1]);
        assert_eq!(versions::parse_version_sort_key("V2.0.1"), vec![2, 0, 1]);
        assert_eq!(versions::parse_version_sort_key("vv1.2"), vec![2]);
        assert_eq!(
            versions::parse_version_sort_key("1.99999999999999999999.3"),
            vec![1, u32::MAX, 3]
        );
        Ok(())
    }

    #[test]
    fn sweep_orphaned_temp_entries_cleans_temps_skips_reparse_and_keeps_rollback() -> TestResult {
        let tmp = TempDir::new()?;
        let paths = BedrockPaths::from_root(tmp.path().join("bedrock"));
        std::fs::create_dir_all(paths.versions_dir())?;
        std::fs::create_dir_all(paths.installations_dir().join("inst-a"))?;
        std::fs::create_dir_all(paths.com_mojang_backups_dir())?;
        std::fs::create_dir_all(paths.downloads_dir())?;

        for prefix in [".extracting-1", ".replacing-2", ".deleting-3", ".staging-4", ".restoring-5"] {
            std::fs::create_dir_all(paths.versions_dir().join(prefix))?;
        }
        std::fs::create_dir_all(paths.installations_dir().join(".staging-top"))?;
        std::fs::create_dir_all(paths.installations_dir().join("inst-a").join(".restoring-sub"))?;
        std::fs::write(paths.com_mojang_backups_dir().join("orphan.zip.part"), b"partial")?;
        std::fs::write(paths.com_mojang_backups_dir().join("valid.zip"), b"keep")?;
        std::fs::write(paths.downloads_dir().join("resume.appx.part"), b"resume-me")?;

        let rollback_dir = paths.installations_dir().join("inst-a").join(".rollback-keep");
        std::fs::create_dir_all(&rollback_dir)?;
        std::fs::write(rollback_dir.join("level.dat"), b"precious")?;

        let outside_dir = tmp.path().join("outside-target");
        std::fs::create_dir_all(&outside_dir)?;
        std::fs::write(outside_dir.join("keep.txt"), b"safe")?;
        let reparse_staging = paths.versions_dir().join(".staging-link");
        #[cfg(windows)]
        let symlink_created =
            std::os::windows::fs::symlink_dir(&outside_dir, &reparse_staging).is_ok();
        #[cfg(not(windows))]
        let symlink_created =
            std::os::unix::fs::symlink(&outside_dir, &reparse_staging).is_ok();

        db::sweep_orphaned_temp_entries(&paths);

        for prefix in [".extracting-1", ".replacing-2", ".deleting-3", ".staging-4", ".restoring-5"] {
            assert!(!paths.versions_dir().join(prefix).exists());
        }
        assert!(!paths.installations_dir().join(".staging-top").exists());
        assert!(!paths.installations_dir().join("inst-a").join(".restoring-sub").exists());
        assert!(!paths.com_mojang_backups_dir().join("orphan.zip.part").exists());
        assert!(paths.com_mojang_backups_dir().join("valid.zip").is_file());
        assert!(paths.downloads_dir().join("resume.appx.part").is_file());
        assert!(rollback_dir.join("level.dat").is_file());
        if symlink_created {
            assert!(reparse_staging.exists());
            assert!(outside_dir.join("keep.txt").is_file());
        }
        Ok(())
    }

    #[tokio::test]
    async fn restore_backup_of_deleted_installation_writes_to_live_dir() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;
        let settings = state.get_settings().await?;
        let live_dir = tmp.path().join("live").join("com.mojang");

        let inst = state
            .create_installation(CreateInstallationInput {
                name: "Transient".to_string(),
                version_uuid: LATEST_RELEASE_UUID.to_string(),
                icon: None,
                directory_name: Some("transient".to_string()),
            })
            .await?;
        let profile_dir = state
            .current_paths()
            .await?
            .installations_dir()
            .join(&inst.directory_name)
            .join("com.mojang");
        std::fs::create_dir_all(&profile_dir)?;
        std::fs::write(profile_dir.join("options.txt"), b"saved-from-deleted")?;

        let backup = mojang_data::create_com_mojang_backup_with_live_dir(
            state.current_db().await?.pool(),
            &state.current_paths().await?,
            &settings,
            Some(inst.id.clone()),
            "Before Delete".to_string(),
            &live_dir,
        )
        .await?;

        state.delete_installation(inst.id, true).await?;
        std::fs::create_dir_all(&live_dir)?;
        std::fs::write(live_dir.join("options.txt"), b"stale-live")?;

        mojang_data::restore_com_mojang_backup_with_live_dir(
            state.current_db().await?.pool(),
            &state.current_paths().await?,
            &settings,
            &backup.id,
            &live_dir,
        )
        .await?;
        assert_eq!(
            std::fs::read(live_dir.join("options.txt"))?,
            b"saved-from-deleted"
        );

        state.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn remove_version_files_honors_keep_packages_and_old_custom_dir() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;

        let keep_uuid = "11111111-aaaa-bbbb-cccc-000000000001";
        let old_custom_uuid = "22222222-aaaa-bbbb-cccc-000000000002";
        versions::upsert_version_entries(
            state.current_db().await?.pool(),
            &[
                versions::ParsedVersionEntry {
                    uuid: keep_uuid.to_string(),
                    version_name: "1.21.40.1".to_string(),
                    update_id: keep_uuid.to_string(),
                    revision_number: 1,
                    channel: BedrockChannel::Release,
                    package_format: BedrockPackageFormat::UwpAppx,
                },
                versions::ParsedVersionEntry {
                    uuid: old_custom_uuid.to_string(),
                    version_name: "1.21.41.1".to_string(),
                    update_id: old_custom_uuid.to_string(),
                    revision_number: 1,
                    channel: BedrockChannel::Release,
                    package_format: BedrockPackageFormat::UwpAppx,
                },
            ],
        )
        .await?;

        let keep_dir = state.current_paths().await?.versions_dir().join(keep_uuid);
        std::fs::create_dir_all(&keep_dir)?;
        std::fs::write(keep_dir.join("AppxManifest.xml"), b"<Package/>")?;
        let keep_appx = state.current_paths().await?.downloads_dir().join(format!("{keep_uuid}.appx"));
        std::fs::write(&keep_appx, b"cached-appx")?;
        sqlx::query(
            "UPDATE bedrock_versions SET status = 'installed', install_dir = ? WHERE uuid = ?",
        )
        .bind(keep_dir.to_string_lossy().as_ref())
        .bind(keep_uuid)
        .execute(state.current_db().await?.pool())
        .await?;

        state
            .update_settings(BedrockSettingsPatch {
                keep_downloaded_packages: Some(true),
                ..Default::default()
            })
            .await?;
        state.remove_version_files(keep_uuid).await?;
        assert!(!keep_dir.exists());
        assert!(keep_appx.is_file());

        let old_custom_root = tmp.path().join("old-custom-versions");
        let old_custom_dir = old_custom_root.join(old_custom_uuid);
        std::fs::create_dir_all(&old_custom_dir)?;
        std::fs::write(old_custom_dir.join("AppxManifest.xml"), b"<Package/>")?;
        let old_appx = state
            .current_paths()
            .await?
            .downloads_dir()
            .join(format!("{old_custom_uuid}.appx"));
        std::fs::write(&old_appx, b"old-appx")?;
        sqlx::query(
            "UPDATE bedrock_versions SET status = 'installed', install_dir = ? WHERE uuid = ?",
        )
        .bind(old_custom_dir.to_string_lossy().as_ref())
        .bind(old_custom_uuid)
        .execute(state.current_db().await?.pool())
        .await?;

        let new_custom_root = tmp.path().join("new-custom-versions");
        std::fs::create_dir_all(&new_custom_root)?;
        state
            .update_settings(BedrockSettingsPatch {
                keep_downloaded_packages: Some(false),
                custom_versions_dir: Some(Some(new_custom_root.to_string_lossy().into_owned())),
                ..Default::default()
            })
            .await?;
        state.remove_version_files(old_custom_uuid).await?;
        assert!(!old_custom_dir.exists());
        assert!(!old_appx.exists());

        state.shutdown().await;
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn to_windows_long_path_handles_short_long_unc_and_prefixed() {
        let short = std::path::Path::new("C:\\Bedrock\\short");
        assert_eq!(paths::to_windows_long_path(short), short);

        let relative_long = format!("relative\\{}", "a".repeat(250));
        let rel_path = std::path::Path::new(&relative_long);
        assert_eq!(paths::to_windows_long_path(rel_path), rel_path);

        let drive_long = format!("C:\\Bedrock\\{}", "d".repeat(240));
        let prefixed_drive = paths::to_windows_long_path(std::path::Path::new(&drive_long));
        assert_eq!(
            prefixed_drive.to_string_lossy(),
            format!("\\\\?\\{drive_long}")
        );

        let unc_long = format!("\\\\server\\share\\{}", "u".repeat(240));
        let prefixed_unc = paths::to_windows_long_path(std::path::Path::new(&unc_long));
        assert_eq!(
            prefixed_unc.to_string_lossy(),
            format!("\\\\?\\UNC\\server\\share\\{}", "u".repeat(240))
        );

        let already_prefixed = format!("\\\\?\\C:\\Bedrock\\{}", "p".repeat(240));
        let already_path = std::path::Path::new(&already_prefixed);
        assert_eq!(paths::to_windows_long_path(already_path), already_path);
    }

    #[cfg(windows)]
    #[test]
    fn to_windows_long_path_collapses_cur_dir_and_duplicate_separators() {
        let leaf = "a".repeat(240);
        let messy = format!("C:\\Bedrock\\.\\\\sub\\.\\{leaf}");
        let result = paths::to_windows_long_path(std::path::Path::new(&messy));
        assert_eq!(
            result.to_string_lossy(),
            format!("\\\\?\\C:\\Bedrock\\sub\\{leaf}")
        );

        let messy_short = format!("C:\\Bedrock\\{}\\", ".\\".repeat(130));
        let short_result = paths::to_windows_long_path(std::path::Path::new(&messy_short));
        assert_eq!(short_result.to_string_lossy(), "C:\\Bedrock");

        let messy_unc = format!("\\\\server\\share\\\\.\\\\{leaf}");
        let unc_result = paths::to_windows_long_path(std::path::Path::new(&messy_unc));
        assert_eq!(
            unc_result.to_string_lossy(),
            format!("\\\\?\\UNC\\server\\share\\{leaf}")
        );
    }

    #[test]
    fn task_registration_guard_removes_task_on_drop() {
        let manager = BedrockTaskManager::new();
        assert!(!manager.has_active_tasks());
        let cancel = tokio_util::sync::CancellationToken::new();
        let guard = manager.register_inline_task("task-guard-test".to_string(), cancel);
        assert!(manager.has_active_tasks());
        drop(guard);
        assert!(!manager.has_active_tasks());
    }

    #[test]
    fn new_error_codes_io_locked_and_uwp_query_warning_serde() -> TestResult {
        let cases = [
            (
                BedrockError::VersionNotInstalled("missing".to_string()),
                "VERSION_NOT_INSTALLED",
                true,
            ),
            (
                BedrockError::DataDirMissing("missing".to_string()),
                "DATA_DIR_MISSING",
                true,
            ),
            (
                BedrockError::NotFound("missing".to_string()),
                "NOT_FOUND",
                false,
            ),
            (
                BedrockError::AlreadyExists("dup".to_string()),
                "ALREADY_EXISTS",
                true,
            ),
        ];

        for (error, code, recoverable) in cases {
            let payload = BedrockErrorPayload::from(&error);
            assert_eq!(payload.code, code);
            assert_eq!(payload.recoverable, recoverable);
        }

        assert!(error::is_io_locked_or_access_denied(&std::io::Error::from_raw_os_error(32)));
        assert!(error::is_io_locked_or_access_denied(&std::io::Error::from_raw_os_error(33)));
        assert!(error::is_io_locked_or_access_denied(&std::io::Error::from_raw_os_error(5)));
        assert!(!error::is_io_locked_or_access_denied(&std::io::Error::from_raw_os_error(2)));

        let mut status = BedrockSystemStatus {
            windows_version: "11".to_string(),
            windows_build: 26100,
            developer_mode_enabled: true,
            uwp_package_installed: false,
            installed_package_version: None,
            installed_package_full_name: None,
            bedrock_running: false,
            data_root_path: "C:\\Bedrock".to_string(),
            free_disk_bytes: 1024,
            total_ram_bytes: 8192,
            uwp_query_warning: None,
            gaming_services_installed: false,
            installed_package_format: None,
            installed_display_version: None,
            preview_package_installed: false,
            default_data_root_path: "C:\\Bedrock".to_string(),
            is_custom_data_root: false,
            default_versions_dir: "C:\\Bedrock\\versions".to_string(),
            default_backups_dir: "C:\\Bedrock\\backups\\com-mojang".to_string(),
            versions_dir_path: "C:\\Bedrock\\versions".to_string(),
            backups_dir_path: "C:\\Bedrock\\backups\\com-mojang".to_string(),
        };
        let without_warn = serde_json::to_value(&status)?;
        assert!(without_warn.get("uwp_query_warning").is_none());

        status.uwp_query_warning = Some("WinRT unavailable".to_string());
        let with_warn = serde_json::to_value(&status)?;
        assert_eq!(with_warn["uwp_query_warning"], "WinRT unavailable");
        Ok(())
    }

    #[tokio::test]
    async fn reconcile_interrupted_versions_restores_installed_when_manifest_exists() -> TestResult {
        let tmp = TempDir::new()?;
        let root = tmp.path().join("bedrock");
        let state = BedrockState::init_with_root(root.clone()).await?;

        let valid_uuid = "cccc3333-3333-3333-3333-333333333333";
        let broken_uuid = "dddd4444-4444-4444-4444-444444444444";
        versions::upsert_version_entries(
            state.current_db().await?.pool(),
            &[
                versions::ParsedVersionEntry {
                    uuid: valid_uuid.to_string(),
                    version_name: "1.21.60.1".to_string(),
                    update_id: valid_uuid.to_string(),
                    revision_number: 1,
                    channel: BedrockChannel::Release,
                    package_format: BedrockPackageFormat::UwpAppx,
                },
                versions::ParsedVersionEntry {
                    uuid: broken_uuid.to_string(),
                    version_name: "1.21.60.2".to_string(),
                    update_id: broken_uuid.to_string(),
                    revision_number: 1,
                    channel: BedrockChannel::Release,
                    package_format: BedrockPackageFormat::UwpAppx,
                },
            ],
        )
        .await?;

        let valid_dir = state.current_paths().await?.versions_dir().join(valid_uuid);
        std::fs::create_dir_all(&valid_dir)?;
        std::fs::write(valid_dir.join("AppxManifest.xml"), b"<Package/>")?;
        sqlx::query(
            "UPDATE bedrock_versions SET status = 'extracting', install_dir = ? WHERE uuid = ?",
        )
        .bind(valid_dir.to_string_lossy().as_ref())
        .bind(valid_uuid)
        .execute(state.current_db().await?.pool())
        .await?;
        sqlx::query("UPDATE bedrock_versions SET status = 'downloading' WHERE uuid = ?")
            .bind(broken_uuid)
            .execute(state.current_db().await?.pool())
            .await?;

        state.shutdown().await;

        let reopened = BedrockState::init_with_root(root).await?;
        let restored = versions::fetch_version(reopened.current_db().await?.pool(), valid_uuid).await?;
        let failed = versions::fetch_version(reopened.current_db().await?.pool(), broken_uuid).await?;
        assert_eq!(restored.status, BedrockVersionStatus::Installed);
        assert_eq!(failed.status, BedrockVersionStatus::Failed);

        reopened.shutdown().await;
        Ok(())
    }

    #[test]
    fn gdk_version_encoding_and_decoding_roundtrip() {
        assert_eq!(
            encode_gdk_package_version("1.26.71.1"),
            Some((1, 26, 7101, 0))
        );
        assert_eq!(
            encode_gdk_package_version("1.21.120.4"),
            Some((1, 21, 12004, 0))
        );
        assert_eq!(
            encode_gdk_package_version("1.26.40.5"),
            Some((1, 26, 4005, 0))
        );
        assert_eq!(encode_gdk_package_version("1.26.71.100"), None);
        assert_eq!(encode_gdk_package_version("1.26.71"), None);
        assert_eq!(encode_gdk_package_version("invalid"), None);

        assert_eq!(
            decode_gdk_package_version(1, 26, 7101, 0).as_deref(),
            Some("1.26.71.1")
        );
        assert_eq!(
            decode_gdk_package_version(1, 21, 12004, 0).as_deref(),
            Some("1.21.120.4")
        );
        assert_eq!(decode_gdk_package_version(1, 26, 7101, 1), None);
    }

    #[test]
    fn parse_gdk_links_json_handles_array_arch_map_and_security_guards() -> TestResult {
        let arch = gdk_backend::host_gdk_architecture();
        let other_arch = if arch == "x64" { "arm64" } else { "x64" };
        let raw = format!(
            r#"{{
                "release": {{
                    "1.26.71.1": [
                        "https://assets1.xboxlive.com/1/Microsoft.MinecraftUWP_1.26.7101.0_{arch}__8wekyb3d8bbwe.msixvc",
                        "https://xvcf1.xboxlive.com/2/Microsoft.MinecraftUWP_1.26.7101.0_{arch}__8wekyb3d8bbwe.msixvc"
                    ],
                    "1.26.70.3": {{
                        "{arch}": [
                            "https://d1.xboxlive.com/1/Microsoft.MinecraftUWP_1.26.7003.0_{arch}__8wekyb3d8bbwe.msixvc"
                        ],
                        "{other_arch}": [
                            "https://d1.xboxlive.com/1/Microsoft.MinecraftUWP_1.26.7003.0_{other_arch}__8wekyb3d8bbwe.msixvc"
                        ]
                    }},
                    "1.26.60.2": [
                        "https://assets1.xboxlive.com/1/Microsoft.MinecraftUWP_1.26.6002.0_{arch}__8wekyb3d8bbwe.msixvc",
                        "https://assets2.xboxlive.com/1/Microsoft.MinecraftUWP_1.26.6003.0_{arch}__8wekyb3d8bbwe.msixvc"
                    ],
                    "1.26.50.1": [
                        "https://evil.example.com/1/Microsoft.MinecraftUWP_1.26.5001.0_{arch}__8wekyb3d8bbwe.msixvc"
                    ],
                    "1.26.40.1": [
                        "https://user:pass@assets1.xboxlive.com/1/Microsoft.MinecraftUWP_1.26.4001.0_{arch}__8wekyb3d8bbwe.msixvc"
                    ],
                    "1.26.30.1": [
                        "https://assets1.xboxlive.com/1/Microsoft.MinecraftUWP_1.26.3099.0_{arch}__8wekyb3d8bbwe.msixvc"
                    ]
                }}
            }}"#
        );

        let entries = parse_gdk_links_json(&raw)?;
        assert_eq!(entries.len(), 2);

        let e71 = entries
            .iter()
            .find(|e| e.version_name == "1.26.71.1")
            .ok_or("missing 1.26.71.1")?;
        assert_eq!(
            e71.package_full_name,
            format!("Microsoft.MinecraftUWP_1.26.7101.0_{arch}__8wekyb3d8bbwe")
        );
        assert_eq!(e71.urls.len(), 2);
        assert_eq!(e71.uuid, stable_gdk_uuid("1.26.71.1", arch));
        assert_eq!(e71.uuid, stable_gdk_uuid("1.26.71.1", arch));
        let parsed_uuid = uuid::Uuid::parse_str(&e71.uuid)?;
        assert_eq!(parsed_uuid.get_version_num(), 8);
        assert_eq!(parsed_uuid.get_variant(), uuid::Variant::RFC4122);

        let e70 = entries
            .iter()
            .find(|e| e.version_name == "1.26.70.3")
            .ok_or("missing 1.26.70.3")?;
        assert_eq!(e70.architecture, arch);
        assert_eq!(e70.urls.len(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn db_schema_v1_migrates_to_v2_with_backup() -> TestResult {
        let tmp = TempDir::new()?;
        let root = tmp.path().join("bedrock");
        let paths = BedrockPaths::from_root(root);
        paths.ensure_layout().await?;

        let db_path = paths.db_path();
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&db_path)
            .create_if_missing(true);
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await?;

        sqlx::query(
            "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
        )
        .execute(&pool)
        .await?;
        sqlx::query(
            "CREATE TABLE bedrock_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at TEXT NOT NULL)",
        )
        .execute(&pool)
        .await?;
        sqlx::query(
            "CREATE TABLE bedrock_versions (
                uuid TEXT PRIMARY KEY,
                version_name TEXT NOT NULL,
                update_id TEXT NOT NULL,
                revision_number INTEGER NOT NULL DEFAULT 1,
                channel TEXT NOT NULL CHECK(channel = 'release'),
                package_format TEXT NOT NULL CHECK(package_format IN ('uwp_appx', 'gdk_msixvc')),
                status TEXT NOT NULL CHECK(status IN ('remote', 'downloading', 'extracting', 'installed', 'failed')),
                install_dir TEXT,
                package_size_bytes INTEGER,
                installed_at TEXT,
                updated_at TEXT NOT NULL
            )",
        )
        .execute(&pool)
        .await?;
        sqlx::query(
            "CREATE TABLE bedrock_installations (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                version_uuid TEXT NOT NULL,
                icon TEXT,
                directory_name TEXT NOT NULL UNIQUE,
                last_played_at TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                FOREIGN KEY(version_uuid) REFERENCES bedrock_versions(uuid)
            )",
        )
        .execute(&pool)
        .await?;
        sqlx::query(
            "CREATE TABLE bedrock_backups (
                id TEXT PRIMARY KEY,
                installation_id TEXT,
                label TEXT NOT NULL,
                archive_path TEXT NOT NULL,
                size_bytes INTEGER NOT NULL,
                created_at TEXT NOT NULL
            )",
        )
        .execute(&pool)
        .await?;
        sqlx::query("INSERT INTO schema_migrations (version, applied_at) VALUES (1, '2026-01-01T00:00:00Z')")
            .execute(&pool)
            .await?;
        sqlx::query(
            "INSERT INTO bedrock_versions (uuid, version_name, update_id, revision_number, channel, package_format, status, updated_at)
             VALUES ('11111111-1111-1111-1111-111111111111', '1.21.114.1', '11111111-1111-1111-1111-111111111111', 1, 'release', 'uwp_appx', 'remote', '2026-01-01T00:00:00Z')",
        )
        .execute(&pool)
        .await?;
        pool.close().await;

        let migrated = BedrockDb::open(&paths).await?;
        assert_eq!(SCHEMA_VERSION, 3);

        let schema_ver: i64 = sqlx::query_scalar("SELECT MAX(version) FROM schema_migrations")
            .fetch_one(migrated.pool())
            .await?;
        assert_eq!(schema_ver, 3);

        let backup_files: Vec<String> = std::fs::read_dir(paths.db_backups_dir())?
            .filter_map(std::result::Result::ok)
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        assert!(backup_files.iter().any(|name| name.starts_with("bedrock-before-v3-")));

        let row = versions::fetch_version(
            migrated.pool(),
            "11111111-1111-1111-1111-111111111111",
        )
        .await?;
        assert_eq!(row.architecture, "x64");
        assert!(row.package_full_name.is_none());

        assert_eq!(
            versions::fetch_version(migrated.pool(), LATEST_PREVIEW_UUID)
                .await?
                .channel,
            BedrockChannel::Preview
        );
        assert_eq!(
            versions::fetch_version(migrated.pool(), LATEST_BETA_UUID)
                .await?
                .channel,
            BedrockChannel::Beta
        );

        migrated.close().await;
        Ok(())
    }

    #[tokio::test]
    async fn unified_gdk_and_uwp_sort_and_latest_release_resolution() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;

        versions::upsert_version_entries(
            state.current_db().await?.pool(),
            &[versions::ParsedVersionEntry {
                uuid: "11111111-1111-1111-1111-111111111111".to_string(),
                version_name: "1.21.114.1".to_string(),
                update_id: "11111111-1111-1111-1111-111111111111".to_string(),
                revision_number: 1,
                channel: BedrockChannel::Release,
                package_format: BedrockPackageFormat::UwpAppx,
            }],
        )
        .await?;

        let gdk_entries = vec![
            GdkCatalogEntry {
                uuid: stable_gdk_uuid("1.26.71.1", "x64"),
                version_name: "1.26.71.1".to_string(),
                channel: BedrockChannel::Release,
                package_full_name: "Microsoft.MinecraftUWP_1.26.7101.0_x64__8wekyb3d8bbwe"
                    .to_string(),
                architecture: "x64".to_string(),
                urls: vec![
                    "https://assets1.xboxlive.com/1/Microsoft.MinecraftUWP_1.26.7101.0_x64__8wekyb3d8bbwe.msixvc"
                        .to_string(),
                ],
            },
            GdkCatalogEntry {
                uuid: stable_gdk_uuid("1.26.70.3", "x64"),
                version_name: "1.26.70.3".to_string(),
                channel: BedrockChannel::Release,
                package_full_name: "Microsoft.MinecraftUWP_1.26.7003.0_x64__8wekyb3d8bbwe"
                    .to_string(),
                architecture: "x64".to_string(),
                urls: vec![
                    "https://assets1.xboxlive.com/1/Microsoft.MinecraftUWP_1.26.7003.0_x64__8wekyb3d8bbwe.msixvc"
                        .to_string(),
                ],
            },
        ];
        versions::upsert_gdk_entries(state.current_db().await?.pool(), &gdk_entries).await?;

        let all = versions::list_versions(state.current_db().await?.pool(), None, None).await?;
        let names: Vec<&str> = all.iter().map(|v| v.version_name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "Latest Release",
                "Latest Preview",
                "Latest Beta",
                "1.26.71.1",
                "1.26.70.3",
                "1.21.114.1"
            ]
        );

        let latest = versions::resolve_concrete_version(state.current_db().await?.pool(), LATEST_RELEASE_UUID).await?;
        assert_eq!(latest.version_name, "1.26.71.1");
        assert_eq!(latest.package_format, BedrockPackageFormat::GdkMsixvc);

        state.shutdown().await;
        Ok(())
    }

    #[test]
    fn read_application_id_supports_appx_manifest_game_config_and_default() -> TestResult {
        let tmp = TempDir::new()?;

        let appx_dir = tmp.path().join("appx");
        std::fs::create_dir_all(&appx_dir)?;
        std::fs::write(
            appx_dir.join("AppxManifest.xml"),
            br#"<Package><Applications><Application Id="Game" /></Applications></Package>"#,
        )?;
        assert_eq!(read_application_id(&appx_dir), "Game");

        let config_dir = tmp.path().join("config");
        std::fs::create_dir_all(&config_dir)?;
        std::fs::write(
            config_dir.join("MicrosoftGame.Config"),
            br#"<Game><ExecutableList><Executable Name="Minecraft.Windows.exe" Id="MinecraftPC" TargetDeviceFamily="PC" /></ExecutableList></Game>"#,
        )?;
        assert_eq!(read_application_id(&config_dir), "MinecraftPC");

        let empty_dir = tmp.path().join("empty");
        std::fs::create_dir_all(&empty_dir)?;
        assert_eq!(read_application_id(&empty_dir), "Game");
        Ok(())
    }

    #[test]
    fn default_gdk_com_mojang_and_resolve_active_paths() -> TestResult {
        #[cfg(windows)]
        {
            let gdk_dir = default_gdk_com_mojang_dir()?;
            assert!(gdk_dir.ends_with(
                std::path::Path::new("Minecraft Bedrock")
                    .join("Users")
                    .join("Shared")
                    .join("games")
                    .join("com.mojang")
            ));
            assert_eq!(
                resolve_active_com_mojang_dir(BedrockPackageFormat::GdkMsixvc)?,
                gdk_dir
            );
            assert_eq!(
                resolve_active_com_mojang_dir(BedrockPackageFormat::UwpAppx)?,
                mojang_data::default_uwp_com_mojang_dir()?
            );
        }
        #[cfg(not(windows))]
        {
            assert!(matches!(
                default_gdk_com_mojang_dir(),
                Err(BedrockError::UnsupportedPlatform(_))
            ));
        }
        Ok(())
    }

    #[test]
    fn parse_version_db_json_accepts_raythnetwork_string_type_zero() -> TestResult {
        let raw = r#"[
            ["1.21.114.1", "AAAAAAAA-1111-2222-3333-444444444444", "0"],
            ["1.21.120.20", "BBBBBBBB-1111-2222-3333-444444444444", "1"],
            ["1.21.120.21", "CCCCCCCC-1111-2222-3333-444444444444", "2"],
            ["1.21.113.1", "DDDDDDDD-1111-2222-3333-444444444444", 0],
            ["1.21.112.1", "EEEEEEEE-1111-2222-3333-444444444444", "zero"]
        ]"#;
        let parsed = versions::parse_version_db_json(raw)?;
        let names: Vec<&str> = parsed.iter().map(|entry| entry.version_name.as_str()).collect();
        assert_eq!(
            names,
            vec!["1.21.114.1", "1.21.120.20", "1.21.120.21", "1.21.113.1"]
        );
        assert_eq!(parsed[0].channel, BedrockChannel::Release);
        assert_eq!(parsed[1].channel, BedrockChannel::Beta);
        assert_eq!(parsed[2].channel, BedrockChannel::Preview);
        assert_eq!(parsed[3].channel, BedrockChannel::Release);
        Ok(())
    }

    #[tokio::test]
    async fn per_format_active_synced_keys_isolate_uwp_and_gdk_and_clear_on_delete() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;
        let settings = state.get_settings().await?;

        let uwp_uuid = "11111111-1111-1111-1111-111111111111";
        let gdk_uuid = stable_gdk_uuid("1.26.71.1", "x64");
        versions::upsert_version_entries(
            state.current_db().await?.pool(),
            &[versions::ParsedVersionEntry {
                uuid: uwp_uuid.to_string(),
                version_name: "1.21.114.1".to_string(),
                update_id: uwp_uuid.to_string(),
                revision_number: 1,
                channel: BedrockChannel::Release,
                package_format: BedrockPackageFormat::UwpAppx,
            }],
        )
        .await?;
        versions::upsert_gdk_entries(
            state.current_db().await?.pool(),
            &[GdkCatalogEntry {
                uuid: gdk_uuid.clone(),
                version_name: "1.26.71.1".to_string(),
                channel: BedrockChannel::Release,
                package_full_name: "Microsoft.MinecraftUWP_1.26.7101.0_x64__8wekyb3d8bbwe"
                    .to_string(),
                architecture: "x64".to_string(),
                urls: vec![
                    "http://assets1.xboxlive.com/1/Microsoft.MinecraftUWP_1.26.7101.0_x64__8wekyb3d8bbwe.msixvc"
                        .to_string(),
                ],
            }],
        )
        .await?;

        let uwp_a = state
            .create_installation(CreateInstallationInput {
                name: "UWP A".to_string(),
                version_uuid: uwp_uuid.to_string(),
                icon: None,
                directory_name: Some("uwp-a".to_string()),
            })
            .await?;
        let uwp_b = state
            .create_installation(CreateInstallationInput {
                name: "UWP B".to_string(),
                version_uuid: uwp_uuid.to_string(),
                icon: None,
                directory_name: Some("uwp-b".to_string()),
            })
            .await?;
        let gdk_a = state
            .create_installation(CreateInstallationInput {
                name: "GDK A".to_string(),
                version_uuid: gdk_uuid.clone(),
                icon: None,
                directory_name: Some("gdk-a".to_string()),
            })
            .await?;

        let live_uwp = tmp.path().join("live-uwp").join("com.mojang");
        let live_gdk = tmp.path().join("live-gdk").join("com.mojang");
        std::fs::create_dir_all(&live_uwp)?;
        std::fs::create_dir_all(&live_gdk)?;
        std::fs::write(live_uwp.join("uwp.txt"), b"uwp-a")?;
        std::fs::write(live_gdk.join("gdk.txt"), b"gdk-a")?;

        mojang_data::sync_com_mojang_for_installation(
            state.current_db().await?.pool(),
            &state.current_paths().await?,
            &settings,
            &gdk_a,
            &live_gdk,
            false,
        )
        .await?;
        mojang_data::sync_com_mojang_for_installation(
            state.current_db().await?.pool(),
            &state.current_paths().await?,
            &settings,
            &uwp_a,
            &live_uwp,
            false,
        )
        .await?;
        mojang_data::sync_com_mojang_for_installation(
            state.current_db().await?.pool(),
            &state.current_paths().await?,
            &settings,
            &uwp_b,
            &live_uwp,
            false,
        )
        .await?;

        assert_eq!(
            mojang_data::get_active_synced_installation_id_for_format(
                state.current_db().await?.pool(),
                BedrockPackageFormat::GdkMsixvc,
            )
            .await?,
            Some(gdk_a.id.clone())
        );
        assert_eq!(
            mojang_data::get_active_synced_installation_id_for_format(
                state.current_db().await?.pool(),
                BedrockPackageFormat::UwpAppx,
            )
            .await?,
            Some(uwp_b.id.clone())
        );
        assert_eq!(std::fs::read(live_gdk.join("gdk.txt"))?, b"gdk-a");

        state.delete_installation(gdk_a.id.clone(), false).await?;
        assert_eq!(
            mojang_data::get_active_synced_installation_id_for_format(
                state.current_db().await?.pool(),
                BedrockPackageFormat::GdkMsixvc,
            )
            .await?,
            None
        );
        assert_eq!(
            mojang_data::get_active_synced_installation_id_for_format(
                state.current_db().await?.pool(),
                BedrockPackageFormat::UwpAppx,
            )
            .await?,
            Some(uwp_b.id.clone())
        );

        let search_pfn =
            versions::list_versions(state.current_db().await?.pool(), Some("1.26.7101.0_x64".to_string()), None)
                .await?;
        assert_eq!(search_pfn.len(), 1);
        assert_eq!(search_pfn[0].uuid, gdk_uuid);

        let search_literal_underscore =
            versions::list_versions(state.current_db().await?.pool(), Some("1.26.7101.0Xx64".to_string()), None)
                .await?;
        assert!(search_literal_underscore.is_empty());

        state.shutdown().await;
        Ok(())
    }

    #[test]
    fn emit_task_finished_reports_completed_cancelled_and_failed() {
        struct FinishedSink(std::sync::Mutex<Vec<BedrockTaskFinishedEvent>>);

        impl BedrockProgressSink for FinishedSink {
            fn on_download_progress(&self, _event: BedrockDownloadProgressEvent) {}
            fn on_extract_progress(&self, _event: BedrockExtractProgressEvent) {}
            fn on_task_finished(&self, event: BedrockTaskFinishedEvent) {
                if let Ok(mut list) = self.0.lock() {
                    list.push(event);
                }
            }
        }

        let sink = FinishedSink(std::sync::Mutex::new(Vec::new()));
        downloader::emit_task_finished(&sink, "t-ok", &Ok(()));
        downloader::emit_task_finished::<()>(
            &sink,
            "t-cancel",
            &Err(BedrockError::DownloadCancelled("cancelled".to_string())),
        );
        downloader::emit_task_finished::<()>(
            &sink,
            "t-fail",
            &Err(BedrockError::NetworkError("boom".to_string())),
        );

        let events = sink.0.lock().ok();
        assert_eq!(events.as_ref().map(|list| list.len()), Some(3));
        if let Some(list) = events {
            assert_eq!(list[0].task_id, "t-ok");
            assert_eq!(list[0].status, BedrockTaskStatus::Completed);
            assert!(list[0].error.is_none());
            assert_eq!(list[1].task_id, "t-cancel");
            assert_eq!(list[1].status, BedrockTaskStatus::Cancelled);
            assert!(list[1].error.is_none());
            assert_eq!(list[2].task_id, "t-fail");
            assert_eq!(list[2].status, BedrockTaskStatus::Failed);
            assert_eq!(
                list[2].error.as_ref().map(|e| e.code.as_str()),
                Some("NETWORK_ERROR")
            );
        }
    }

    #[tokio::test]
    async fn remove_version_files_honors_keep_packages_for_unregistered_gdk() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;

        let keep_settings = state
            .update_settings(BedrockSettingsPatch {
                keep_downloaded_packages: Some(true),
                ..Default::default()
            })
            .await?;
        let unregistered_pfn = "Microsoft.MinecraftUWP_1.26.1.0_x64__8wekyb3d8bbwe";
        let test_uuid = stable_gdk_uuid("1.26.0.1", "x64");
        versions::upsert_gdk_entries(
            state.current_db().await?.pool(),
            &[GdkCatalogEntry {
                uuid: test_uuid.clone(),
                version_name: "1.26.0.1".to_string(),
                channel: BedrockChannel::Release,
                package_full_name: unregistered_pfn.to_string(),
                architecture: "x64".to_string(),
                urls: vec![format!("http://assets1.xboxlive.com/1/{unregistered_pfn}.msixvc")],
            }],
        )
        .await?;
        let test_dir = state.current_paths().await?.versions_dir().join(&test_uuid);
        std::fs::create_dir_all(&test_dir)?;
        let test_file = test_dir.join(format!("{unregistered_pfn}.msixvc"));
        std::fs::write(&test_file, b"cached-data")?;

        versions::remove_version_files(
            state.current_db().await?.pool(),
            &state.current_paths().await?,
            &keep_settings,
            &state.task_manager,
            &test_uuid,
        )
        .await?;
        assert!(test_file.is_file());

        let delete_settings = state
            .update_settings(BedrockSettingsPatch {
                keep_downloaded_packages: Some(false),
                ..Default::default()
            })
            .await?;
        versions::remove_version_files(
            state.current_db().await?.pool(),
            &state.current_paths().await?,
            &delete_settings,
            &state.task_manager,
            &test_uuid,
        )
        .await?;
        assert!(!test_file.exists());

        assert!(is_allowed_gdk_cdn_url(&url::Url::parse(&format!(
            "http://assets1.xboxlive.com/1/{unregistered_pfn}.msixvc"
        ))?));
        assert!(gdk_backend::is_corrupt_or_signature_error(
            &BedrockError::WinRtError("HRESULT 0x800B0100: signature missing".to_string())
        ));
        assert!(gdk_backend::is_corrupt_or_signature_error(
            &BedrockError::WinRtError("HRESULT 0x80070570: file corrupt".to_string())
        ));
        assert!(!gdk_backend::is_corrupt_or_signature_error(
            &BedrockError::NetworkError("timeout".to_string())
        ));

        state.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn db_schema_v2_migrates_to_v3_preserving_rows_and_seeding_sentinels() -> TestResult {
        let tmp = TempDir::new()?;
        let paths = BedrockPaths::from_root(tmp.path().join("bedrock"));
        paths.ensure_layout().await?;

        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(paths.db_path())
            .create_if_missing(true);
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await?;

        sqlx::query(
            "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
        )
        .execute(&pool)
        .await?;
        sqlx::query(
            "CREATE TABLE bedrock_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at TEXT NOT NULL)",
        )
        .execute(&pool)
        .await?;
        sqlx::query(
            "CREATE TABLE bedrock_versions (
                uuid TEXT PRIMARY KEY,
                version_name TEXT NOT NULL,
                update_id TEXT NOT NULL,
                revision_number INTEGER NOT NULL DEFAULT 1,
                channel TEXT NOT NULL CHECK(channel = 'release'),
                package_format TEXT NOT NULL CHECK(package_format IN ('uwp_appx', 'gdk_msixvc')),
                status TEXT NOT NULL CHECK(status IN ('remote', 'downloading', 'extracting', 'installed', 'failed')),
                install_dir TEXT,
                package_size_bytes INTEGER,
                installed_at TEXT,
                updated_at TEXT NOT NULL,
                package_full_name TEXT,
                gdk_urls_json TEXT,
                architecture TEXT NOT NULL DEFAULT 'x64'
            )",
        )
        .execute(&pool)
        .await?;
        sqlx::query(
            "CREATE TABLE bedrock_installations (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                version_uuid TEXT NOT NULL,
                icon TEXT,
                directory_name TEXT NOT NULL UNIQUE,
                last_played_at TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                FOREIGN KEY(version_uuid) REFERENCES bedrock_versions(uuid)
            )",
        )
        .execute(&pool)
        .await?;
        sqlx::query(
            "CREATE TABLE bedrock_backups (
                id TEXT PRIMARY KEY,
                installation_id TEXT,
                label TEXT NOT NULL,
                archive_path TEXT NOT NULL,
                size_bytes INTEGER NOT NULL,
                created_at TEXT NOT NULL
            )",
        )
        .execute(&pool)
        .await?;
        sqlx::query("INSERT INTO schema_migrations (version, applied_at) VALUES (2, '2026-06-01T00:00:00Z')")
            .execute(&pool)
            .await?;
        sqlx::query(
            "INSERT INTO bedrock_versions (uuid, version_name, update_id, revision_number, channel, package_format, status, updated_at, package_full_name, gdk_urls_json, architecture)
             VALUES ('aaaaaaaa-1111-1111-1111-111111111111', '1.26.71.1', 'Microsoft.MinecraftUWP_1.26.7101.0_x64__8wekyb3d8bbwe', 1, 'release', 'gdk_msixvc', 'installed', '2026-06-01T00:00:00Z', 'Microsoft.MinecraftUWP_1.26.7101.0_x64__8wekyb3d8bbwe', '[]', 'x64')",
        )
        .execute(&pool)
        .await?;
        sqlx::query(
            "INSERT INTO bedrock_installations (id, name, version_uuid, directory_name, created_at, updated_at)
             VALUES ('inst-v2', 'Main Release', 'aaaaaaaa-1111-1111-1111-111111111111', 'main-release', '2026-06-01T00:00:00Z', '2026-06-01T00:00:00Z')",
        )
        .execute(&pool)
        .await?;
        pool.close().await;

        let migrated = BedrockDb::open(&paths).await?;
        let schema_ver: i64 = sqlx::query_scalar("SELECT MAX(version) FROM schema_migrations")
            .fetch_one(migrated.pool())
            .await?;
        assert_eq!(schema_ver, 3);

        let backup_files: Vec<String> = std::fs::read_dir(paths.db_backups_dir())?
            .filter_map(std::result::Result::ok)
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        assert!(backup_files.iter().any(|name| name.starts_with("bedrock-before-v3-")));

        let preserved = versions::fetch_version(
            migrated.pool(),
            "aaaaaaaa-1111-1111-1111-111111111111",
        )
        .await?;
        assert_eq!(preserved.version_name, "1.26.71.1");
        assert_eq!(preserved.status, BedrockVersionStatus::Installed);
        assert_eq!(
            preserved.package_full_name.as_deref(),
            Some("Microsoft.MinecraftUWP_1.26.7101.0_x64__8wekyb3d8bbwe")
        );

        let installations = installations::list_installations(migrated.pool()).await?;
        assert_eq!(installations.len(), 1);
        assert_eq!(installations[0].id, "inst-v2");

        for (sentinel, expected_channel) in [
            (LATEST_RELEASE_UUID, BedrockChannel::Release),
            (LATEST_PREVIEW_UUID, BedrockChannel::Preview),
            (LATEST_BETA_UUID, BedrockChannel::Beta),
        ] {
            let row = versions::fetch_version(migrated.pool(), sentinel).await?;
            assert_eq!(row.channel, expected_channel);
        }

        migrated.close().await;
        Ok(())
    }

    #[tokio::test]
    async fn gdk_links_preview_and_multi_channel_latest_resolution_and_display_version() -> TestResult {
        let arch = gdk_backend::host_gdk_architecture();
        let raw = format!(
            r#"{{
                "release": {{
                    "1.26.71.1": [
                        "http://assets1.xboxlive.com/1/Microsoft.MinecraftUWP_1.26.7101.0_{arch}__8wekyb3d8bbwe.msixvc"
                    ],
                    "1.26.72.2": [
                        "http://assets1.xboxlive.com/1/Microsoft.MinecraftWindowsBeta_1.26.7202.0_{arch}__8wekyb3d8bbwe.msixvc"
                    ]
                }},
                "preview": {{
                    "1.27.0.22": [
                        "http://assets1.xboxlive.com/1/Microsoft.MinecraftWindowsBeta_1.27.22.0_{arch}__8wekyb3d8bbwe.msixvc"
                    ],
                    "1.27.0.21": [
                        "http://assets1.xboxlive.com/1/Microsoft.MinecraftUWP_1.27.21.0_{arch}__8wekyb3d8bbwe.msixvc"
                    ]
                }},
                "beta": {{}}
            }}"#
        );

        let gdk_entries = parse_gdk_links_json(&raw)?;
        assert_eq!(gdk_entries.len(), 2);

        let rel = gdk_entries
            .iter()
            .find(|e| e.channel == BedrockChannel::Release)
            .ok_or("missing release entry")?;
        assert_eq!(rel.version_name, "1.26.71.1");
        assert_eq!(
            rel.uuid,
            stable_gdk_uuid_for_channel(BedrockChannel::Release, "1.26.71.1", arch)
        );

        let prev = gdk_entries
            .iter()
            .find(|e| e.channel == BedrockChannel::Preview)
            .ok_or("missing preview entry")?;
        assert_eq!(prev.version_name, "1.27.0.22");
        assert_eq!(
            prev.package_full_name,
            format!("Microsoft.MinecraftWindowsBeta_1.27.22.0_{arch}__8wekyb3d8bbwe")
        );
        assert_eq!(
            prev.uuid,
            stable_gdk_uuid_for_channel(BedrockChannel::Preview, "1.27.0.22", arch)
        );

        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;
        versions::upsert_gdk_entries(state.current_db().await?.pool(), &gdk_entries).await?;
        versions::upsert_version_entries(
            state.current_db().await?.pool(),
            &[
                versions::ParsedVersionEntry {
                    uuid: "bbbb1111-1111-1111-1111-111111111111".to_string(),
                    version_name: "1.20.80.20".to_string(),
                    update_id: "BBBB1111-1111-1111-1111-111111111111".to_string(),
                    revision_number: 1,
                    channel: BedrockChannel::Beta,
                    package_format: BedrockPackageFormat::UwpAppx,
                },
                versions::ParsedVersionEntry {
                    uuid: "bbbb2222-2222-2222-2222-222222222222".to_string(),
                    version_name: "1.21.10.20".to_string(),
                    update_id: "BBBB2222-2222-2222-2222-222222222222".to_string(),
                    revision_number: 1,
                    channel: BedrockChannel::Beta,
                    package_format: BedrockPackageFormat::UwpAppx,
                },
            ],
        )
        .await?;

        let latest_rel =
            versions::resolve_concrete_version(state.current_db().await?.pool(), LATEST_RELEASE_UUID).await?;
        let latest_prev =
            versions::resolve_concrete_version(state.current_db().await?.pool(), LATEST_PREVIEW_UUID).await?;
        let latest_beta =
            versions::resolve_concrete_version(state.current_db().await?.pool(), LATEST_BETA_UUID).await?;
        assert_eq!(latest_rel.version_name, "1.26.71.1");
        assert_eq!(latest_prev.version_name, "1.27.0.22");
        assert_eq!(latest_beta.version_name, "1.21.10.20");

        assert_eq!(
            system::format_display_version("1.26.7101.0", BedrockPackageFormat::GdkMsixvc),
            "1.26.71.1"
        );
        assert_eq!(
            system::format_display_version("1.21.114.1", BedrockPackageFormat::UwpAppx),
            "1.21.114.1"
        );

        #[cfg(windows)]
        {
            let prev_gdk = default_gdk_com_mojang_dir_for_channel(BedrockChannel::Preview)?;
            assert!(prev_gdk.ends_with(
                std::path::Path::new("Minecraft Bedrock Preview")
                    .join("Users")
                    .join("Shared")
                    .join("games")
                    .join("com.mojang")
            ));
            let prev_uwp = default_uwp_com_mojang_dir_for_channel(BedrockChannel::Preview)?;
            assert!(prev_uwp.ends_with(
                std::path::Path::new("Microsoft.MinecraftWindowsBeta_8wekyb3d8bbwe")
                    .join("LocalState")
                    .join("games")
                    .join("com.mojang")
            ));
        }
        assert_ne!(
            mojang_data::active_synced_key_for_channel_and_format(
                BedrockChannel::Release,
                BedrockPackageFormat::GdkMsixvc,
            ),
            mojang_data::active_synced_key_for_channel_and_format(
                BedrockChannel::Preview,
                BedrockPackageFormat::GdkMsixvc,
            )
        );

        state.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn package_cache_stats_and_clear_removes_only_cached_archives() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;
        let uuid = "11111111-2222-3333-4444-555555555555";

        let appx_path = state.current_paths().await?.downloads_dir().join(format!("{uuid}.appx"));
        let appx_bytes = b"cached-appx-archive-data";
        std::fs::write(&appx_path, appx_bytes)?;

        let version_dir = state.current_paths().await?.versions_dir().join(uuid);
        std::fs::create_dir_all(&version_dir)?;
        let msixvc_path = version_dir.join("pkg.msixvc");
        let msixvc_bytes = b"cached-msixvc-archive-payload";
        std::fs::write(&msixvc_path, msixvc_bytes)?;

        let manifest_path = version_dir.join("AppxManifest.xml");
        let manifest_bytes = b"<Package><Identity Name=\"Microsoft.MinecraftUWP\"/></Package>";
        std::fs::write(&manifest_path, manifest_bytes)?;

        let world_file = state
            .current_paths()
            .await?
            .installations_dir()
            .join("surv")
            .join("com.mojang")
            .join("minecraftWorlds")
            .join("W1")
            .join("level.dat");
        if let Some(parent) = world_file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let world_bytes = b"precious-world-level-dat";
        std::fs::write(&world_file, world_bytes)?;

        let expected_bytes = (appx_bytes.len() + msixvc_bytes.len()) as u64;
        let stats = state.get_package_cache_stats().await?;
        assert_eq!(stats.file_count, 2);
        assert_eq!(stats.total_bytes, expected_bytes);

        let cleared = state.clear_package_cache().await?;
        assert_eq!(cleared.removed_files, 2);
        assert_eq!(cleared.freed_bytes, expected_bytes);

        assert!(!appx_path.exists());
        assert!(!msixvc_path.exists());
        assert_eq!(std::fs::read(&manifest_path)?, manifest_bytes);
        assert_eq!(std::fs::read(&world_file)?, world_bytes);

        let after_stats = state.get_package_cache_stats().await?;
        assert_eq!(after_stats.file_count, 0);
        assert_eq!(after_stats.total_bytes, 0);

        state.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn delete_active_installation_flushes_modified_live_world_data() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;
        let settings = state.get_settings().await?;

        let uwp_uuid = "22222222-3333-4444-5555-666666666666";
        versions::upsert_version_entries(
            state.current_db().await?.pool(),
            &[versions::ParsedVersionEntry {
                uuid: uwp_uuid.to_string(),
                version_name: "1.21.114.1".to_string(),
                update_id: uwp_uuid.to_string(),
                revision_number: 1,
                channel: BedrockChannel::Release,
                package_format: BedrockPackageFormat::UwpAppx,
            }],
        )
        .await?;

        let active_inst = state
            .create_installation(CreateInstallationInput {
                name: "Active Survival".to_string(),
                version_uuid: uwp_uuid.to_string(),
                icon: None,
                directory_name: Some("active-survival".to_string()),
            })
            .await?;
        let other_inst = state
            .create_installation(CreateInstallationInput {
                name: "Other Survival".to_string(),
                version_uuid: uwp_uuid.to_string(),
                icon: None,
                directory_name: Some("other-survival".to_string()),
            })
            .await?;

        let live_dir = tmp.path().join("simulated-live").join("com.mojang");
        let live_world_dir = live_dir.join("minecraftWorlds").join("Survival");
        let live_db_dir = live_world_dir.join("db");
        std::fs::create_dir_all(&live_db_dir)?;
        std::fs::write(live_world_dir.join("level.dat"), b"initial-level-bytes")?;

        mojang_data::sync_com_mojang_for_installation(
            state.current_db().await?.pool(),
            &state.current_paths().await?,
            &settings,
            &active_inst,
            &live_dir,
            false,
        )
        .await?;

        let modified_level = b"modified-survival-level-dat-v2";
        let modified_ldb = b"leveldb-chunk-record-000001-verified";
        std::fs::write(live_world_dir.join("level.dat"), modified_level)?;
        std::fs::write(live_db_dir.join("000001.ldb"), modified_ldb)?;

        mojang_data::sync_com_mojang_for_installation(
            state.current_db().await?.pool(),
            &state.current_paths().await?,
            &settings,
            &other_inst,
            &live_dir,
            false,
        )
        .await?;

        state.delete_installation(active_inst.id.clone(), false).await?;

        let flushed_world_dir = state
            .current_paths()
            .await?
            .installations_dir()
            .join(&active_inst.directory_name)
            .join("com.mojang")
            .join("minecraftWorlds")
            .join("Survival");
        assert_eq!(std::fs::read(flushed_world_dir.join("level.dat"))?, modified_level);
        assert_eq!(
            std::fs::read(flushed_world_dir.join("db").join("000001.ldb"))?,
            modified_ldb
        );

        state.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn gdk_multi_root_sync_switch_isolation_and_delete_flush() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;
        let settings = state.get_settings().await?;

        let gdk_uuid = "99999999-1111-2222-3333-444444444444";
        versions::upsert_version_entries(
            state.current_db().await?.pool(),
            &[versions::ParsedVersionEntry {
                uuid: gdk_uuid.to_string(),
                version_name: "1.21.120.4".to_string(),
                update_id: gdk_uuid.to_string(),
                revision_number: 1,
                channel: BedrockChannel::Release,
                package_format: BedrockPackageFormat::GdkMsixvc,
            }],
        )
        .await?;

        let gdk_a = state
            .create_installation(CreateInstallationInput {
                name: "GDK A".to_string(),
                version_uuid: gdk_uuid.to_string(),
                icon: None,
                directory_name: Some("gdk-a".to_string()),
            })
            .await?;
        let gdk_b = state
            .create_installation(CreateInstallationInput {
                name: "GDK B".to_string(),
                version_uuid: gdk_uuid.to_string(),
                icon: None,
                directory_name: Some("gdk-b".to_string()),
            })
            .await?;

        let users_dir = tmp.path().join("Minecraft Bedrock").join("Users");
        let shared_mojang = users_dir.join("Shared").join("games").join("com.mojang");
        let user1_mojang = users_dir.join("1234567890").join("games").join("com.mojang");
        let user2_mojang = users_dir.join("9876543210").join("games").join("com.mojang");
        std::fs::create_dir_all(shared_mojang.join("resource_packs").join("shared-rp"))?;
        std::fs::write(
            shared_mojang
                .join("resource_packs")
                .join("shared-rp")
                .join("manifest.json"),
            b"shared-rp-v1",
        )?;
        std::fs::create_dir_all(user1_mojang.join("minecraftWorlds").join("world-a"))?;
        std::fs::write(
            user1_mojang
                .join("minecraftWorlds")
                .join("world-a")
                .join("level.dat"),
            b"world-a-v1",
        )?;

        mojang_data::sync_com_mojang_for_installation(
            state.current_db().await?.pool(),
            &state.current_paths().await?,
            &settings,
            &gdk_a,
            &shared_mojang,
            false,
        )
        .await?;

        let paths = state.current_paths().await?;
        assert_eq!(
            std::fs::read(
                paths
                    .installations_dir()
                    .join("gdk-a")
                    .join("com.mojang")
                    .join("resource_packs")
                    .join("shared-rp")
                    .join("manifest.json")
            )?,
            b"shared-rp-v1"
        );
        assert_eq!(
            std::fs::read(
                paths
                    .installations_dir()
                    .join("gdk-a")
                    .join("gdk-users")
                    .join("1234567890")
                    .join("com.mojang")
                    .join("minecraftWorlds")
                    .join("world-a")
                    .join("level.dat")
            )?,
            b"world-a-v1"
        );

        std::fs::write(
            user1_mojang
                .join("minecraftWorlds")
                .join("world-a")
                .join("level.dat"),
            b"world-a-v2",
        )?;
        std::fs::create_dir_all(user2_mojang.join("minecraftWorlds").join("world-extra"))?;
        std::fs::write(
            user2_mojang
                .join("minecraftWorlds")
                .join("world-extra")
                .join("level.dat"),
            b"extra-v1",
        )?;

        mojang_data::sync_com_mojang_for_installation(
            state.current_db().await?.pool(),
            &paths,
            &settings,
            &gdk_b,
            &shared_mojang,
            false,
        )
        .await?;
        assert!(!user1_mojang.join("minecraftWorlds").join("world-a").exists());
        assert!(!user2_mojang.join("minecraftWorlds").join("world-extra").exists());
        assert!(!shared_mojang.join("resource_packs").join("shared-rp").exists());

        std::fs::create_dir_all(user1_mojang.join("minecraftWorlds").join("world-b"))?;
        std::fs::write(
            user1_mojang
                .join("minecraftWorlds")
                .join("world-b")
                .join("level.dat"),
            b"world-b-v1",
        )?;
        mojang_data::flush_live_target_to_installation(
            &paths,
            &gdk_b,
            &shared_mojang,
            BedrockPackageFormat::GdkMsixvc,
            65_536,
        )
        .await?;
        assert_eq!(
            std::fs::read(
                paths
                    .installations_dir()
                    .join("gdk-b")
                    .join("gdk-users")
                    .join("1234567890")
                    .join("com.mojang")
                    .join("minecraftWorlds")
                    .join("world-b")
                    .join("level.dat")
            )?,
            b"world-b-v1"
        );

        mojang_data::sync_com_mojang_for_installation(
            state.current_db().await?.pool(),
            &paths,
            &settings,
            &gdk_a,
            &shared_mojang,
            false,
        )
        .await?;
        assert_eq!(
            std::fs::read(
                user1_mojang
                    .join("minecraftWorlds")
                    .join("world-a")
                    .join("level.dat")
            )?,
            b"world-a-v2"
        );
        assert_eq!(
            std::fs::read(
                user2_mojang
                    .join("minecraftWorlds")
                    .join("world-extra")
                    .join("level.dat")
            )?,
            b"extra-v1"
        );
        assert!(!user1_mojang.join("minecraftWorlds").join("world-b").exists());

        state.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn gdk_multi_root_backup_restore_and_legacy_zip_compat() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;
        let settings = state.get_settings().await?;
        let paths = state.current_paths().await?;

        let users_dir = tmp.path().join("Minecraft Bedrock").join("Users");
        let shared_mojang = users_dir.join("Shared").join("games").join("com.mojang");
        let user_mojang = users_dir.join("1122334455").join("games").join("com.mojang");
        std::fs::create_dir_all(shared_mojang.join("resource_packs").join("rp"))?;
        std::fs::write(
            shared_mojang.join("resource_packs").join("rp").join("pack.txt"),
            b"shared-pack-ok",
        )?;
        std::fs::create_dir_all(user_mojang.join("minecraftWorlds").join("w1"))?;
        std::fs::write(
            user_mojang.join("minecraftWorlds").join("w1").join("level.dat"),
            b"gdk-world-ok",
        )?;

        let backup = mojang_data::create_com_mojang_backup_with_live_dir(
            state.current_db().await?.pool(),
            &paths,
            &settings,
            None,
            "GDK Full Backup".to_string(),
            &shared_mojang,
        )
        .await?;

        let zip_file = std::fs::File::open(&backup.archive_path)?;
        let mut archive = zip::ZipArchive::new(zip_file)?;
        let mut names = Vec::new();
        for idx in 0..archive.len() {
            names.push(archive.by_index(idx)?.name()?.into_owned());
        }
        assert!(names.iter().any(|n| n == "resource_packs/rp/pack.txt"));
        assert!(
            names
                .iter()
                .any(|n| n == "__gdk_users__/1122334455/minecraftWorlds/w1/level.dat")
        );

        std::fs::write(
            shared_mojang.join("resource_packs").join("rp").join("pack.txt"),
            b"corrupt",
        )?;
        std::fs::write(shared_mojang.join("extra.txt"), b"remove-me")?;
        std::fs::write(
            user_mojang.join("minecraftWorlds").join("w1").join("level.dat"),
            b"corrupt-world",
        )?;

        mojang_data::restore_com_mojang_backup_with_live_dir(
            state.current_db().await?.pool(),
            &paths,
            &settings,
            &backup.id,
            &shared_mojang,
        )
        .await?;
        assert_eq!(
            std::fs::read(shared_mojang.join("resource_packs").join("rp").join("pack.txt"))?,
            b"shared-pack-ok"
        );
        assert!(!shared_mojang.join("extra.txt").exists());
        assert_eq!(
            std::fs::read(user_mojang.join("minecraftWorlds").join("w1").join("level.dat"))?,
            b"gdk-world-ok"
        );

        let gdk_uuid = "88888888-1111-2222-3333-444444444444";
        versions::upsert_version_entries(
            state.current_db().await?.pool(),
            &[versions::ParsedVersionEntry {
                uuid: gdk_uuid.to_string(),
                version_name: "1.21.120.4".to_string(),
                update_id: gdk_uuid.to_string(),
                revision_number: 1,
                channel: BedrockChannel::Release,
                package_format: BedrockPackageFormat::GdkMsixvc,
            }],
        )
        .await?;
        let inactive = state
            .create_installation(CreateInstallationInput {
                name: "Inactive GDK".to_string(),
                version_uuid: gdk_uuid.to_string(),
                icon: None,
                directory_name: Some("inactive-gdk".to_string()),
            })
            .await?;
        let inactive_shared = paths
            .installations_dir()
            .join("inactive-gdk")
            .join("com.mojang");
        let inactive_user = paths
            .installations_dir()
            .join("inactive-gdk")
            .join("gdk-users")
            .join("5544332211")
            .join("com.mojang");
        std::fs::create_dir_all(&inactive_shared)?;
        std::fs::write(inactive_shared.join("options.txt"), b"inactive-opts")?;
        std::fs::create_dir_all(inactive_user.join("minecraftWorlds").join("iw"))?;
        std::fs::write(
            inactive_user.join("minecraftWorlds").join("iw").join("level.dat"),
            b"inactive-world",
        )?;
        let inactive_backup = mojang_data::create_com_mojang_backup_with_live_dir(
            state.current_db().await?.pool(),
            &paths,
            &settings,
            Some(inactive.id.clone()),
            "Inactive Snapshot".to_string(),
            &shared_mojang,
        )
        .await?;
        std::fs::write(inactive_shared.join("options.txt"), b"changed")?;
        std::fs::write(
            inactive_user.join("minecraftWorlds").join("iw").join("level.dat"),
            b"changed-world",
        )?;
        mojang_data::restore_com_mojang_backup_with_live_dir(
            state.current_db().await?.pool(),
            &paths,
            &settings,
            &inactive_backup.id,
            &shared_mojang,
        )
        .await?;
        assert_eq!(std::fs::read(inactive_shared.join("options.txt"))?, b"inactive-opts");
        assert_eq!(
            std::fs::read(inactive_user.join("minecraftWorlds").join("iw").join("level.dat"))?,
            b"inactive-world"
        );

        let legacy_zip = paths.com_mojang_backups_dir().join("legacy-v142.zip");
        write_zip_entries(
            &legacy_zip,
            &[
                ("options.txt", b"legacy-opts"),
                ("minecraftWorlds/legacy/level.dat", b"legacy-world"),
            ],
        )?;
        sqlx::query(
            "INSERT INTO bedrock_backups (id, installation_id, label, archive_path, size_bytes, created_at)
             VALUES (?, NULL, ?, ?, 100, '2026-12-27T00:00:00Z')",
        )
        .bind("legacy-v142-id")
        .bind("Legacy")
        .bind(legacy_zip.to_string_lossy().as_ref())
        .execute(state.current_db().await?.pool())
        .await?;
        mojang_data::restore_com_mojang_backup_with_live_dir(
            state.current_db().await?.pool(),
            &paths,
            &settings,
            "legacy-v142-id",
            &shared_mojang,
        )
        .await?;
        assert_eq!(std::fs::read(shared_mojang.join("options.txt"))?, b"legacy-opts");
        assert_eq!(
            std::fs::read(shared_mojang.join("minecraftWorlds").join("legacy").join("level.dat"))?,
            b"legacy-world"
        );

        let bad_shared_zip = paths.com_mojang_backups_dir().join("bad-shared.zip");
        write_zip_entries(&bad_shared_zip, &[("__gdk_users__/Shared/evil.txt", b"nope")])?;
        sqlx::query(
            "INSERT INTO bedrock_backups (id, installation_id, label, archive_path, size_bytes, created_at)
             VALUES (?, NULL, ?, ?, 100, '2026-12-28T00:00:00Z')",
        )
        .bind("bad-shared-id")
        .bind("BadShared")
        .bind(bad_shared_zip.to_string_lossy().as_ref())
        .execute(state.current_db().await?.pool())
        .await?;
        let bad_res = mojang_data::restore_com_mojang_backup_with_live_dir(
            state.current_db().await?.pool(),
            &paths,
            &settings,
            "bad-shared-id",
            &shared_mojang,
        )
        .await;
        assert!(matches!(bad_res, Err(BedrockError::ZipSlipDetected(_))));

        state.shutdown().await;
        Ok(())
    }

    #[test]
    fn pick_live_com_mojang_dir_supports_preview_and_gdk_priority() -> TestResult {
        let tmp = TempDir::new()?;
        let rel_uwp = tmp.path().join("rel-uwp");
        let rel_gdk_shared = tmp.path().join("rel-gdk-shared");
        let rel_gdk_user = tmp.path().join("rel-gdk-users").join("100").join("games").join("com.mojang");
        let prev_uwp = tmp.path().join("prev-uwp");
        let prev_gdk_shared = tmp.path().join("prev-gdk-shared");
        let prev_gdk_user = tmp.path().join("prev-gdk-users").join("200").join("games").join("com.mojang");

        assert_eq!(
            mojang_data::pick_live_com_mojang_dir(
                &[],
                &rel_gdk_shared,
                &rel_uwp,
                &[],
                &prev_gdk_shared,
                &prev_uwp,
                Some(BedrockPackageFormat::GdkMsixvc),
            ),
            rel_gdk_shared
        );
        assert_eq!(
            mojang_data::pick_live_com_mojang_dir(
                &[],
                &rel_gdk_shared,
                &rel_uwp,
                &[],
                &prev_gdk_shared,
                &prev_uwp,
                Some(BedrockPackageFormat::UwpAppx),
            ),
            rel_uwp
        );

        std::fs::create_dir_all(&prev_uwp)?;
        assert_eq!(
            mojang_data::pick_live_com_mojang_dir(
                &[],
                &rel_gdk_shared,
                &rel_uwp,
                &[],
                &prev_gdk_shared,
                &prev_uwp,
                Some(BedrockPackageFormat::UwpAppx),
            ),
            prev_uwp
        );

        std::fs::create_dir_all(&prev_gdk_shared)?;
        assert_eq!(
            mojang_data::pick_live_com_mojang_dir(
                &[],
                &rel_gdk_shared,
                &rel_uwp,
                &[],
                &prev_gdk_shared,
                &prev_uwp,
                Some(BedrockPackageFormat::GdkMsixvc),
            ),
            prev_gdk_shared
        );

        std::fs::create_dir_all(&prev_gdk_user)?;
        let prev_users = vec![("200".to_string(), prev_gdk_user.clone())];
        assert_eq!(
            mojang_data::pick_live_com_mojang_dir(
                &[],
                &rel_gdk_shared,
                &rel_uwp,
                &prev_users,
                &prev_gdk_shared,
                &prev_uwp,
                Some(BedrockPackageFormat::GdkMsixvc),
            ),
            prev_gdk_user
        );

        std::fs::create_dir_all(&rel_uwp)?;
        assert_eq!(
            mojang_data::pick_live_com_mojang_dir(
                &[],
                &rel_gdk_shared,
                &rel_uwp,
                &prev_users,
                &prev_gdk_shared,
                &prev_uwp,
                Some(BedrockPackageFormat::GdkMsixvc),
            ),
            rel_uwp
        );

        std::fs::create_dir_all(&rel_gdk_shared)?;
        std::fs::create_dir_all(&rel_gdk_user)?;
        let rel_users = vec![("100".to_string(), rel_gdk_user.clone())];
        assert_eq!(
            mojang_data::pick_live_com_mojang_dir(
                &rel_users,
                &rel_gdk_shared,
                &rel_uwp,
                &prev_users,
                &prev_gdk_shared,
                &prev_uwp,
                Some(BedrockPackageFormat::GdkMsixvc),
            ),
            rel_gdk_user
        );
        Ok(())
    }

    #[test]
    fn resolve_installation_folder_routes_active_vs_inactive() -> TestResult {
        let tmp = TempDir::new()?;
        let users_dir = tmp.path().join("Users");
        let shared = users_dir.join("Shared").join("games").join("com.mojang");
        let uwp_live = tmp.path().join("uwp").join("com.mojang");
        let user1 = users_dir.join("111").join("games").join("com.mojang");
        let user2 = users_dir.join("222").join("games").join("com.mojang");

        assert_eq!(
            mojang_data::pick_active_installation_folder(
                BedrockPackageFormat::GdkMsixvc,
                Some(&users_dir),
                Some(&shared),
                Some(&uwp_live),
            )?,
            None
        );

        std::fs::create_dir_all(&shared)?;
        assert_eq!(
            mojang_data::pick_active_installation_folder(
                BedrockPackageFormat::GdkMsixvc,
                Some(&users_dir),
                Some(&shared),
                Some(&uwp_live),
            )?,
            Some(shared.clone())
        );

        std::fs::create_dir_all(&user1)?;
        assert_eq!(
            mojang_data::pick_active_installation_folder(
                BedrockPackageFormat::GdkMsixvc,
                Some(&users_dir),
                Some(&shared),
                Some(&uwp_live),
            )?,
            Some(user1)
        );

        std::fs::create_dir_all(&user2)?;
        assert_eq!(
            mojang_data::pick_active_installation_folder(
                BedrockPackageFormat::GdkMsixvc,
                Some(&users_dir),
                Some(&shared),
                Some(&uwp_live),
            )?,
            Some(users_dir.clone())
        );

        std::fs::create_dir_all(&uwp_live)?;
        assert_eq!(
            mojang_data::pick_active_installation_folder(
                BedrockPackageFormat::UwpAppx,
                Some(&users_dir),
                Some(&shared),
                Some(&uwp_live),
            )?,
            Some(uwp_live)
        );
        Ok(())
    }

    #[test]
    fn pick_live_backup_root_dir_returns_shared_root_when_only_gdk_user_dir_exists() -> TestResult {
        let tmp = TempDir::new()?;
        let rel_uwp = tmp.path().join("rel-uwp");
        let rel_gdk_shared = tmp
            .path()
            .join("rel-gdk")
            .join("Users")
            .join("Shared")
            .join("games")
            .join("com.mojang");
        let rel_gdk_user = tmp
            .path()
            .join("rel-gdk")
            .join("Users")
            .join("1234")
            .join("games")
            .join("com.mojang");
        let prev_uwp = tmp.path().join("prev-uwp");
        let prev_gdk_shared = tmp
            .path()
            .join("prev-gdk")
            .join("Users")
            .join("Shared")
            .join("games")
            .join("com.mojang");
        let prev_gdk_user = tmp
            .path()
            .join("prev-gdk")
            .join("Users")
            .join("5678")
            .join("games")
            .join("com.mojang");

        std::fs::create_dir_all(&prev_gdk_user)?;
        let prev_users = vec![("5678".to_string(), prev_gdk_user)];
        assert_eq!(
            mojang_data::pick_live_backup_root_dir(
                &[],
                &rel_gdk_shared,
                &rel_uwp,
                &prev_users,
                &prev_gdk_shared,
                &prev_uwp,
                Some(BedrockPackageFormat::GdkMsixvc),
            ),
            prev_gdk_shared
        );

        std::fs::create_dir_all(&rel_gdk_user)?;
        let rel_users = vec![("1234".to_string(), rel_gdk_user)];
        assert_eq!(
            mojang_data::pick_live_backup_root_dir(
                &rel_users,
                &rel_gdk_shared,
                &rel_uwp,
                &prev_users,
                &prev_gdk_shared,
                &prev_uwp,
                Some(BedrockPackageFormat::GdkMsixvc),
            ),
            rel_gdk_shared
        );
        Ok(())
    }

    #[tokio::test]
    async fn gdk_first_launch_with_existing_live_user_dir_applies_imported_profile_worlds()
    -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;
        let settings = state.get_settings().await?;
        let paths = state.current_paths().await?;

        let gdk_uuid = "77777777-1111-2222-3333-444444444444";
        versions::upsert_version_entries(
            state.current_db().await?.pool(),
            &[versions::ParsedVersionEntry {
                uuid: gdk_uuid.to_string(),
                version_name: "1.21.120.4".to_string(),
                update_id: gdk_uuid.to_string(),
                revision_number: 1,
                channel: BedrockChannel::Release,
                package_format: BedrockPackageFormat::GdkMsixvc,
            }],
        )
        .await?;

        let inst = state
            .create_installation(CreateInstallationInput {
                name: "Imported GDK".to_string(),
                version_uuid: gdk_uuid.to_string(),
                icon: None,
                directory_name: Some("imported-gdk".to_string()),
            })
            .await?;

        let users_dir = tmp.path().join("Minecraft Bedrock").join("Users");
        let shared_mojang = users_dir.join("Shared").join("games").join("com.mojang");
        let live_user = users_dir.join("4242").join("games").join("com.mojang");
        std::fs::create_dir_all(live_user.join("minecraftWorlds").join("old-live"))?;
        std::fs::write(
            live_user
                .join("minecraftWorlds")
                .join("old-live")
                .join("level.dat"),
            b"old-live-world",
        )?;

        let profile_user = paths
            .installations_dir()
            .join("imported-gdk")
            .join("gdk-users")
            .join("4242")
            .join("com.mojang");
        std::fs::create_dir_all(profile_user.join("minecraftWorlds").join("new-import"))?;
        std::fs::write(
            profile_user
                .join("minecraftWorlds")
                .join("new-import")
                .join("level.dat"),
            b"imported-world-bytes",
        )?;

        mojang_data::sync_com_mojang_for_installation(
            state.current_db().await?.pool(),
            &paths,
            &settings,
            &inst,
            &shared_mojang,
            true,
        )
        .await?;

        assert_eq!(
            std::fs::read(
                live_user
                    .join("minecraftWorlds")
                    .join("new-import")
                    .join("level.dat")
            )?,
            b"imported-world-bytes"
        );
        assert!(!live_user.join("minecraftWorlds").join("old-live").exists());

        state.shutdown().await;
        Ok(())
    }

    #[test]
    fn commit_staged_swaps_rolls_back_all_roots_on_midway_failure() -> TestResult {
        let tmp = TempDir::new()?;
        let dest1 = tmp.path().join("root1").join("com.mojang");
        let staged1 = tmp.path().join("root1").join(".staging-1");
        std::fs::create_dir_all(&dest1)?;
        std::fs::write(dest1.join("keep.txt"), b"orig-1")?;
        std::fs::create_dir_all(&staged1)?;
        std::fs::write(staged1.join("new.txt"), b"new-1")?;

        let dest2 = tmp.path().join("root2").join("com.mojang");
        let missing_staged2 = tmp.path().join("root2").join(".staging-missing");
        std::fs::create_dir_all(&dest2)?;
        std::fs::write(dest2.join("keep.txt"), b"orig-2")?;

        let err = mojang_data::commit_staged_swaps(&[
            (staged1.clone(), dest1.clone()),
            (missing_staged2, dest2.clone()),
        ]);
        assert!(err.is_err());
        assert_eq!(std::fs::read(dest1.join("keep.txt"))?, b"orig-1");
        assert!(!dest1.join("new.txt").exists());
        assert_eq!(std::fs::read(dest2.join("keep.txt"))?, b"orig-2");

        let dest3 = tmp.path().join("root3").join("com.mojang");
        let staged3 = tmp.path().join("root3").join(".staging-3");
        std::fs::create_dir_all(&staged3)?;
        std::fs::write(staged3.join("target-only.txt"), b"only-3")?;
        let committed = mojang_data::commit_staged_swaps(&[
            (staged1, dest1.clone()),
            (staged3, dest3.clone()),
        ])?;
        assert_eq!(std::fs::read(dest1.join("new.txt"))?, b"new-1");
        assert_eq!(std::fs::read(dest3.join("target-only.txt"))?, b"only-3");
        committed.rollback();
        assert_eq!(std::fs::read(dest1.join("keep.txt"))?, b"orig-1");
        assert!(!dest1.join("new.txt").exists());
        assert!(!dest3.exists());
        Ok(())
    }

    #[tokio::test]
    async fn restore_backup_rejects_case_conflicting_gdk_uids_and_creates_no_dirs_on_late_zip_slip()
    -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;
        let settings = state.get_settings().await?;
        let paths = state.current_paths().await?;

        let users_dir = tmp.path().join("Minecraft Bedrock").join("Users");
        let shared_mojang = users_dir.join("Shared").join("games").join("com.mojang");

        let conflict_zip = paths.com_mojang_backups_dir().join("case-conflict.zip");
        write_zip_entries(
            &conflict_zip,
            &[
                ("__gdk_users__/abc/options.txt", b"lower"),
                ("__gdk_users__/ABC/options.txt", b"upper"),
            ],
        )?;
        sqlx::query(
            "INSERT INTO bedrock_backups (id, installation_id, label, archive_path, size_bytes, created_at)
             VALUES (?, NULL, ?, ?, 100, '2026-12-28T00:00:00Z')",
        )
        .bind("case-conflict-id")
        .bind("CaseConflict")
        .bind(conflict_zip.to_string_lossy().as_ref())
        .execute(state.current_db().await?.pool())
        .await?;
        let conflict_res = mojang_data::restore_com_mojang_backup_with_live_dir(
            state.current_db().await?.pool(),
            &paths,
            &settings,
            "case-conflict-id",
            &shared_mojang,
        )
        .await;
        assert!(matches!(conflict_res, Err(BedrockError::ZipSlipDetected(_))));
        assert!(!users_dir.join("abc").exists());
        assert!(!users_dir.join("ABC").exists());

        let late_slip_zip = paths.com_mojang_backups_dir().join("late-slip.zip");
        write_zip_entries(
            &late_slip_zip,
            &[
                ("__gdk_users__/9999/minecraftWorlds/w1/level.dat", b"ok"),
                ("../late-escape.txt", b"boom"),
            ],
        )?;
        sqlx::query(
            "INSERT INTO bedrock_backups (id, installation_id, label, archive_path, size_bytes, created_at)
             VALUES (?, NULL, ?, ?, 100, '2026-12-28T00:00:01Z')",
        )
        .bind("late-slip-id")
        .bind("LateSlip")
        .bind(late_slip_zip.to_string_lossy().as_ref())
        .execute(state.current_db().await?.pool())
        .await?;
        let slip_res = mojang_data::restore_com_mojang_backup_with_live_dir(
            state.current_db().await?.pool(),
            &paths,
            &settings,
            "late-slip-id",
            &shared_mojang,
        )
        .await;
        assert!(matches!(slip_res, Err(BedrockError::ZipSlipDetected(_))));
        assert!(!users_dir.join("9999").exists());

        state.shutdown().await;
        Ok(())
    }

    #[test]
    fn sweep_orphaned_temp_entries_cleans_gdk_users_com_mojang_and_addon_temp() -> TestResult {
        let tmp = TempDir::new()?;
        let paths = BedrockPaths::from_root(tmp.path().join("bedrock"));
        let inst_root = paths.installations_dir().join("inst-gdk");
        let uid_root = inst_root.join("gdk-users").join("12345");
        let uid_mojang = uid_root.join("com.mojang");
        let uid_staging = uid_root.join(".staging-uid");
        let uid_world_staging = uid_mojang.join("minecraftWorlds").join(".staging-world");
        let inst_rp_staging = inst_root
            .join("com.mojang")
            .join("resource_packs")
            .join(".staging-rp");
        let keep_world = uid_mojang.join("minecraftWorlds").join("real-world");
        let live_parent = tmp.path().join("live-games");
        let live_bp_staging = live_parent
            .join("com.mojang")
            .join("behavior_packs")
            .join(".staging-bp");
        let addon_temp_root = tmp.path().join("addon-temp");
        let addon_orphan = addon_temp_root.join("cookielauncher-addon-abc");
        let addon_unrelated = addon_temp_root.join("other-dir");

        for dir in [
            &uid_staging,
            &uid_world_staging,
            &inst_rp_staging,
            &keep_world,
            &live_bp_staging,
            &addon_orphan,
            &addon_unrelated,
        ] {
            std::fs::create_dir_all(dir)?;
        }

        db::sweep_orphaned_temp_entries_with_roots(
            &paths,
            None,
            None,
            &[live_parent],
            Some(&addon_temp_root),
        );

        assert!(!uid_staging.exists());
        assert!(!uid_world_staging.exists());
        assert!(!inst_rp_staging.exists());
        assert!(!live_bp_staging.exists());
        assert!(!addon_orphan.exists());
        assert!(keep_world.is_dir());
        assert!(addon_unrelated.is_dir());
        Ok(())
    }

    #[tokio::test]
    async fn import_content_async_enforces_lock_when_launch_lock_held() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;
        let inst = state.list_installations().await?.remove(0);
        let dummy = tmp.path().join("pack.mcpack");
        write_zip_entries(&dummy, &[("manifest.json", b"{}")])?;

        let _lock = state.launch_lock.lock().await;
        let err = state
            .import_content(inst.id, dummy.to_string_lossy().into_owned())
            .await;
        assert!(matches!(err, Err(BedrockError::IoLocked(_))));
        drop(_lock);

        state.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn gdk_first_adoption_failure_leaves_target_untouched_and_preserves_live_worlds()
    -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;
        let settings = state.get_settings().await?;
        let paths = state.current_paths().await?;

        let gdk_uuid = "66666666-1111-2222-3333-444444444444";
        versions::upsert_version_entries(
            state.current_db().await?.pool(),
            &[versions::ParsedVersionEntry {
                uuid: gdk_uuid.to_string(),
                version_name: "1.21.120.4".to_string(),
                update_id: gdk_uuid.to_string(),
                revision_number: 1,
                channel: BedrockChannel::Release,
                package_format: BedrockPackageFormat::GdkMsixvc,
            }],
        )
        .await?;

        let inst = state
            .create_installation(CreateInstallationInput {
                name: "Adopt Fail Test".to_string(),
                version_uuid: gdk_uuid.to_string(),
                icon: None,
                directory_name: Some("adopt-fail".to_string()),
            })
            .await?;

        let users_dir = tmp.path().join("Minecraft Bedrock").join("Users");
        let shared_mojang = users_dir.join("Shared").join("games").join("com.mojang");
        let live_user = users_dir.join("1234").join("games").join("com.mojang");
        std::fs::create_dir_all(shared_mojang.join("resource_packs").join("rp"))?;
        std::fs::write(
            shared_mojang
                .join("resource_packs")
                .join("rp")
                .join("manifest.json"),
            b"shared-ok",
        )?;
        std::fs::create_dir_all(live_user.join("minecraftWorlds").join("precious"))?;
        std::fs::write(
            live_user
                .join("minecraftWorlds")
                .join("precious")
                .join("level.dat"),
            b"precious-world-bytes",
        )?;

        let blocker_parent = paths
            .installations_dir()
            .join("adopt-fail")
            .join("gdk-users");
        std::fs::create_dir_all(&blocker_parent)?;
        let blocker_file = blocker_parent.join("1234");
        std::fs::write(&blocker_file, b"block-dir")?;

        let first_err = mojang_data::sync_com_mojang_for_installation(
            state.current_db().await?.pool(),
            &paths,
            &settings,
            &inst,
            &shared_mojang,
            false,
        )
        .await;
        assert!(first_err.is_err());
        assert!(
            !paths
                .installations_dir()
                .join("adopt-fail")
                .join("com.mojang")
                .exists()
        );
        assert_eq!(
            std::fs::read(
                live_user
                    .join("minecraftWorlds")
                    .join("precious")
                    .join("level.dat")
            )?,
            b"precious-world-bytes"
        );

        std::fs::remove_file(&blocker_file)?;

        mojang_data::sync_com_mojang_for_installation(
            state.current_db().await?.pool(),
            &paths,
            &settings,
            &inst,
            &shared_mojang,
            false,
        )
        .await?;

        assert_eq!(
            std::fs::read(
                live_user
                    .join("minecraftWorlds")
                    .join("precious")
                    .join("level.dat")
            )?,
            b"precious-world-bytes"
        );
        assert_eq!(
            std::fs::read(
                paths
                    .installations_dir()
                    .join("adopt-fail")
                    .join("com.mojang")
                    .join("resource_packs")
                    .join("rp")
                    .join("manifest.json")
            )?,
            b"shared-ok"
        );
        assert_eq!(
            std::fs::read(
                paths
                    .installations_dir()
                    .join("adopt-fail")
                    .join("gdk-users")
                    .join("1234")
                    .join("com.mojang")
                    .join("minecraftWorlds")
                    .join("precious")
                    .join("level.dat")
            )?,
            b"precious-world-bytes"
        );

        state.shutdown().await;
        Ok(())
    }
}
