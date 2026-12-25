use crate::backend::{BedrockPackageBackend, InstalledPackageInfo};
use crate::error::{BedrockError, Result};
use crate::models::BedrockPackageFormat;
use std::path::Path;
use url::Url;

pub const MINECRAFT_RELEASE_AUMID: &str = "Microsoft.MinecraftUWP_8wekyb3d8bbwe!App";

const HRESULT_DEV_MODE_DISABLED: i32 = 0x8007_3CFF_u32 as i32;
const HRESULT_DEPENDENCY_MISSING: i32 = 0x8007_3CF3_u32 as i32;
const HRESULT_PACKAGE_MISSING: i32 = 0x8007_3CF0_u32 as i32;
pub(crate) const HRESULT_INSTALL_PACKAGE_NOT_FOUND: i32 = 0x8007_3CF1_u32 as i32;
const HRESULT_REGISTRATION_FAILED: i32 = 0x8007_3CF6_u32 as i32;
const HRESULT_HIGHER_VERSION_INSTALLED: i32 = 0x8007_3D06_u32 as i32;
const HRESULT_ACCESS_DENIED: i32 = 0x8007_0005_u32 as i32;
const HRESULT_GAME_RUNNING: i32 = 0x8007_3D02_u32 as i32;
const HRESULT_CONFLICT_VERSION: i32 = 0x8007_3CFD_u32 as i32;
const HRESULT_CONFLICT_EXISTS: i32 = 0x8007_3CFB_u32 as i32;

pub fn path_to_file_uri(path: &Path) -> Result<String> {
    let raw = path.to_string_lossy();
    if raw.contains('\0') {
        return Err(BedrockError::InvalidPathOrTraversal(
            "File path must not contain null bytes".to_string(),
        ));
    }

    let normalized = if let Some(unc) = raw.strip_prefix("\\\\?\\UNC\\") {
        format!("\\\\{unc}")
    } else if let Some(stripped) = raw.strip_prefix("\\\\?\\") {
        stripped.to_string()
    } else {
        raw.into_owned()
    };

    let url = Url::from_file_path(&normalized).map_err(|()| {
        BedrockError::InvalidPathOrTraversal(format!(
            "Path '{normalized}' cannot be converted to a file URI"
        ))
    })?;
    Ok(url.into())
}

pub fn map_winrt_deployment_error(hresult: i32, error_text: &str) -> BedrockError {
    let trimmed = error_text.trim();
    let detail = if trimmed.is_empty() {
        format!("HRESULT 0x{hresult:08X}")
    } else {
        format!("HRESULT 0x{hresult:08X}: {trimmed}")
    };

    match hresult {
        HRESULT_DEV_MODE_DISABLED => BedrockError::DevModeDisabled(detail),
        HRESULT_DEPENDENCY_MISSING => BedrockError::StoreLicenseOrDependencyMissing(detail),
        HRESULT_GAME_RUNNING => BedrockError::GameAlreadyRunning(detail),
        HRESULT_CONFLICT_VERSION
        | HRESULT_CONFLICT_EXISTS
        | HRESULT_HIGHER_VERSION_INSTALLED => BedrockError::UwpPackageConflict(detail),
        HRESULT_PACKAGE_MISSING
        | HRESULT_INSTALL_PACKAGE_NOT_FOUND
        | HRESULT_REGISTRATION_FAILED
        | HRESULT_ACCESS_DENIED => BedrockError::WinRtError(detail),
        _ => BedrockError::WinRtError(detail),
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct UwpAppxBackend;

impl UwpAppxBackend {
    pub fn query_installed_packages() -> Result<Vec<InstalledPackageInfo>> {
        #[cfg(windows)]
        {
            use crate::system::{MINECRAFT_RELEASE_PFN, WinRtApartmentGuard};
            use windows::Management::Deployment::PackageManager;
            use windows_core::HSTRING;

            let _apartment = WinRtApartmentGuard::init_mta().map_err(|err| {
                BedrockError::WinRtError(format!(
                    "Failed to initialize WinRT MTA apartment: {err}"
                ))
            })?;

            let manager = PackageManager::new().map_err(|err| {
                BedrockError::WinRtError(format!("Failed to create WinRT PackageManager: {err}"))
            })?;

            let user_sid = HSTRING::new();
            let family_name = HSTRING::from(MINECRAFT_RELEASE_PFN);
            let packages = manager
                .FindPackagesByUserSecurityIdPackageFamilyName(&user_sid, &family_name)
                .map_err(|err| map_winrt_deployment_error(err.code().0, &err.message()))?;

            let mut results = Vec::new();
            for package in packages {
                let id = match package.Id() {
                    Ok(id) => id,
                    Err(err) => {
                        tracing::warn!("Skipping UWP package with unreadable PackageId: {err}");
                        continue;
                    }
                };

                let full_name = match id.FullName() {
                    Ok(name) => name.to_string(),
                    Err(err) => {
                        tracing::warn!("Skipping UWP package with unreadable FullName: {err}");
                        continue;
                    }
                };

                let version = match id.Version() {
                    Ok(v) => format!("{}.{}.{}.{}", v.Major, v.Minor, v.Build, v.Revision),
                    Err(err) => {
                        tracing::warn!("Failed to read UWP package version for '{full_name}': {err}");
                        String::new()
                    }
                };

                let is_development_mode = package.IsDevelopmentMode().unwrap_or(false);
                let installed_location = package
                    .InstalledLocation()
                    .ok()
                    .and_then(|folder| folder.Path().ok())
                    .map(|path| path.to_string());

                results.push(InstalledPackageInfo {
                    version,
                    full_name,
                    installed_location,
                    is_development_mode,
                });
            }

            Ok(results)
        }

        #[cfg(not(windows))]
        {
            Err(BedrockError::UnsupportedPlatform(
                "UWP package queries are only supported on Windows".to_string(),
            ))
        }
    }

    pub fn remove_package_preserving_data(full_name: &str) -> Result<()> {
        let trimmed = full_name.trim();
        if trimmed.is_empty() {
            return Err(BedrockError::InvalidPathOrTraversal(
                "Package full name cannot be empty".to_string(),
            ));
        }

        let lower = trimmed.to_ascii_lowercase();
        if !lower.starts_with("microsoft.minecraftuwp_") || !lower.ends_with("_8wekyb3d8bbwe") {
            return Err(BedrockError::InvalidPathOrTraversal(format!(
                "Refusing to remove non-Minecraft Release package '{trimmed}'"
            )));
        }

        #[cfg(windows)]
        {
            use crate::system::WinRtApartmentGuard;
            use windows::Management::Deployment::{PackageManager, RemovalOptions};
            use windows_core::HSTRING;

            let _apartment = WinRtApartmentGuard::init_mta().map_err(|err| {
                BedrockError::WinRtError(format!(
                    "Failed to initialize WinRT MTA apartment: {err}"
                ))
            })?;

            let manager = PackageManager::new().map_err(|err| {
                BedrockError::WinRtError(format!("Failed to create WinRT PackageManager: {err}"))
            })?;

            let op = manager
                .RemovePackageWithOptionsAsync(
                    &HSTRING::from(trimmed),
                    RemovalOptions::PreserveApplicationData,
                )
                .map_err(|err| map_winrt_deployment_error(err.code().0, &err.message()))?;

            let result = match op.get() {
                Ok(value) => value,
                Err(err) => {
                    if let Ok(partial_result) = op.GetResults() {
                        check_deployment_result(&partial_result)?;
                    }
                    if err.code().0 == HRESULT_INSTALL_PACKAGE_NOT_FOUND {
                        return Ok(());
                    }
                    return Err(map_winrt_deployment_error(err.code().0, &err.message()));
                }
            };

            match check_deployment_result(&result) {
                Err(BedrockError::WinRtError(msg))
                    if msg.contains(&format!("0x{HRESULT_INSTALL_PACKAGE_NOT_FOUND:08X}")) =>
                {
                    Ok(())
                }
                other => other,
            }
        }

        #[cfg(not(windows))]
        {
            let _ = trimmed;
            Err(BedrockError::UnsupportedPlatform(
                "UWP package removal is only supported on Windows".to_string(),
            ))
        }
    }

    pub fn register_loose_package(install_dir: &Path) -> Result<()> {
        #[cfg(windows)]
        {
            use crate::installations::is_reparse_point_or_symlink;
            use crate::system::WinRtApartmentGuard;
            use windows::Foundation::Uri;
            use windows::Management::Deployment::{DeploymentOptions, PackageManager};
            use windows_core::HSTRING;

            let dir_meta = std::fs::symlink_metadata(install_dir).map_err(|err| {
                BedrockError::VersionNotInstalled(format!(
                    "Package directory '{}' is missing or inaccessible: {err}",
                    install_dir.display()
                ))
            })?;
            if is_reparse_point_or_symlink(&dir_meta) || !dir_meta.is_dir() {
                return Err(BedrockError::InvalidPathOrTraversal(format!(
                    "Package directory '{}' must be a regular directory",
                    install_dir.display()
                )));
            }

            let manifest_path = install_dir.join("AppxManifest.xml");
            let manifest_meta = std::fs::symlink_metadata(&manifest_path).map_err(|err| {
                BedrockError::VersionNotInstalled(format!(
                    "Missing AppxManifest.xml in '{}': {err}",
                    install_dir.display()
                ))
            })?;
            if is_reparse_point_or_symlink(&manifest_meta) || !manifest_meta.is_file() {
                return Err(BedrockError::InvalidPathOrTraversal(format!(
                    "AppxManifest.xml in '{}' must be a regular file",
                    install_dir.display()
                )));
            }

            let signature_path = install_dir.join("AppxSignature.p7x");
            match std::fs::symlink_metadata(&signature_path) {
                Ok(sig_meta) => {
                    if is_reparse_point_or_symlink(&sig_meta) {
                        return Err(BedrockError::InvalidPathOrTraversal(format!(
                            "Refusing to touch symlinked or reparse AppxSignature.p7x in '{}'",
                            install_dir.display()
                        )));
                    }
                    if sig_meta.is_file() {
                        std::fs::remove_file(&signature_path).map_err(|err| {
                            if crate::error::is_io_locked_or_access_denied(&err) {
                                BedrockError::IoLocked(format!(
                                    "AppxSignature.p7x is locked in '{}': {err}",
                                    install_dir.display()
                                ))
                            } else {
                                BedrockError::InvalidPathOrTraversal(format!(
                                    "Failed to remove AppxSignature.p7x in '{}': {err}",
                                    install_dir.display()
                                ))
                            }
                        })?;
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => {
                    return Err(BedrockError::InvalidPathOrTraversal(format!(
                        "Failed to inspect AppxSignature.p7x in '{}': {err}",
                        install_dir.display()
                    )));
                }
            }

            let canonical_dir = std::fs::canonicalize(install_dir).map_err(|err| {
                BedrockError::InvalidPathOrTraversal(format!(
                    "Failed to canonicalize package directory '{}': {err}",
                    install_dir.display()
                ))
            })?;
            let canonical_manifest = std::fs::canonicalize(&manifest_path).map_err(|err| {
                BedrockError::InvalidPathOrTraversal(format!(
                    "Failed to canonicalize AppxManifest.xml in '{}': {err}",
                    install_dir.display()
                ))
            })?;
            if canonical_manifest.parent() != Some(canonical_dir.as_path()) {
                return Err(BedrockError::InvalidPathOrTraversal(format!(
                    "AppxManifest.xml escapes package directory '{}'",
                    install_dir.display()
                )));
            }

            let manifest_uri_str = path_to_file_uri(&canonical_manifest)?;
            let _apartment = WinRtApartmentGuard::init_mta().map_err(|err| {
                BedrockError::WinRtError(format!(
                    "Failed to initialize WinRT MTA apartment: {err}"
                ))
            })?;

            let manifest_uri = Uri::CreateUri(&HSTRING::from(manifest_uri_str))
                .map_err(|err| map_winrt_deployment_error(err.code().0, &err.message()))?;

            let manager = PackageManager::new().map_err(|err| {
                BedrockError::WinRtError(format!("Failed to create WinRT PackageManager: {err}"))
            })?;

            let op = manager
                .RegisterPackageAsync(&manifest_uri, None, DeploymentOptions::DevelopmentMode)
                .map_err(|err| map_winrt_deployment_error(err.code().0, &err.message()))?;

            let result = match op.get() {
                Ok(value) => value,
                Err(err) => {
                    if let Ok(partial_result) = op.GetResults() {
                        check_deployment_result(&partial_result)?;
                    }
                    return Err(map_winrt_deployment_error(err.code().0, &err.message()));
                }
            };

            check_deployment_result(&result)
        }

        #[cfg(not(windows))]
        {
            let _ = install_dir;
            Err(BedrockError::UnsupportedPlatform(
                "UWP loose package registration is only supported on Windows".to_string(),
            ))
        }
    }

    pub fn launch_uwp_release() -> Result<()> {
        #[cfg(windows)]
        {
            std::process::Command::new("explorer.exe")
                .arg(format!("shell:AppsFolder\\{MINECRAFT_RELEASE_AUMID}"))
                .spawn()
                .map_err(|err| {
                    BedrockError::WinRtError(format!(
                        "Failed to launch Minecraft Bedrock Edition: {err}"
                    ))
                })?;
            Ok(())
        }

        #[cfg(not(windows))]
        {
            Err(BedrockError::UnsupportedPlatform(
                "Launching Minecraft Bedrock UWP is only supported on Windows".to_string(),
            ))
        }
    }
}

#[cfg(windows)]
fn check_deployment_result(result: &windows::Management::Deployment::DeploymentResult) -> Result<()> {
    let error_code = result
        .ExtendedErrorCode()
        .map(|hr| hr.0)
        .unwrap_or(0);
    if error_code != 0 {
        let error_text = result
            .ErrorText()
            .map(|text| text.to_string())
            .unwrap_or_default();
        return Err(map_winrt_deployment_error(error_code, &error_text));
    }
    Ok(())
}

impl BedrockPackageBackend for UwpAppxBackend {
    fn format(&self) -> BedrockPackageFormat {
        BedrockPackageFormat::UwpAppx
    }

    fn query_installed(&self) -> Result<Option<InstalledPackageInfo>> {
        Self::query_installed_packages().map(|mut list| list.drain(..).next())
    }

    fn supports_loose_registration(&self) -> bool {
        true
    }

    fn unregister_preserving_data(&self, full_name: &str) -> Result<()> {
        Self::remove_package_preserving_data(full_name)
    }

    fn register_loose_package(&self, install_dir: &Path) -> Result<()> {
        Self::register_loose_package(install_dir)
    }

    fn launch_app(&self) -> Result<()> {
        Self::launch_uwp_release()
    }
}
