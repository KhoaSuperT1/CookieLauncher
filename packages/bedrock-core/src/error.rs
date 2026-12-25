use serde::{Deserialize, Serialize};
use thiserror::Error;

pub type Result<T> = std::result::Result<T, BedrockError>;

#[derive(Debug, Error)]
pub enum BedrockError {
    #[error("Windows Developer Mode is disabled: {0}")]
    DevModeDisabled(String),
    #[error("Minecraft Bedrock is already running: {0}")]
    GameAlreadyRunning(String),
    #[error("Conflicting UWP package detected: {0}")]
    UwpPackageConflict(String),
    #[error("Missing Microsoft Store license or required UWP dependency: {0}")]
    StoreLicenseOrDependencyMissing(String),
    #[error("Invalid path or traversal rejected: {0}")]
    InvalidPathOrTraversal(String),
    #[error("Insufficient disk space: {0}")]
    InsufficientDiskSpace(String),
    #[error("Network error: {0}")]
    NetworkError(String),
    #[error("Download cancelled: {0}")]
    DownloadCancelled(String),
    #[error("Zip Slip path escape detected: {0}")]
    ZipSlipDetected(String),
    #[error("Database error: {0}")]
    DbError(String),
    #[error("WinRT deployment error: {0}")]
    WinRtError(String),
    #[error("File or directory is locked: {0}")]
    IoLocked(String),
    #[error("Unsupported platform: {0}")]
    UnsupportedPlatform(String),
    #[error("GDK .msixvc format support is pending: {0}")]
    GdkFormatPending(String),
    #[error("Version is not installed: {0}")]
    VersionNotInstalled(String),
    #[error("Data directory is missing: {0}")]
    DataDirMissing(String),
    #[error("Resource not found: {0}")]
    NotFound(String),
    #[error("Resource already exists: {0}")]
    AlreadyExists(String),
}

impl BedrockError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::DevModeDisabled(_) => "DEV_MODE_DISABLED",
            Self::GameAlreadyRunning(_) => "GAME_ALREADY_RUNNING",
            Self::UwpPackageConflict(_) => "UWP_PACKAGE_CONFLICT",
            Self::StoreLicenseOrDependencyMissing(_) => "STORE_LICENSE_OR_DEPENDENCY_MISSING",
            Self::InvalidPathOrTraversal(_) => "INVALID_PATH_OR_TRAVERSAL",
            Self::InsufficientDiskSpace(_) => "INSUFFICIENT_DISK_SPACE",
            Self::NetworkError(_) => "NETWORK_ERROR",
            Self::DownloadCancelled(_) => "DOWNLOAD_CANCELLED",
            Self::ZipSlipDetected(_) => "ZIP_SLIP_DETECTED",
            Self::DbError(_) => "DB_ERROR",
            Self::WinRtError(_) => "WINRT_ERROR",
            Self::IoLocked(_) => "IO_LOCKED",
            Self::UnsupportedPlatform(_) => "UNSUPPORTED_PLATFORM",
            Self::GdkFormatPending(_) => "GDK_FORMAT_PENDING",
            Self::VersionNotInstalled(_) => "VERSION_NOT_INSTALLED",
            Self::DataDirMissing(_) => "DATA_DIR_MISSING",
            Self::NotFound(_) => "NOT_FOUND",
            Self::AlreadyExists(_) => "ALREADY_EXISTS",
        }
    }

    pub fn recoverable(&self) -> bool {
        matches!(
            self,
            Self::DevModeDisabled(_)
                | Self::GameAlreadyRunning(_)
                | Self::UwpPackageConflict(_)
                | Self::StoreLicenseOrDependencyMissing(_)
                | Self::InsufficientDiskSpace(_)
                | Self::NetworkError(_)
                | Self::DownloadCancelled(_)
                | Self::WinRtError(_)
                | Self::IoLocked(_)
                | Self::GdkFormatPending(_)
                | Self::VersionNotInstalled(_)
                | Self::DataDirMissing(_)
                | Self::AlreadyExists(_)
        )
    }

    pub fn action_hint(&self) -> Option<&'static str> {
        match self {
            Self::DevModeDisabled(_) => Some(
                "Enable Windows Developer Mode in Settings -> System -> For developers.",
            ),
            Self::GameAlreadyRunning(_) => {
                Some("Close Minecraft Bedrock Edition before continuing.")
            }
            Self::UwpPackageConflict(_) => Some(
                "Remove the conflicting Minecraft UWP package while preserving app data and retry.",
            ),
            Self::StoreLicenseOrDependencyMissing(_) => Some(
                "Ensure Microsoft Store ownership and required UWP dependencies are installed.",
            ),
            Self::InsufficientDiskSpace(_) => {
                Some("Free up disk space on the target drive and retry.")
            }
            Self::NetworkError(_) => Some("Check your internet connection and retry."),
            Self::WinRtError(_) => Some(
                "Verify Windows App Deployment service availability and Developer Mode, then retry.",
            ),
            Self::IoLocked(_) => Some(
                "Close any application holding files open in the Bedrock data directory and retry.",
            ),
            Self::UnsupportedPlatform(_) => {
                Some("Bedrock UWP management is only supported on Windows.")
            }
            Self::GdkFormatPending(_) => {
                Some("GDK .msixvc package support is scheduled for the post-Phase-4 GDK adapter.")
            }
            Self::VersionNotInstalled(_) => {
                Some("Download the selected version from the Versions tab and retry.")
            }
            Self::DataDirMissing(_) => Some(
                "Launch Minecraft Bedrock Edition at least once to create its com.mojang folder, then retry.",
            ),
            Self::AlreadyExists(_) => {
                Some("Choose a different unique directory name or identifier and retry.")
            }
            Self::InvalidPathOrTraversal(_)
            | Self::DownloadCancelled(_)
            | Self::ZipSlipDetected(_)
            | Self::DbError(_)
            | Self::NotFound(_) => None,
        }
    }
}

impl From<sqlx::Error> for BedrockError {
    fn from(value: sqlx::Error) -> Self {
        Self::DbError(value.to_string())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BedrockErrorPayload {
    pub code: String,
    pub message: String,
    pub recoverable: bool,
    pub action_hint: Option<String>,
}

impl From<&BedrockError> for BedrockErrorPayload {
    fn from(error: &BedrockError) -> Self {
        Self {
            code: error.code().to_string(),
            message: error.to_string(),
            recoverable: error.recoverable(),
            action_hint: error.action_hint().map(str::to_string),
        }
    }
}

impl From<BedrockError> for BedrockErrorPayload {
    fn from(error: BedrockError) -> Self {
        Self::from(&error)
    }
}

pub(crate) fn is_io_locked_or_access_denied(error: &std::io::Error) -> bool {
    matches!(error.raw_os_error(), Some(32 | 33 | 5))
}
