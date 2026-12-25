pub mod backend;
pub mod db;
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
pub use db::{BedrockDb, LATEST_RELEASE_UUID, SCHEMA_VERSION, backup_db_before_migration};
pub use downloader::{BedrockProgressSink, BedrockTaskManager, build_http_client};
pub use error::{BedrockError, BedrockErrorPayload, Result};
pub use gdk_backend::{
    GDK_TRANSITION_VERSION, GdkMsixvcBackend, backend_for_format, classify_package_format,
    default_gdk_data_dir, detect_package_format_on_disk,
};
pub use models::{
    BedrockBackup, BedrockChannel, BedrockDownloadPhase, BedrockDownloadProgressEvent,
    BedrockExtractProgressEvent, BedrockInstallation, BedrockLaunchResult, BedrockPackageFormat,
    BedrockPackageProgressEvent, BedrockPackageStage, BedrockSettings, BedrockSettingsPatch,
    BedrockSystemStatus, BedrockTaskFinishedEvent, BedrockTaskHandle, BedrockTaskStatus,
    BedrockVersion, BedrockVersionStatus, CreateInstallationInput, UpdateInstallationInput,
};
pub use paths::{BedrockPaths, slugify_directory_name, validate_directory_name};
pub use system::MINECRAFT_RELEASE_PFN;
pub use uwp_backend::{MINECRAFT_RELEASE_AUMID, UwpAppxBackend};

use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::OnceCell;

#[derive(Debug, Clone)]
pub struct BedrockState {
    pub paths: BedrockPaths,
    pub db: BedrockDb,
    pub task_manager: Arc<BedrockTaskManager>,
    pub launch_lock: Arc<tokio::sync::Mutex<()>>,
    http_client: Arc<OnceCell<reqwest::Client>>,
}

impl BedrockState {
    pub async fn init_default() -> Result<Self> {
        let paths = BedrockPaths::default_paths()?;
        Self::init_with_paths(paths).await
    }

    pub async fn init_with_root(root: PathBuf) -> Result<Self> {
        Self::init_with_paths(BedrockPaths::from_root(root)).await
    }

    async fn init_with_paths(paths: BedrockPaths) -> Result<Self> {
        let db = BedrockDb::open(&paths).await?;
        Ok(Self {
            paths,
            db,
            task_manager: Arc::new(BedrockTaskManager::new()),
            launch_lock: Arc::new(tokio::sync::Mutex::new(())),
            http_client: Arc::new(OnceCell::new()),
        })
    }

    pub async fn http_client(&self) -> Result<reqwest::Client> {
        self.http_client
            .get_or_try_init(|| async { downloader::build_http_client() })
            .await
            .cloned()
    }

    pub async fn get_system_status(&self) -> Result<BedrockSystemStatus> {
        system::get_system_status(&self.paths).await
    }

    pub fn open_developer_settings(&self) -> Result<()> {
        system::open_developer_settings()
    }

    pub async fn get_settings(&self) -> Result<BedrockSettings> {
        settings::get_settings(self.db.pool()).await
    }

    pub async fn update_settings(&self, patch: BedrockSettingsPatch) -> Result<BedrockSettings> {
        settings::update_settings(self.db.pool(), patch).await
    }

    pub async fn list_installations(&self) -> Result<Vec<BedrockInstallation>> {
        installations::list_installations(self.db.pool()).await
    }

    pub async fn create_installation(
        &self,
        input: CreateInstallationInput,
    ) -> Result<BedrockInstallation> {
        installations::create_installation(self.db.pool(), &self.paths, input).await
    }

    pub async fn update_installation(
        &self,
        input: UpdateInstallationInput,
    ) -> Result<BedrockInstallation> {
        installations::update_installation(self.db.pool(), input).await
    }

    pub async fn delete_installation(&self, id: String, delete_data: bool) -> Result<()> {
        let _guard = self.launch_lock.try_lock().map_err(|_| {
            BedrockError::IoLocked(
                "Another Bedrock launch, backup, restore, or deletion operation is already in progress"
                    .to_string(),
            )
        })?;
        installations::delete_installation(self.db.pool(), &self.paths, &id, delete_data).await
    }

    pub async fn refresh_version_catalog(&self) -> Result<Vec<BedrockVersion>> {
        let client = self.http_client().await?;
        versions::refresh_version_catalog(self.db.pool(), &client).await
    }

    pub async fn list_versions(
        &self,
        query: Option<String>,
        installed_only: Option<bool>,
    ) -> Result<Vec<BedrockVersion>> {
        versions::list_versions(self.db.pool(), query, installed_only).await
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

    pub async fn remove_version_files(&self, uuid: &str) -> Result<()> {
        let _guard = self.launch_lock.try_lock().map_err(|_| {
            BedrockError::IoLocked(
                "Another Bedrock launch, backup, restore, or removal operation is already in progress"
                    .to_string(),
            )
        })?;
        let settings = self.get_settings().await?;
        versions::remove_version_files(
            self.db.pool(),
            &self.paths,
            &settings,
            &self.task_manager,
            uuid,
        )
        .await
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
        mojang_data::list_backups(self.db.pool(), installation_id).await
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
        mojang_data::open_data_folder(self.db.pool(), &self.paths, &target).await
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
            .fetch_one(state.db.pool())
            .await?;
        assert_eq!(journal_mode.to_ascii_lowercase(), "wal");

        let foreign_keys: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(state.db.pool())
            .await?;
        assert_eq!(foreign_keys, 1);

        let version_row = sqlx::query(
            "SELECT uuid, version_name, update_id, channel, package_format, status
             FROM bedrock_versions
             WHERE uuid = ?",
        )
        .bind(LATEST_RELEASE_UUID)
        .fetch_one(state.db.pool())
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
        assert!(state.paths.installations_dir().join("latest-release").is_dir());

        let backups_before = std::fs::read_dir(state.paths.db_backups_dir())?.count();
        assert_eq!(backups_before, 0);

        state.db.close().await;

        let reopened = BedrockState::init_with_root(root).await?;
        let reopened_installations = reopened.list_installations().await?;
        assert_eq!(reopened_installations.len(), 1);
        let backups_after = std::fs::read_dir(reopened.paths.db_backups_dir())?.count();
        assert_eq!(backups_after, 0);

        reopened.db.close().await;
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
        assert!(entries.iter().any(|name| name.starts_with("bedrock-before-v1-")));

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
        assert_eq!(defaults.max_concurrent_downloads, 2);
        assert_eq!(defaults.download_buffer_bytes, 131_072);
        assert!(!defaults.keep_downloaded_packages);
        assert!(defaults.custom_versions_dir.is_none());
        assert!(defaults.default_installation_id.is_none());

        let existing_installations = state.list_installations().await?;
        let default_inst_id = existing_installations[0].id.clone();

        let updated = state
            .update_settings(BedrockSettingsPatch {
                auto_backup_before_switch: Some(false),
                keep_backups_limit: Some(999),
                max_concurrent_downloads: Some(10),
                download_buffer_bytes: Some(1024),
                keep_downloaded_packages: Some(true),
                custom_versions_dir: Some(Some("C:\\BedrockVersions".to_string())),
                default_installation_id: Some(Some(default_inst_id.clone())),
            })
            .await?;

        assert!(!updated.auto_backup_before_switch);
        assert_eq!(updated.keep_backups_limit, 50);
        assert_eq!(updated.max_concurrent_downloads, 2);
        assert_eq!(updated.download_buffer_bytes, 65_536);
        assert!(updated.keep_downloaded_packages);
        assert_eq!(
            updated.custom_versions_dir.as_deref(),
            Some("C:\\BedrockVersions")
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
            r#"{"custom_versions_dir": null, "default_installation_id": null}"#,
        )?;
        let after_clear = state.update_settings(cleared).await?;
        assert!(after_clear.custom_versions_dir.is_none());
        assert!(after_clear.default_installation_id.is_none());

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

        state.db.close().await;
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
        assert!(state.paths.installations_dir().join(&first.directory_name).is_dir());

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

        let kept_dir = state.paths.installations_dir().join(&first.directory_name);
        state.delete_installation(first.id, false).await?;
        assert!(kept_dir.is_dir());

        let removed_dir = state.paths.installations_dir().join(&second.directory_name);
        state.delete_installation(second.id, true).await?;
        assert!(!removed_dir.exists());

        state.db.close().await;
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
        let status = system::get_system_status(&paths).await?;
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
            ["", "eeeeeeee-bbbb-cccc-dddd-555555555555", 0],
            ["1.21.50.1", "bad<xml>id", 0],
            ["1.21.50.2", "aaaaaaaa-bbbb-cccc-dddd-111111111111", 0],
            ["broken-tuple", 0],
            "not-an-array"
        ]"#;

        let parsed = versions::parse_version_db_json(raw)?;
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].version_name, "1.21.51.1");
        assert_eq!(parsed[0].uuid, "aaaaaaaa-bbbb-cccc-dddd-111111111111");
        assert_eq!(parsed[0].update_id, "AAAAAAAA-BBBB-CCCC-DDDD-111111111111");
        assert_eq!(parsed[0].revision_number, 1);
        assert_eq!(parsed[1].version_name, "1.21.114.1");
        assert_eq!(parsed[1].uuid, "dddddddd-bbbb-cccc-dddd-444444444444");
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
                package_format: BedrockPackageFormat::UwpAppx,
            },
            versions::ParsedVersionEntry {
                uuid: "22222222-2222-2222-2222-222222222222".to_string(),
                version_name: "1.9.0.15".to_string(),
                update_id: "22222222-2222-2222-2222-222222222222".to_string(),
                revision_number: 1,
                package_format: BedrockPackageFormat::UwpAppx,
            },
            versions::ParsedVersionEntry {
                uuid: "33333333-3333-3333-3333-333333333333".to_string(),
                version_name: "1.21.51.1".to_string(),
                update_id: "33333333-3333-3333-3333-333333333333".to_string(),
                revision_number: 1,
                package_format: BedrockPackageFormat::UwpAppx,
            },
            versions::ParsedVersionEntry {
                uuid: "44444444-4444-4444-4444-444444444444".to_string(),
                version_name: "1.21.114.1".to_string(),
                update_id: "44444444-4444-4444-4444-444444444444".to_string(),
                revision_number: 1,
                package_format: BedrockPackageFormat::UwpAppx,
            },
        ];

        versions::upsert_version_entries(state.db.pool(), &initial).await?;

        let installed_dir = state
            .paths
            .versions_dir()
            .join("33333333-3333-3333-3333-333333333333");
        let installed_dir_str = installed_dir.to_string_lossy().into_owned();
        sqlx::query(
            "UPDATE bedrock_versions
             SET status = 'installed', install_dir = ?, package_size_bytes = 4096, installed_at = '2026-12-25T00:00:00Z'
             WHERE uuid = '33333333-3333-3333-3333-333333333333'",
        )
        .bind(&installed_dir_str)
        .execute(state.db.pool())
        .await?;

        let refreshed = vec![versions::ParsedVersionEntry {
            uuid: "33333333-3333-3333-3333-333333333333".to_string(),
            version_name: "1.21.51.1".to_string(),
            update_id: "33333333-3333-3333-3333-333333333333".to_string(),
            revision_number: 2,
            package_format: BedrockPackageFormat::UwpAppx,
        }];
        versions::upsert_version_entries(state.db.pool(), &refreshed).await?;

        let list = state.list_versions(None, None).await?;
        let names: Vec<&str> = list.iter().map(|v| v.version_name.as_str()).collect();
        assert_eq!(
            names,
            vec!["Latest Release", "1.21.114.1", "1.21.51.1", "1.9.0.15", "0.13.0.0"]
        );

        let preserved = versions::fetch_version(
            state.db.pool(),
            "33333333-3333-3333-3333-333333333333",
        )
        .await?;
        assert_eq!(preserved.status, BedrockVersionStatus::Installed);
        assert_eq!(preserved.install_dir.as_deref(), Some(installed_dir_str.as_str()));
        assert_eq!(preserved.package_size_bytes, Some(4096));
        assert_eq!(preserved.installed_at.as_deref(), Some("2026-12-25T00:00:00Z"));
        assert_eq!(preserved.revision_number, 2);

        let installed_only = state.list_versions(None, Some(true)).await?;
        assert_eq!(installed_only.len(), 1);
        assert_eq!(installed_only[0].uuid, "33333333-3333-3333-3333-333333333333");

        let resolved_latest =
            versions::resolve_concrete_version(state.db.pool(), LATEST_RELEASE_UUID).await?;
        assert_eq!(resolved_latest.version_name, "1.21.114.1");

        state.db.close().await;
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
            state.db.pool(),
            &[versions::ParsedVersionEntry {
                uuid: uuid.to_string(),
                version_name: "1.21.50.7".to_string(),
                update_id: uuid.to_string(),
                revision_number: 1,
                package_format: BedrockPackageFormat::UwpAppx,
            }],
        )
        .await?;

        let install_dir = state.paths.versions_dir().join(uuid);
        std::fs::create_dir_all(&install_dir)?;
        std::fs::write(install_dir.join("AppxManifest.xml"), b"<Package/>")?;
        let cached_appx = state.paths.downloads_dir().join(format!("{uuid}.appx"));
        std::fs::write(&cached_appx, b"pkg")?;

        sqlx::query(
            "UPDATE bedrock_versions
             SET status = 'installed', install_dir = ?, package_size_bytes = 10, installed_at = '2026-12-25T00:00:00Z'
             WHERE uuid = ?",
        )
        .bind(install_dir.to_string_lossy().as_ref())
        .bind(uuid)
        .execute(state.db.pool())
        .await?;

        {
            let _guard = state.task_manager.reserve_version(uuid, "busy")?;
            let busy_err = state.remove_version_files(uuid).await;
            assert!(matches!(busy_err, Err(BedrockError::IoLocked(_))));
        }

        state.remove_version_files(uuid).await?;
        assert!(!install_dir.exists());
        assert!(!cached_appx.exists());
        let after = versions::fetch_version(state.db.pool(), uuid).await?;
        assert_eq!(after.status, BedrockVersionStatus::Remote);
        assert!(after.install_dir.is_none());
        assert!(after.installed_at.is_none());

        let symlink_uuid = "87654321-4321-4321-4321-ba0987654321";
        let external_target = tmp.path().join("outside");
        std::fs::create_dir_all(&external_target)?;
        let symlink_path = state.paths.versions_dir().join(symlink_uuid);

        #[cfg(windows)]
        let symlink_created =
            std::os::windows::fs::symlink_dir(&external_target, &symlink_path).is_ok();
        #[cfg(not(windows))]
        let symlink_created =
            std::os::unix::fs::symlink(&external_target, &symlink_path).is_ok();

        if symlink_created {
            versions::upsert_version_entries(
                state.db.pool(),
                &[versions::ParsedVersionEntry {
                    uuid: symlink_uuid.to_string(),
                    version_name: "1.21.40.1".to_string(),
                    update_id: symlink_uuid.to_string(),
                    revision_number: 1,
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
            .execute(state.db.pool())
            .await?;

            let sym_err = state.remove_version_files(symlink_uuid).await;
            assert!(matches!(
                sym_err,
                Err(BedrockError::InvalidPathOrTraversal(_))
            ));
            assert!(external_target.exists());
        }

        state.db.close().await;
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
            state.db.pool(),
            &[
                versions::ParsedVersionEntry {
                    uuid: downloading_uuid.to_string(),
                    version_name: "1.21.50.1".to_string(),
                    update_id: downloading_uuid.to_string(),
                    revision_number: 1,
                    package_format: BedrockPackageFormat::UwpAppx,
                },
                versions::ParsedVersionEntry {
                    uuid: extracting_uuid.to_string(),
                    version_name: "1.21.50.2".to_string(),
                    update_id: extracting_uuid.to_string(),
                    revision_number: 1,
                    package_format: BedrockPackageFormat::UwpAppx,
                },
            ],
        )
        .await?;

        sqlx::query("UPDATE bedrock_versions SET status = 'downloading' WHERE uuid = ?")
            .bind(downloading_uuid)
            .execute(state.db.pool())
            .await?;
        sqlx::query("UPDATE bedrock_versions SET status = 'extracting' WHERE uuid = ?")
            .bind(extracting_uuid)
            .execute(state.db.pool())
            .await?;

        state.db.close().await;

        let reopened = BedrockState::init_with_root(root).await?;
        let d = versions::fetch_version(reopened.db.pool(), downloading_uuid).await?;
        let e = versions::fetch_version(reopened.db.pool(), extracting_uuid).await?;
        assert_eq!(d.status, BedrockVersionStatus::Failed);
        assert_eq!(e.status, BedrockVersionStatus::Failed);

        reopened.db.close().await;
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
            state.db.pool(),
            &state.paths,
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
            state.db.pool(),
            &state.paths,
            &settings,
            &backup.id,
            &live_dir,
        )
        .await?;

        assert_eq!(std::fs::read(world_dir.join("level.dat"))?, b"alpha-bytes-v1");
        assert_eq!(std::fs::read(live_dir.join("options.txt"))?, b"gfx_vsync:1");
        assert!(!live_dir.join("extra.txt").exists());

        state.db.close().await;
        Ok(())
    }

    #[tokio::test]
    async fn com_mojang_restore_rejects_zip_slip_and_preserves_files() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;
        let live_dir = tmp.path().join("live").join("com.mojang");
        std::fs::create_dir_all(&live_dir)?;
        std::fs::write(live_dir.join("safe.txt"), b"intact")?;

        let evil_zip = state.paths.com_mojang_backups_dir().join("evil-backup.zip");
        write_zip_entries(&evil_zip, &[("ok.txt", b"ok"), ("../escape.txt", b"bad")])?;

        sqlx::query(
            "INSERT INTO bedrock_backups (id, installation_id, label, archive_path, size_bytes, created_at)
             VALUES (?, NULL, ?, ?, 100, '2026-12-25T00:00:00Z')",
        )
        .bind("evil-backup-id")
        .bind("Evil")
        .bind(evil_zip.to_string_lossy().as_ref())
        .execute(state.db.pool())
        .await?;

        let settings = state.get_settings().await?;
        let err = mojang_data::restore_com_mojang_backup_with_live_dir(
            state.db.pool(),
            &state.paths,
            &settings,
            "evil-backup-id",
            &live_dir,
        )
        .await;

        assert!(matches!(err, Err(BedrockError::ZipSlipDetected(_))));
        assert_eq!(std::fs::read(live_dir.join("safe.txt"))?, b"intact");
        assert!(!tmp.path().join("live").join("escape.txt").exists());

        state.db.close().await;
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
            state.db.pool(),
            &state.paths,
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
                    .paths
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
            state.db.pool(),
            &state.paths,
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
            state.db.pool(),
            &state.paths,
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
            state.db.pool(),
            &state.paths,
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
            state.db.pool(),
            &state.paths,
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
            state.db.pool(),
            &state.paths,
            &settings,
            &inst_a,
            &live_dir,
            true,
        )
        .await?;
        assert!(same_backup.is_none());

        state.db.close().await;
        Ok(())
    }

    #[tokio::test]
    async fn resolve_data_folder_target_enforces_allowlist_and_blocks_traversal() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;
        let inst = state.list_installations().await?.remove(0);

        let (root_path, root_create) =
            mojang_data::resolve_data_folder_target(state.db.pool(), &state.paths, "root").await?;
        assert_eq!(root_path, state.paths.root());
        assert!(root_create);

        let (backups_path, backups_create) =
            mojang_data::resolve_data_folder_target(state.db.pool(), &state.paths, "backups")
                .await?;
        assert_eq!(backups_path, state.paths.com_mojang_backups_dir());
        assert!(backups_create);

        let (inst_path, inst_create) = mojang_data::resolve_data_folder_target(
            state.db.pool(),
            &state.paths,
            &format!("installation:{}", inst.id),
        )
        .await?;
        assert_eq!(inst_path, state.paths.installations_dir().join(&inst.directory_name));
        assert!(inst_create);

        #[cfg(windows)]
        {
            let (mojang_path, mojang_create) = mojang_data::resolve_data_folder_target(
                state.db.pool(),
                &state.paths,
                "com_mojang",
            )
            .await?;
            assert!(mojang_path.ends_with("com.mojang"));
            assert!(!mojang_create);
        }

        for invalid in [
            "",
            "downloads",
            "versions",
            "installation:",
            "installation:../etc",
            "installation:a/b",
            "C:\\Windows\\System32",
        ] {
            let err = mojang_data::resolve_data_folder_target(
                state.db.pool(),
                &state.paths,
                invalid,
            )
            .await;
            assert!(
                matches!(err, Err(BedrockError::InvalidPathOrTraversal(_))),
                "expected traversal rejection for target {invalid:?}"
            );
        }

        let missing_inst_err = mojang_data::resolve_data_folder_target(
            state.db.pool(),
            &state.paths,
            "installation:missing-id",
        )
        .await;
        assert!(matches!(missing_inst_err, Err(BedrockError::NotFound(_))));

        state.db.close().await;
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
        assert!(gdk.query_installed()?.is_none());
        assert!(matches!(
            gdk.unregister_preserving_data("Microsoft.MinecraftUWP_1.21.120.4_x64__8wekyb3d8bbwe"),
            Err(BedrockError::GdkFormatPending(_))
        ));
        assert!(matches!(
            gdk.register_loose_package(sample_dir),
            Err(BedrockError::GdkFormatPending(_))
        ));
        assert!(matches!(
            gdk.launch_app(),
            Err(BedrockError::GdkFormatPending(_))
        ));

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
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].version_name, "1.21.114.1");
        assert_eq!(parsed[0].package_format, BedrockPackageFormat::UwpAppx);
        assert_eq!(parsed[1].version_name, "1.21.120.4");
        assert_eq!(parsed[1].package_format, BedrockPackageFormat::GdkMsixvc);

        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;
        versions::upsert_version_entries(state.db.pool(), &parsed).await?;

        let uwp_row = versions::fetch_version(
            state.db.pool(),
            "aaaaaaaa-1111-2222-3333-444444444444",
        )
        .await?;
        let gdk_row = versions::fetch_version(
            state.db.pool(),
            "bbbbbbbb-1111-2222-3333-444444444444",
        )
        .await?;
        assert_eq!(uwp_row.package_format, BedrockPackageFormat::UwpAppx);
        assert_eq!(gdk_row.package_format, BedrockPackageFormat::GdkMsixvc);

        let downgrade_attempt = vec![versions::ParsedVersionEntry {
            uuid: "bbbbbbbb-1111-2222-3333-444444444444".to_string(),
            version_name: "1.21.120.4".to_string(),
            update_id: "BBBBBBBB-1111-2222-3333-444444444444".to_string(),
            revision_number: 1,
            package_format: BedrockPackageFormat::UwpAppx,
        }];
        versions::upsert_version_entries(state.db.pool(), &downgrade_attempt).await?;
        let preserved_gdk = versions::fetch_version(
            state.db.pool(),
            "bbbbbbbb-1111-2222-3333-444444444444",
        )
        .await?;
        assert_eq!(preserved_gdk.package_format, BedrockPackageFormat::GdkMsixvc);

        state.db.close().await;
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

        db::sweep_orphaned_temp_entries_with_extras(&paths, Some(&custom_dir), Some(&live_parent));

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
            state.db.pool(),
            &[versions::ParsedVersionEntry {
                uuid: uuid.to_string(),
                version_name: "1.21.55.1".to_string(),
                update_id: uuid.to_string(),
                revision_number: 1,
                package_format: BedrockPackageFormat::UwpAppx,
            }],
        )
        .await?;
        sqlx::query("UPDATE bedrock_versions SET status = 'installed' WHERE uuid = ?")
            .bind(uuid)
            .execute(state.db.pool())
            .await?;

        let sink = std::sync::Arc::new(RecordingSink::new());
        let err = state.download_and_extract_version(uuid.to_string(), sink).await;
        assert!(matches!(err, Err(BedrockError::AlreadyExists(_))));

        state.db.close().await;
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
        assert_eq!(names, vec!["v1.21.51.1", "V1.21.60.2", "1.21.90.5"]);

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
            .paths
            .installations_dir()
            .join(&inst.directory_name)
            .join("com.mojang");
        std::fs::create_dir_all(&profile_dir)?;
        std::fs::write(profile_dir.join("options.txt"), b"saved-from-deleted")?;

        let backup = mojang_data::create_com_mojang_backup_with_live_dir(
            state.db.pool(),
            &state.paths,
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
            state.db.pool(),
            &state.paths,
            &settings,
            &backup.id,
            &live_dir,
        )
        .await?;
        assert_eq!(
            std::fs::read(live_dir.join("options.txt"))?,
            b"saved-from-deleted"
        );

        state.db.close().await;
        Ok(())
    }

    #[tokio::test]
    async fn remove_version_files_honors_keep_packages_and_old_custom_dir() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;

        let keep_uuid = "11111111-aaaa-bbbb-cccc-000000000001";
        let old_custom_uuid = "22222222-aaaa-bbbb-cccc-000000000002";
        versions::upsert_version_entries(
            state.db.pool(),
            &[
                versions::ParsedVersionEntry {
                    uuid: keep_uuid.to_string(),
                    version_name: "1.21.40.1".to_string(),
                    update_id: keep_uuid.to_string(),
                    revision_number: 1,
                    package_format: BedrockPackageFormat::UwpAppx,
                },
                versions::ParsedVersionEntry {
                    uuid: old_custom_uuid.to_string(),
                    version_name: "1.21.41.1".to_string(),
                    update_id: old_custom_uuid.to_string(),
                    revision_number: 1,
                    package_format: BedrockPackageFormat::UwpAppx,
                },
            ],
        )
        .await?;

        let keep_dir = state.paths.versions_dir().join(keep_uuid);
        std::fs::create_dir_all(&keep_dir)?;
        std::fs::write(keep_dir.join("AppxManifest.xml"), b"<Package/>")?;
        let keep_appx = state.paths.downloads_dir().join(format!("{keep_uuid}.appx"));
        std::fs::write(&keep_appx, b"cached-appx")?;
        sqlx::query(
            "UPDATE bedrock_versions SET status = 'installed', install_dir = ? WHERE uuid = ?",
        )
        .bind(keep_dir.to_string_lossy().as_ref())
        .bind(keep_uuid)
        .execute(state.db.pool())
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
            .paths
            .downloads_dir()
            .join(format!("{old_custom_uuid}.appx"));
        std::fs::write(&old_appx, b"old-appx")?;
        sqlx::query(
            "UPDATE bedrock_versions SET status = 'installed', install_dir = ? WHERE uuid = ?",
        )
        .bind(old_custom_dir.to_string_lossy().as_ref())
        .bind(old_custom_uuid)
        .execute(state.db.pool())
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

        state.db.close().await;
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
            state.db.pool(),
            &[
                versions::ParsedVersionEntry {
                    uuid: valid_uuid.to_string(),
                    version_name: "1.21.60.1".to_string(),
                    update_id: valid_uuid.to_string(),
                    revision_number: 1,
                    package_format: BedrockPackageFormat::UwpAppx,
                },
                versions::ParsedVersionEntry {
                    uuid: broken_uuid.to_string(),
                    version_name: "1.21.60.2".to_string(),
                    update_id: broken_uuid.to_string(),
                    revision_number: 1,
                    package_format: BedrockPackageFormat::UwpAppx,
                },
            ],
        )
        .await?;

        let valid_dir = state.paths.versions_dir().join(valid_uuid);
        std::fs::create_dir_all(&valid_dir)?;
        std::fs::write(valid_dir.join("AppxManifest.xml"), b"<Package/>")?;
        sqlx::query(
            "UPDATE bedrock_versions SET status = 'extracting', install_dir = ? WHERE uuid = ?",
        )
        .bind(valid_dir.to_string_lossy().as_ref())
        .bind(valid_uuid)
        .execute(state.db.pool())
        .await?;
        sqlx::query("UPDATE bedrock_versions SET status = 'downloading' WHERE uuid = ?")
            .bind(broken_uuid)
            .execute(state.db.pool())
            .await?;

        state.db.close().await;

        let reopened = BedrockState::init_with_root(root).await?;
        let restored = versions::fetch_version(reopened.db.pool(), valid_uuid).await?;
        let failed = versions::fetch_version(reopened.db.pool(), broken_uuid).await?;
        assert_eq!(restored.status, BedrockVersionStatus::Installed);
        assert_eq!(failed.status, BedrockVersionStatus::Failed);

        reopened.db.close().await;
        Ok(())
    }
}
