use crate::error::Result;
use crate::models::BedrockPackageFormat;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledPackageInfo {
    pub version: String,
    pub full_name: String,
    pub installed_location: Option<String>,
    pub is_development_mode: bool,
}

pub trait BedrockPackageBackend: Send + Sync {
    fn format(&self) -> BedrockPackageFormat;
    fn query_installed(&self) -> Result<Option<InstalledPackageInfo>>;
    fn supports_loose_registration(&self) -> bool;
    fn unregister_preserving_data(&self, full_name: &str) -> Result<()>;
    fn register_loose_package(&self, install_dir: &Path) -> Result<()>;
    fn launch_app(&self) -> Result<()>;

    fn manifest_path(&self, install_dir: &Path) -> PathBuf {
        install_dir.join("AppxManifest.xml")
    }
}
