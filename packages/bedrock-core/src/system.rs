use crate::error::{BedrockError, Result};
use crate::models::{BedrockPackageFormat, BedrockSystemStatus};
use crate::paths::BedrockPaths;
use std::path::Path;
#[cfg(not(windows))]
use sysinfo::{MemoryRefreshKind, ProcessRefreshKind, RefreshKind, System};

pub const MINECRAFT_RELEASE_PFN: &str = "Microsoft.MinecraftUWP_8wekyb3d8bbwe";
pub const MINECRAFT_PREVIEW_PFN: &str = "Microsoft.MinecraftWindowsBeta_8wekyb3d8bbwe";
const MINECRAFT_PROCESS_NAME: &str = "minecraft.windows.exe";

pub async fn get_system_status(
    paths: &BedrockPaths,
    default_root: &Path,
) -> Result<BedrockSystemStatus> {
    let paths = paths.clone();
    let default_root = default_root.to_path_buf();
    tokio::task::spawn_blocking(move || collect_system_status(&paths, &default_root))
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

fn collect_system_status(paths: &BedrockPaths, default_root: &Path) -> BedrockSystemStatus {
    let os_info = query_os_and_uwp();

    static TOTAL_RAM_BYTES: std::sync::OnceLock<u64> = std::sync::OnceLock::new();

    let bedrock_running = is_bedrock_running();
    let total_ram_bytes = *TOTAL_RAM_BYTES.get_or_init(query_total_ram_bytes);
    let free_disk_bytes = find_free_disk_bytes(paths.root());
    let default_versions_dir = paths.versions_dir().to_string_lossy().into_owned();
    let default_backups_dir = paths.com_mojang_backups_dir().to_string_lossy().into_owned();
    let is_custom_data_root = crate::versions::normalize_path_for_compare(paths.root())
        != crate::versions::normalize_path_for_compare(default_root);

    BedrockSystemStatus {
        windows_version: os_info.windows_version,
        windows_build: os_info.windows_build,
        developer_mode_enabled: os_info.developer_mode_enabled,
        uwp_package_installed: os_info.uwp_package_installed,
        installed_package_version: os_info.installed_package_version,
        installed_package_full_name: os_info.installed_package_full_name,
        bedrock_running,
        data_root_path: paths.root().to_string_lossy().into_owned(),
        free_disk_bytes,
        total_ram_bytes,
        uwp_query_warning: os_info.uwp_query_warning,
        gaming_services_installed: os_info.gaming_services_installed,
        installed_package_format: os_info.installed_package_format,
        installed_display_version: os_info.installed_display_version,
        preview_package_installed: os_info.preview_package_installed,
        default_data_root_path: default_root.to_string_lossy().into_owned(),
        is_custom_data_root,
        default_versions_dir: default_versions_dir.clone(),
        default_backups_dir: default_backups_dir.clone(),
        versions_dir_path: default_versions_dir,
        backups_dir_path: default_backups_dir,
    }
}

struct OsAndPackageSnapshot {
    windows_version: String,
    windows_build: u32,
    developer_mode_enabled: bool,
    uwp_package_installed: bool,
    installed_package_version: Option<String>,
    installed_package_full_name: Option<String>,
    uwp_query_warning: Option<String>,
    gaming_services_installed: bool,
    installed_package_format: Option<BedrockPackageFormat>,
    installed_display_version: Option<String>,
    preview_package_installed: bool,
}

struct PackageProbeSnapshot {
    installed: bool,
    version: Option<String>,
    full_name: Option<String>,
    warning: Option<String>,
    gaming_services_installed: bool,
    installed_package_format: Option<BedrockPackageFormat>,
    installed_display_version: Option<String>,
    preview_package_installed: bool,
}

pub(crate) fn format_display_version(
    raw_version: &str,
    format: BedrockPackageFormat,
) -> String {
    if format == BedrockPackageFormat::GdkMsixvc {
        let mut parts = raw_version.trim().split('.');
        if let (Some(major), Some(minor), Some(build), Some(rev), None) = (
            parts.next().and_then(|s| s.parse::<u32>().ok()),
            parts.next().and_then(|s| s.parse::<u32>().ok()),
            parts.next().and_then(|s| s.parse::<u32>().ok()),
            parts.next().and_then(|s| s.parse::<u32>().ok()),
            parts.next(),
        ) && let Some(decoded) =
            crate::gdk_backend::decode_gdk_package_version(major, minor, build, rev)
        {
            return decoded;
        }
    }
    raw_version.to_string()
}

#[cfg(windows)]
struct HandleGuard(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl HandleGuard {
    fn new(handle: windows::Win32::Foundation::HANDLE) -> Option<Self> {
        (!handle.is_invalid()).then_some(Self(handle))
    }
}

#[cfg(windows)]
impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

#[cfg(windows)]
fn query_total_ram_bytes() -> u64 {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&raw mut status) }.is_ok() {
        status.ullTotalPhys
    } else {
        0
    }
}

#[cfg(not(windows))]
fn query_total_ram_bytes() -> u64 {
    let sys = System::new_with_specifics(
        RefreshKind::nothing().with_memory(MemoryRefreshKind::nothing().with_ram()),
    );
    sys.total_memory()
}

pub(crate) async fn is_bedrock_running_async() -> bool {
    tokio::task::spawn_blocking(is_bedrock_running)
        .await
        .unwrap_or(false)
}

#[cfg(windows)]
pub(crate) fn is_bedrock_running() -> bool {
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };

    let Ok(raw_snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return false;
    };
    let Some(snapshot) = HandleGuard::new(raw_snapshot) else {
        return false;
    };

    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    if unsafe { Process32FirstW(snapshot.0, &raw mut entry) }.is_err() {
        return false;
    }

    loop {
        let nul_pos = entry
            .szExeFile
            .iter()
            .position(|&ch| ch == 0)
            .unwrap_or(entry.szExeFile.len());
        let exe_name = String::from_utf16_lossy(&entry.szExeFile[..nul_pos]);
        if exe_name.eq_ignore_ascii_case(MINECRAFT_PROCESS_NAME) {
            return true;
        }
        if unsafe { Process32NextW(snapshot.0, &raw mut entry) }.is_err() {
            return false;
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn is_bedrock_running() -> bool {
    let mut sys = System::new_with_specifics(
        RefreshKind::nothing().with_processes(ProcessRefreshKind::nothing()),
    );
    is_bedrock_running_with_system(&mut sys)
}

#[cfg(not(windows))]
pub(crate) fn is_bedrock_running_with_system(sys: &mut System) -> bool {
    sys.refresh_processes_specifics(
        sysinfo::ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing(),
    );
    sys.processes()
        .values()
        .any(|proc| proc.name().eq_ignore_ascii_case(MINECRAFT_PROCESS_NAME))
}

#[cfg(windows)]
pub(crate) fn is_process_id_running(pid: u32) -> bool {
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    const STILL_ACTIVE_EXIT_CODE: u32 = 259;

    if pid == 0 {
        return false;
    }

    let Ok(raw_handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
    else {
        return false;
    };
    let Some(handle) = HandleGuard::new(raw_handle) else {
        return false;
    };

    let mut exit_code: u32 = 0;
    unsafe { GetExitCodeProcess(handle.0, &raw mut exit_code) }.is_ok()
        && exit_code == STILL_ACTIVE_EXIT_CODE
}

#[cfg(not(windows))]
pub(crate) fn is_process_id_running(_pid: u32) -> bool {
    false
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
fn query_os_and_uwp() -> OsAndPackageSnapshot {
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
    let probe = query_installed_uwp_package();

    OsAndPackageSnapshot {
        windows_version,
        windows_build,
        developer_mode_enabled,
        uwp_package_installed: probe.installed,
        installed_package_version: probe.version,
        installed_package_full_name: probe.full_name,
        uwp_query_warning: probe.warning,
        gaming_services_installed: probe.gaming_services_installed,
        installed_package_format: probe.installed_package_format,
        installed_display_version: probe.installed_display_version,
        preview_package_installed: probe.preview_package_installed,
    }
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
fn query_installed_uwp_package() -> PackageProbeSnapshot {
    use crate::backend::InstalledPackageInfo;
    use crate::gdk_backend::{GAMING_SERVICES_PFN, is_gdk_installed_package};
    use windows::Management::Deployment::PackageManager;
    use windows_core::HSTRING;

    let _apartment = match WinRtApartmentGuard::init_mta() {
        Ok(guard) => guard,
        Err(err) => {
            let warning = format!("Failed to initialize WinRT MTA apartment: {err}");
            tracing::warn!("{warning}");
            return PackageProbeSnapshot {
                installed: false,
                version: None,
                full_name: None,
                warning: Some(warning),
                gaming_services_installed: false,
                installed_package_format: None,
                installed_display_version: None,
                preview_package_installed: false,
            };
        }
    };

    let manager = match PackageManager::new() {
        Ok(manager) => manager,
        Err(err) => {
            let warning = format!("Failed to create WinRT PackageManager: {err}");
            tracing::warn!("{warning}");
            return PackageProbeSnapshot {
                installed: false,
                version: None,
                full_name: None,
                warning: Some(warning),
                gaming_services_installed: false,
                installed_package_format: None,
                installed_display_version: None,
                preview_package_installed: false,
            };
        }
    };

    let user_sid = HSTRING::new();
    let gs_family = HSTRING::from(GAMING_SERVICES_PFN);
    let gaming_services_installed = manager
        .FindPackagesByUserSecurityIdPackageFamilyName(&user_sid, &gs_family)
        .ok()
        .is_some_and(|packages| packages.into_iter().next().is_some());

    let preview_family = HSTRING::from(MINECRAFT_PREVIEW_PFN);
    let preview_package_installed = manager
        .FindPackagesByUserSecurityIdPackageFamilyName(&user_sid, &preview_family)
        .ok()
        .is_some_and(|packages| packages.into_iter().next().is_some());

    let family_name = HSTRING::from(MINECRAFT_RELEASE_PFN);
    let packages = match manager.FindPackagesByUserSecurityIdPackageFamilyName(&user_sid, &family_name) {
        Ok(packages) => packages,
        Err(err) => {
            let warning = format!("Failed to query Minecraft UWP package: {err}");
            tracing::warn!("{warning}");
            return PackageProbeSnapshot {
                installed: false,
                version: None,
                full_name: None,
                warning: Some(warning),
                gaming_services_installed,
                installed_package_format: None,
                installed_display_version: None,
                preview_package_installed,
            };
        }
    };

    let Some(package) = packages.into_iter().next() else {
        return PackageProbeSnapshot {
            installed: false,
            version: None,
            full_name: None,
            warning: None,
            gaming_services_installed,
            installed_package_format: None,
            installed_display_version: None,
            preview_package_installed,
        };
    };

    let Ok(id) = package.Id() else {
        let warning = "Minecraft UWP package found but PackageId could not be read".to_string();
        tracing::warn!("{warning}");
        return PackageProbeSnapshot {
            installed: true,
            version: None,
            full_name: None,
            warning: Some(warning),
            gaming_services_installed,
            installed_package_format: Some(BedrockPackageFormat::UwpAppx),
            installed_display_version: None,
            preview_package_installed,
        };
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

    let installed_location = package
        .InstalledLocation()
        .ok()
        .and_then(|folder| folder.Path().ok())
        .map(|path| path.to_string());
    let is_development_mode = package.IsDevelopmentMode().unwrap_or(false);

    let info = InstalledPackageInfo {
        version: version.clone().unwrap_or_default(),
        full_name: full_name.clone().unwrap_or_default(),
        installed_location,
        is_development_mode,
    };
    let installed_package_format = if is_gdk_installed_package(&info) {
        BedrockPackageFormat::GdkMsixvc
    } else {
        BedrockPackageFormat::UwpAppx
    };
    let installed_display_version = version
        .as_deref()
        .map(|raw| format_display_version(raw, installed_package_format));

    let warning = (!warnings.is_empty()).then(|| warnings.join("; "));
    PackageProbeSnapshot {
        installed: true,
        version,
        full_name,
        warning,
        gaming_services_installed,
        installed_package_format: Some(installed_package_format),
        installed_display_version,
        preview_package_installed,
    }
}

#[cfg(not(windows))]
fn query_os_and_uwp() -> OsAndPackageSnapshot {
    OsAndPackageSnapshot {
        windows_version: std::env::consts::OS.to_string(),
        windows_build: 0,
        developer_mode_enabled: false,
        uwp_package_installed: false,
        installed_package_version: None,
        installed_package_full_name: None,
        uwp_query_warning: None,
        gaming_services_installed: false,
        installed_package_format: None,
        installed_display_version: None,
        preview_package_installed: false,
    }
}

pub(crate) fn detect_installed_package_format_best_effort() -> Option<BedrockPackageFormat> {
    #[cfg(windows)]
    {
        query_installed_uwp_package().installed_package_format
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(windows)]
pub(crate) fn find_free_disk_bytes_opt(target_path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    use windows_core::PCWSTR;

    let probe = target_path.ancestors().find(|ancestor| {
        std::fs::metadata(crate::paths::to_windows_long_path(ancestor)).is_ok()
    })?;
    let long_probe = crate::paths::to_windows_long_path(probe);
    let wide: Vec<u16> = long_probe
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut free_bytes_available: u64 = 0;
    unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR::from_raw(wide.as_ptr()),
            Some(&raw mut free_bytes_available),
            None,
            None,
        )
    }
    .ok()?;
    Some(free_bytes_available)
}

#[cfg(not(windows))]
pub(crate) fn find_free_disk_bytes_opt(target_path: &Path) -> Option<u64> {
    use sysinfo::Disks;

    let probe = target_path.ancestors().find(|ancestor| ancestor.exists())?;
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
}

pub(crate) fn find_free_disk_bytes(target_path: &Path) -> u64 {
    find_free_disk_bytes_opt(target_path).unwrap_or(0)
}

#[cfg(not(windows))]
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

#[cfg(not(windows))]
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

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn is_process_id_running_detects_current_process() {
        assert!(is_process_id_running(std::process::id()));
        assert!(!is_process_id_running(0));
    }
}
