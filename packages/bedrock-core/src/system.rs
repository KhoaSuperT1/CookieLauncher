use crate::error::{BedrockError, Result};
use crate::models::BedrockSystemStatus;
use crate::paths::BedrockPaths;
use std::path::Path;
use sysinfo::{Disks, MemoryRefreshKind, ProcessRefreshKind, RefreshKind, System};

pub const MINECRAFT_RELEASE_PFN: &str = "Microsoft.MinecraftUWP_8wekyb3d8bbwe";
const MINECRAFT_PROCESS_NAME: &str = "minecraft.windows.exe";

pub async fn get_system_status(paths: &BedrockPaths) -> Result<BedrockSystemStatus> {
    let paths = paths.clone();
    tokio::task::spawn_blocking(move || collect_system_status(&paths))
        .await
        .map_err(|err| BedrockError::WinRtError(format!("System status task failed: {err}")))
}

pub fn open_developer_settings() -> Result<()> {
    #[cfg(windows)]
    {
        if let Err(primary_err) = open::that_detached("ms-settings:developers") {
            tracing::warn!(
                "Primary developer settings launch failed ({primary_err}); trying explorer.exe fallback"
            );
            std::process::Command::new("explorer.exe")
                .arg("ms-settings:developers")
                .spawn()
                .map_err(|fallback_err| {
                    BedrockError::WinRtError(format!(
                        "Failed to open Windows Developer Settings: {fallback_err}"
                    ))
                })?;
        }
        Ok(())
    }

    #[cfg(not(windows))]
    {
        Err(BedrockError::UnsupportedPlatform(
            "Windows Developer Settings are only available on Windows".to_string(),
        ))
    }
}

fn collect_system_status(paths: &BedrockPaths) -> BedrockSystemStatus {
    let (
        windows_version,
        windows_build,
        developer_mode_enabled,
        uwp_package_installed,
        installed_package_version,
        installed_package_full_name,
        uwp_query_warning,
    ) = query_os_and_uwp();

    static TOTAL_RAM_BYTES: std::sync::OnceLock<u64> = std::sync::OnceLock::new();

    let bedrock_running = is_bedrock_running();
    let total_ram_bytes = *TOTAL_RAM_BYTES.get_or_init(|| {
        let sys = System::new_with_specifics(
            RefreshKind::nothing().with_memory(MemoryRefreshKind::nothing().with_ram()),
        );
        sys.total_memory()
    });
    let free_disk_bytes = find_free_disk_bytes(paths.root());

    BedrockSystemStatus {
        windows_version,
        windows_build,
        developer_mode_enabled,
        uwp_package_installed,
        installed_package_version,
        installed_package_full_name,
        bedrock_running,
        data_root_path: paths.root().to_string_lossy().into_owned(),
        free_disk_bytes,
        total_ram_bytes,
        uwp_query_warning,
    }
}

pub(crate) fn is_bedrock_running() -> bool {
    let sys = System::new_with_specifics(
        RefreshKind::nothing().with_processes(ProcessRefreshKind::nothing()),
    );
    sys.processes()
        .values()
        .any(|proc| proc.name().eq_ignore_ascii_case(MINECRAFT_PROCESS_NAME))
}

#[cfg(windows)]
pub(crate) fn is_developer_mode_enabled() -> bool {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;

    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\AppModelUnlock")
        .ok()
        .and_then(|key| {
            key.get_value::<u32, _>("AllowDevelopmentWithoutDevLicense")
                .ok()
        })
        .is_some_and(|value| value == 1)
}

#[cfg(not(windows))]
pub(crate) fn is_developer_mode_enabled() -> bool {
    false
}

#[cfg(windows)]
fn query_os_and_uwp() -> (
    String,
    u32,
    bool,
    bool,
    Option<String>,
    Option<String>,
    Option<String>,
) {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;

    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let (windows_version, windows_build) =
        match hklm.open_subkey("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion") {
            Ok(key) => {
                let version = key
                    .get_value::<String, _>("DisplayVersion")
                    .or_else(|_| key.get_value::<String, _>("ProductName"))
                    .unwrap_or_else(|_| "Windows".to_string());
                let build = key
                    .get_value::<String, _>("CurrentBuildNumber")
                    .ok()
                    .and_then(|raw| raw.trim().parse::<u32>().ok())
                    .unwrap_or(0);
                (version, build)
            }
            Err(err) => {
                tracing::warn!("Failed to read Windows version registry key: {err}");
                ("Windows".to_string(), 0)
            }
        };

    let developer_mode_enabled = is_developer_mode_enabled();

    let (uwp_installed, pkg_version, pkg_full_name, uwp_query_warning) =
        query_installed_uwp_package();

    (
        windows_version,
        windows_build,
        developer_mode_enabled,
        uwp_installed,
        pkg_version,
        pkg_full_name,
        uwp_query_warning,
    )
}

#[cfg(windows)]
pub(crate) struct WinRtApartmentGuard {
    should_uninitialize: bool,
}

#[cfg(windows)]
impl WinRtApartmentGuard {
    pub(crate) fn init_mta() -> std::result::Result<Self, windows_core::Error> {
        use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
        use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};

        match unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
            Ok(()) => Ok(Self {
                should_uninitialize: true,
            }),
            Err(err) if err.code() == RPC_E_CHANGED_MODE => Ok(Self {
                should_uninitialize: false,
            }),
            Err(err) => Err(err),
        }
    }
}

#[cfg(windows)]
impl Drop for WinRtApartmentGuard {
    fn drop(&mut self) {
        if self.should_uninitialize {
            unsafe {
                windows::Win32::System::WinRT::RoUninitialize();
            }
        }
    }
}

#[cfg(windows)]
fn query_installed_uwp_package() -> (bool, Option<String>, Option<String>, Option<String>) {
    use windows::Management::Deployment::PackageManager;
    use windows_core::HSTRING;

    let _apartment = match WinRtApartmentGuard::init_mta() {
        Ok(guard) => guard,
        Err(err) => {
            let warning = format!("Failed to initialize WinRT MTA apartment: {err}");
            tracing::warn!("{warning}");
            return (false, None, None, Some(warning));
        }
    };

    let manager = match PackageManager::new() {
        Ok(manager) => manager,
        Err(err) => {
            let warning = format!("Failed to create WinRT PackageManager: {err}");
            tracing::warn!("{warning}");
            return (false, None, None, Some(warning));
        }
    };

    let user_sid = HSTRING::new();
    let family_name = HSTRING::from(MINECRAFT_RELEASE_PFN);
    let packages = match manager.FindPackagesByUserSecurityIdPackageFamilyName(&user_sid, &family_name) {
        Ok(packages) => packages,
        Err(err) => {
            let warning = format!("Failed to query Minecraft UWP package: {err}");
            tracing::warn!("{warning}");
            return (false, None, None, Some(warning));
        }
    };

    let Some(package) = packages.into_iter().next() else {
        return (false, None, None, None);
    };

    let Ok(id) = package.Id() else {
        let warning = "Minecraft UWP package found but PackageId could not be read".to_string();
        tracing::warn!("{warning}");
        return (true, None, None, Some(warning));
    };

    let mut warnings = Vec::new();
    let version = match id.Version() {
        Ok(v) => Some(format!("{}.{}.{}.{}", v.Major, v.Minor, v.Build, v.Revision)),
        Err(err) => {
            let warning = format!("Failed to read Minecraft UWP package version: {err}");
            tracing::warn!("{warning}");
            warnings.push(warning);
            None
        }
    };

    let full_name = match id.FullName() {
        Ok(name) => Some(name.to_string()),
        Err(err) => {
            let warning = format!("Failed to read Minecraft UWP package full name: {err}");
            tracing::warn!("{warning}");
            warnings.push(warning);
            None
        }
    };

    let warning = (!warnings.is_empty()).then(|| warnings.join("; "));
    (true, version, full_name, warning)
}

#[cfg(not(windows))]
fn query_os_and_uwp() -> (
    String,
    u32,
    bool,
    bool,
    Option<String>,
    Option<String>,
    Option<String>,
) {
    (
        std::env::consts::OS.to_string(),
        0,
        false,
        false,
        None,
        None,
        None,
    )
}

pub(crate) fn find_free_disk_bytes(target_path: &Path) -> u64 {
    let probe = target_path
        .ancestors()
        .find(|ancestor| ancestor.exists())
        .unwrap_or(target_path);

    let normalized_probe = normalize_for_mount_match(probe);
    let disks = Disks::new_with_refreshed_list();

    disks
        .list()
        .iter()
        .filter_map(|disk| {
            let mount = normalize_for_mount_match(disk.mount_point());
            mount_matches_prefix(&normalized_probe, &mount)
                .then_some((mount.len(), disk.available_space()))
        })
        .max_by_key(|(prefix_len, _)| *prefix_len)
        .map(|(_, available)| available)
        .unwrap_or(0)
}

fn normalize_for_mount_match(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let normalized = if let Some(unc) = raw.strip_prefix("\\\\?\\UNC\\") {
        format!("\\\\{unc}")
    } else if let Some(stripped) = raw.strip_prefix("\\\\?\\") {
        stripped.to_string()
    } else {
        raw.into_owned()
    };
    #[cfg(windows)]
    {
        normalized.replace('/', "\\").to_lowercase()
    }
    #[cfg(not(windows))]
    {
        normalized
    }
}

fn mount_matches_prefix(target: &str, mount: &str) -> bool {
    if mount.is_empty() {
        return false;
    }
    if target == mount {
        return true;
    }
    if !target.starts_with(mount) {
        return false;
    }
    if mount.ends_with('\\') || mount.ends_with('/') {
        return true;
    }
    target[mount.len()..]
        .chars()
        .next()
        .is_some_and(|ch| ch == '\\' || ch == '/')
}
