use crate::error::{BedrockError, BedrockErrorPayload, Result};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

pub const DEFAULT_KEEP_BACKUPS_LIMIT: u32 = 5;
pub const MIN_KEEP_BACKUPS_LIMIT: u32 = 1;
pub const MAX_KEEP_BACKUPS_LIMIT: u32 = 50;
pub const DEFAULT_MAX_CONCURRENT_DOWNLOADS: u32 = 2;
pub const MIN_CONCURRENT_DOWNLOADS: u32 = 1;
pub const MAX_CONCURRENT_DOWNLOADS: u32 = 2;
pub const DEFAULT_DOWNLOAD_BUFFER_BYTES: u32 = 131_072;
pub const MIN_DOWNLOAD_BUFFER_BYTES: u32 = 65_536;
pub const MAX_DOWNLOAD_BUFFER_BYTES: u32 = 262_144;

fn deserialize_double_option<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<Option<String>>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum BedrockChannel {
    Release,
    Preview,
    Beta,
}

impl BedrockChannel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Release => "release",
            Self::Preview => "preview",
            Self::Beta => "beta",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Release => "Release",
            Self::Preview => "Preview",
            Self::Beta => "Beta",
        }
    }

    pub fn package_identity_name(self) -> &'static str {
        match self {
            Self::Preview => "Microsoft.MinecraftWindowsBeta",
            Self::Release | Self::Beta => "Microsoft.MinecraftUWP",
        }
    }

    pub fn package_family_name(self) -> &'static str {
        match self {
            Self::Preview => crate::system::MINECRAFT_PREVIEW_PFN,
            Self::Release | Self::Beta => crate::system::MINECRAFT_RELEASE_PFN,
        }
    }

    pub fn gdk_data_folder_name(self) -> &'static str {
        match self {
            Self::Preview => "Minecraft Bedrock Preview",
            Self::Release | Self::Beta => "Minecraft Bedrock",
        }
    }

    pub fn from_db_str(value: &str) -> Result<Self> {
        match value {
            "release" => Ok(Self::Release),
            "preview" => Ok(Self::Preview),
            "beta" => Ok(Self::Beta),
            other => Err(BedrockError::DbError(format!(
                "Unsupported Bedrock channel '{other}'"
            ))),
        }
    }
}

impl std::str::FromStr for BedrockChannel {
    type Err = BedrockError;

    fn from_str(value: &str) -> Result<Self> {
        Self::from_db_str(&value.trim().to_ascii_lowercase())
    }
}

impl fmt::Display for BedrockChannel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BedrockPackageFormat {
    UwpAppx,
    GdkMsixvc,
}

impl BedrockPackageFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UwpAppx => "uwp_appx",
            Self::GdkMsixvc => "gdk_msixvc",
        }
    }

    pub fn from_db_str(value: &str) -> Result<Self> {
        match value {
            "uwp_appx" => Ok(Self::UwpAppx),
            "gdk_msixvc" => Ok(Self::GdkMsixvc),
            other => Err(BedrockError::DbError(format!(
                "Unsupported Bedrock package format '{other}'"
            ))),
        }
    }
}

impl fmt::Display for BedrockPackageFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BedrockVersionStatus {
    Remote,
    Downloading,
    Extracting,
    Installed,
    Failed,
}

impl BedrockVersionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Remote => "remote",
            Self::Downloading => "downloading",
            Self::Extracting => "extracting",
            Self::Installed => "installed",
            Self::Failed => "failed",
        }
    }

    pub fn from_db_str(value: &str) -> Result<Self> {
        match value {
            "remote" => Ok(Self::Remote),
            "downloading" => Ok(Self::Downloading),
            "extracting" => Ok(Self::Extracting),
            "installed" => Ok(Self::Installed),
            "failed" => Ok(Self::Failed),
            other => Err(BedrockError::DbError(format!(
                "Unsupported Bedrock version status '{other}'"
            ))),
        }
    }
}

impl fmt::Display for BedrockVersionStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BedrockSystemStatus {
    pub windows_version: String,
    pub windows_build: u32,
    pub developer_mode_enabled: bool,
    pub uwp_package_installed: bool,
    pub installed_package_version: Option<String>,
    pub installed_package_full_name: Option<String>,
    pub bedrock_running: bool,
    pub data_root_path: String,
    pub free_disk_bytes: u64,
    pub total_ram_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uwp_query_warning: Option<String>,
    #[serde(default)]
    pub gaming_services_installed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_package_format: Option<BedrockPackageFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_display_version: Option<String>,
    #[serde(default)]
    pub preview_package_installed: bool,
    #[serde(default)]
    pub default_data_root_path: String,
    #[serde(default)]
    pub is_custom_data_root: bool,
    #[serde(default)]
    pub default_versions_dir: String,
    #[serde(default)]
    pub default_backups_dir: String,
    #[serde(default)]
    pub versions_dir_path: String,
    #[serde(default)]
    pub backups_dir_path: String,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BedrockSettings {
    pub auto_backup_before_switch: bool,
    #[serde(default = "default_true")]
    pub hide_on_launch: bool,
    pub keep_backups_limit: u32,
    pub max_concurrent_downloads: u32,
    pub download_buffer_bytes: u32,
    pub keep_downloaded_packages: bool,
    pub custom_versions_dir: Option<String>,
    #[serde(default)]
    pub custom_backups_dir: Option<String>,
    pub default_installation_id: Option<String>,
}

impl Default for BedrockSettings {
    fn default() -> Self {
        Self {
            auto_backup_before_switch: true,
            hide_on_launch: true,
            keep_backups_limit: DEFAULT_KEEP_BACKUPS_LIMIT,
            max_concurrent_downloads: DEFAULT_MAX_CONCURRENT_DOWNLOADS,
            download_buffer_bytes: DEFAULT_DOWNLOAD_BUFFER_BYTES,
            keep_downloaded_packages: false,
            custom_versions_dir: None,
            custom_backups_dir: None,
            default_installation_id: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct BedrockSettingsPatch {
    #[serde(default)]
    pub auto_backup_before_switch: Option<bool>,
    #[serde(default)]
    pub hide_on_launch: Option<bool>,
    #[serde(default)]
    pub keep_backups_limit: Option<u32>,
    #[serde(default)]
    pub max_concurrent_downloads: Option<u32>,
    #[serde(default)]
    pub download_buffer_bytes: Option<u32>,
    #[serde(default)]
    pub keep_downloaded_packages: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub custom_versions_dir: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub custom_backups_dir: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub default_installation_id: Option<Option<String>>,
}

fn default_architecture() -> String {
    "x64".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BedrockVersion {
    pub uuid: String,
    pub version_name: String,
    pub update_id: String,
    pub revision_number: i64,
    pub channel: BedrockChannel,
    pub package_format: BedrockPackageFormat,
    pub status: BedrockVersionStatus,
    pub install_dir: Option<String>,
    pub package_size_bytes: Option<i64>,
    pub installed_at: Option<String>,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_full_name: Option<String>,
    #[serde(default = "default_architecture")]
    pub architecture: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BedrockInstallation {
    pub id: String,
    pub name: String,
    pub version_uuid: String,
    pub icon: Option<String>,
    pub directory_name: String,
    pub last_played_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CreateInstallationInput {
    pub name: String,
    pub version_uuid: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub directory_name: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UpdateInstallationInput {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub version_uuid: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub icon: Option<Option<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BedrockTaskHandle {
    pub task_id: String,
    pub version_uuid: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BedrockTaskStatus {
    Completed,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BedrockDownloadPhase {
    Resolving,
    Downloading,
    Verifying,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BedrockDownloadProgressEvent {
    pub task_id: String,
    pub version_uuid: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub speed_bps: u64,
    pub phase: BedrockDownloadPhase,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BedrockExtractProgressEvent {
    pub task_id: String,
    pub version_uuid: String,
    pub processed_entries: u64,
    pub total_entries: u64,
    pub extracted_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BedrockTaskFinishedEvent {
    pub task_id: String,
    pub status: BedrockTaskStatus,
    pub error: Option<BedrockErrorPayload>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BedrockPackageStage {
    Downloading,
    Extracting,
    BackingUp,
    RemovingOld,
    Registering,
    SyncingData,
    Launching,
    Running,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BedrockPackageProgressEvent {
    pub installation_id: String,
    pub version_uuid: String,
    pub stage: BedrockPackageStage,
    pub percent: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BedrockBackup {
    pub id: String,
    pub installation_id: Option<String>,
    pub label: String,
    pub archive_path: String,
    pub size_bytes: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BedrockLaunchResult {
    pub installation_id: String,
    pub version_uuid: String,
    pub package_full_name: String,
    pub launched: bool,
    pub backup_id: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BedrockDirectoryKind {
    Root,
    Versions,
    Backups,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BedrockMigrationStage {
    Scanning,
    Copying,
    Verifying,
    UpdatingDb,
    CleaningUp,
    Completed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BedrockDirectoryMigrationPlan {
    pub kind: BedrockDirectoryKind,
    pub source_dir: String,
    pub target_dir: String,
    pub is_reset_to_default: bool,
    pub same_directory: bool,
    pub file_count: u64,
    pub total_bytes: u64,
    pub free_disk_bytes: u64,
    pub has_sufficient_space: bool,
    pub bedrock_running: bool,
    pub has_active_tasks: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BedrockDirectoryMigrationProgressEvent {
    pub kind: BedrockDirectoryKind,
    pub stage: BedrockMigrationStage,
    pub processed_files: u64,
    pub total_files: u64,
    pub copied_bytes: u64,
    pub total_bytes: u64,
    pub percent: u8,
    pub current_file: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BedrockDirectoryMigrationResult {
    pub kind: BedrockDirectoryKind,
    pub old_dir: String,
    pub new_dir: String,
    pub moved_files: u64,
    pub moved_bytes: u64,
    pub settings: BedrockSettings,
    pub cleanup_warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BedrockPackageCacheStats {
    pub file_count: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BedrockClearCacheResult {
    pub removed_files: u64,
    pub freed_bytes: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BedrockContentKind {
    World,
    ResourcePack,
    BehaviorPack,
    SkinPack,
    WorldTemplate,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BedrockImportedItem {
    pub kind: BedrockContentKind,
    pub name: String,
    pub destination_path: String,
    pub file_count: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BedrockImportResult {
    pub installation_id: String,
    pub imported: Vec<BedrockImportedItem>,
}
