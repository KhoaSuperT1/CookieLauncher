use crate::backend::{BedrockPackageBackend, InstalledPackageInfo};
use crate::error::{BedrockError, Result};
use crate::installations::is_reparse_point_or_symlink;
use crate::models::BedrockPackageFormat;
use crate::uwp_backend::UwpAppxBackend;
use std::path::{Path, PathBuf};

pub const GDK_TRANSITION_VERSION: [u32; 3] = [1, 21, 120];
const GDK_PENDING_MESSAGE: &str =
    "GDK .msixvc package management is scheduled for post-Phase-4 GDK adapter integration.";

pub(crate) fn gdk_pending_error() -> BedrockError {
    BedrockError::GdkFormatPending(GDK_PENDING_MESSAGE.to_string())
}

pub fn is_msixvc_hint(hint: &str) -> bool {
    let without_fragment = hint.split_once('#').map_or(hint, |(before, _)| before);
    let without_query = without_fragment
        .split_once('?')
        .map_or(without_fragment, |(before, _)| before);
    let trimmed = without_query.trim();
    let file_name = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed);
    let lower = file_name.to_ascii_lowercase();
    lower
        .strip_suffix(".msixvc")
        .is_some_and(|stem| !stem.is_empty())
}

fn parse_release_triplet(version_name: &str) -> Option<[u32; 3]> {
    let trimmed = version_name.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    if stripped.is_empty() {
        return None;
    }

    let mut out = [0_u32; 3];
    for (idx, segment) in stripped.split('.').take(3).enumerate() {
        if segment.is_empty() || !segment.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        out[idx] = segment.parse::<u32>().ok()?;
    }
    Some(out)
}

pub fn classify_package_format(
    version_name: &str,
    hint_url_or_path: Option<&str>,
) -> BedrockPackageFormat {
    if hint_url_or_path.is_some_and(is_msixvc_hint) {
        return BedrockPackageFormat::GdkMsixvc;
    }

    let Some([major, minor, patch]) = parse_release_triplet(version_name) else {
        return BedrockPackageFormat::UwpAppx;
    };

    if (major, minor, patch)
        >= (
            GDK_TRANSITION_VERSION[0],
            GDK_TRANSITION_VERSION[1],
            GDK_TRANSITION_VERSION[2],
        )
    {
        BedrockPackageFormat::GdkMsixvc
    } else {
        BedrockPackageFormat::UwpAppx
    }
}

pub fn detect_package_format_on_disk(install_dir: &Path) -> BedrockPackageFormat {
    let Ok(root_meta) = std::fs::symlink_metadata(install_dir) else {
        return BedrockPackageFormat::UwpAppx;
    };
    if is_reparse_point_or_symlink(&root_meta) || !root_meta.is_dir() {
        return BedrockPackageFormat::UwpAppx;
    }
    if is_regular_non_reparse_file(&install_dir.join("MicrosoftGame.config")) {
        return BedrockPackageFormat::GdkMsixvc;
    }
    if is_regular_non_reparse_file(&install_dir.join("AppxManifest.xml")) {
        return BedrockPackageFormat::UwpAppx;
    }
    if let Ok(entries) = std::fs::read_dir(install_dir) {
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let lower = file_name.to_string_lossy().to_ascii_lowercase();
            if lower.ends_with(".msixvc") && is_regular_non_reparse_file(&entry.path()) {
                return BedrockPackageFormat::GdkMsixvc;
            }
        }
    }
    BedrockPackageFormat::UwpAppx
}

fn is_regular_non_reparse_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .is_ok_and(|meta| !is_reparse_point_or_symlink(&meta) && meta.is_file())
}

pub fn default_gdk_data_dir() -> Result<PathBuf> {
    #[cfg(windows)]
    {
        dirs::data_dir()
            .map(|dir| dir.join("Minecraft Bedrock"))
            .ok_or_else(|| {
                BedrockError::InvalidPathOrTraversal(
                    "Failed to resolve %APPDATA% directory for Minecraft Bedrock GDK data"
                        .to_string(),
                )
            })
    }

    #[cfg(not(windows))]
    {
        Err(BedrockError::UnsupportedPlatform(
            "Minecraft Bedrock GDK data directory is only supported on Windows".to_string(),
        ))
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct GdkMsixvcBackend;

impl BedrockPackageBackend for GdkMsixvcBackend {
    fn format(&self) -> BedrockPackageFormat {
        BedrockPackageFormat::GdkMsixvc
    }

    fn query_installed(&self) -> Result<Option<InstalledPackageInfo>> {
        Ok(None)
    }

    fn supports_loose_registration(&self) -> bool {
        false
    }

    fn unregister_preserving_data(&self, _full_name: &str) -> Result<()> {
        Err(gdk_pending_error())
    }

    fn register_loose_package(&self, _install_dir: &Path) -> Result<()> {
        Err(gdk_pending_error())
    }

    fn launch_app(&self) -> Result<()> {
        Err(gdk_pending_error())
    }

    fn manifest_path(&self, install_dir: &Path) -> PathBuf {
        install_dir.join("MicrosoftGame.config")
    }
}

pub fn backend_for_format(format: BedrockPackageFormat) -> Box<dyn BedrockPackageBackend> {
    match format {
        BedrockPackageFormat::UwpAppx => Box::new(UwpAppxBackend),
        BedrockPackageFormat::GdkMsixvc => Box::new(GdkMsixvcBackend),
    }
}
