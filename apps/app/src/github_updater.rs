use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;
use tauri::Manager;
use tauri_plugin_http::reqwest::{self, StatusCode};
use tokio_util::sync::CancellationToken;
use url::Url;
use uuid::Uuid;

const GITHUB_REPO_OWNER: &str = "KhoaSuperT1";
const GITHUB_REPO_NAME: &str = "CookieLauncher";
const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/KhoaSuperT1/CookieLauncher/releases/latest";
const ALLOWED_GITHUB_HOSTS: &[&str] = &[
    "api.github.com",
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "github-releases.githubusercontent.com",
];
const UPDATER_STATE_FILENAME: &str = "github-updater-state.json";
const MAX_RELEASE_ASSET_BYTES: u64 = 512 * 1024 * 1024;
const MAX_RELEASE_JSON_BYTES: usize = 2 * 1024 * 1024;
#[cfg(windows)]
const MAX_CHECKSUM_BYTES: usize = 64 * 1024;
const CHECK_TIMEOUT_SECS: u64 = 15;
const DOWNLOAD_CONNECT_TIMEOUT_SECS: u64 = 15;
const DOWNLOAD_READ_TIMEOUT_SECS: u64 = 60;
const MAX_REDIRECTS: usize = 8;
#[cfg(windows)]
const PROGRESS_EVENT_NAME: &str = "github-update://progress";
#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
pub(crate) const WAIT_PID_ENV_VAR: &str = "COOKIELAUNCHER_WAIT_PID";

#[cfg(windows)]
fn wait_for_pid(pid: u32, timeout_ms: u32) -> bool {
    use windows::Win32::{
        Foundation::{CloseHandle, WAIT_OBJECT_0},
        System::Threading::{
            OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
        },
    };

    if pid == 0 || pid == std::process::id() {
        return false;
    }

    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else {
            return false;
        };
        let wait_result = WaitForSingleObject(handle, timeout_ms);
        let _ = CloseHandle(handle);
        wait_result == WAIT_OBJECT_0
    }
}

#[cfg(windows)]
pub(crate) fn wait_for_previous_process_if_needed() {
    let Ok(raw_pid) = std::env::var(WAIT_PID_ENV_VAR) else {
        return;
    };
    let Ok(pid) = raw_pid.trim().parse::<u32>() else {
        return;
    };
    let _ = wait_for_pid(pid, 30_000);
}

#[cfg(not(windows))]
pub(crate) fn wait_for_previous_process_if_needed() {}

#[cfg(windows)]
const UPDATE_SPACE_HEADROOM_BYTES: u64 = 64 * 1024 * 1024;
const RENAME_RETRY_ATTEMPTS: usize = 8;
const RENAME_RETRY_DELAY_MS: u64 = 150;
const CLEANUP_RETRY_ATTEMPTS: usize = 3;
const CLEANUP_RETRY_DELAY_MS: u64 = 200;

fn is_retryable_rename_error(err: &std::io::Error) -> bool {
    err.kind() == std::io::ErrorKind::PermissionDenied
        || matches!(err.raw_os_error(), Some(5 | 32))
}

fn rename_with_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut last_err = None;
    for attempt in 0..RENAME_RETRY_ATTEMPTS {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(err)
                if is_retryable_rename_error(&err)
                    && attempt + 1 < RENAME_RETRY_ATTEMPTS =>
            {
                last_err = Some(err);
                std::thread::sleep(Duration::from_millis(RENAME_RETRY_DELAY_MS));
            }
            Err(err) => return Err(err),
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::other("rename failed")))
}

#[cfg(windows)]
fn check_free_disk_space(dir: &Path, required_bytes: u64) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    use windows_core::PCWSTR;

    let wide: Vec<u16> = dir
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut available: u64 = 0;
    let mut total: u64 = 0;
    let mut total_free: u64 = 0;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR::from_raw(wide.as_ptr()),
            Some(&raw mut available),
            Some(&raw mut total),
            Some(&raw mut total_free),
        )
    };
    if ok.is_err() {
        return Ok(());
    }
    if available < required_bytes {
        return Err(format!(
            "Insufficient free disk space to apply update: need at least {required_bytes} bytes, found {available} bytes."
        ));
    }
    Ok(())
}

pub(crate) fn swap_executable_files(
    target_exe: &Path,
    staged_exe: &Path,
    backup_exe: &Path,
) -> Result<(), String> {
    rename_with_retry(target_exe, backup_exe)
        .map_err(|err| format!("Failed to move current executable to backup: {err}"))?;
    if let Err(err) = rename_with_retry(staged_exe, target_exe) {
        let _ = rename_with_retry(backup_exe, target_exe);
        return Err(format!("Failed to move staged executable into place: {err}"));
    }
    Ok(())
}

pub(crate) fn apply_portable_update_with_spawner(
    target_exe: &Path,
    staged_exe: &Path,
    backup_exe: &Path,
    current_pid: &str,
    spawn_fn: impl FnOnce(&Path, &str) -> std::io::Result<()>,
) -> Result<(), String> {
    swap_executable_files(target_exe, staged_exe, backup_exe)?;
    if let Err(err) = spawn_fn(target_exe, current_pid) {
        let _ = rename_with_retry(target_exe, staged_exe);
        let _ = rename_with_retry(backup_exe, target_exe);
        return Err(format!("Failed to launch updated executable: {err}"));
    }
    Ok(())
}

#[derive(Default)]
pub struct GithubUpdaterManager {
    in_progress: AtomicBool,
    cancel_token: Mutex<Option<CancellationToken>>,
    verified_update: Mutex<Option<GithubUpdateInfo>>,
    http_client: OnceLock<reqwest::Client>,
}

struct UpdateGuard<'a> {
    manager: &'a GithubUpdaterManager,
}

impl Drop for UpdateGuard<'_> {
    fn drop(&mut self) {
        let mut slot = self
            .manager
            .cancel_token
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *slot = None;
        self.manager.in_progress.store(false, Ordering::Release);
    }
}

impl GithubUpdaterManager {
    fn try_begin(&self) -> Result<(CancellationToken, UpdateGuard<'_>), String> {
        if self
            .in_progress
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err("An update is already in progress.".to_string());
        }
        let token = CancellationToken::new();
        let mut slot = self
            .cancel_token
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *slot = Some(token.clone());
        Ok((token, UpdateGuard { manager: self }))
    }

    fn cancel(&self) {
        let slot = self
            .cancel_token
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(token) = slot.as_ref() {
            token.cancel();
        }
    }

    fn set_verified_update(&self, info: Option<GithubUpdateInfo>) {
        let mut slot = self
            .verified_update
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *slot = info;
    }

    fn get_verified_update(&self, version: &str) -> Option<GithubUpdateInfo> {
        let slot = self
            .verified_update
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        slot.as_ref()
            .filter(|info| info.latest_version == version)
            .cloned()
    }

    fn client(&self, user_agent: &str) -> Result<&reqwest::Client, String> {
        if let Some(client) = self.http_client.get() {
            return Ok(client);
        }
        let built = build_github_client(DOWNLOAD_READ_TIMEOUT_SECS, user_agent)?;
        Ok(self.http_client.get_or_init(|| built))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GithubUpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub tag_name: String,
    pub release_name: String,
    pub release_notes: String,
    pub release_url: String,
    pub published_at: Option<String>,
    pub asset_name: String,
    pub asset_size: u64,
    pub download_url: String,
    pub checksum_url: Option<String>,
    #[serde(default)]
    pub expected_sha256: Option<String>,
    pub is_installer: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GithubUpdateCheckResult {
    pub update_available: bool,
    pub skipped: bool,
    pub skipped_version: Option<String>,
    pub current_version: String,
    pub update: Option<GithubUpdateInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GithubUpdateProgressEvent {
    pub stage: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: u8,
    pub speed_bps: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct GithubRelease {
    pub(crate) tag_name: String,
    #[serde(default)]
    pub(crate) name: Option<String>,
    #[serde(default)]
    pub(crate) body: Option<String>,
    #[serde(default)]
    pub(crate) html_url: Option<String>,
    #[serde(default)]
    pub(crate) published_at: Option<String>,
    #[serde(default)]
    pub(crate) draft: bool,
    #[serde(default)]
    pub(crate) prerelease: bool,
    #[serde(default)]
    pub(crate) assets: Vec<GithubReleaseAsset>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub(crate) struct GithubReleaseAsset {
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) size: u64,
    #[serde(default)]
    pub(crate) digest: Option<String>,
    pub(crate) browser_download_url: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct GithubUpdaterState {
    skipped_version: Option<String>,
}

#[cfg(windows)]
struct FileCleanupGuard {
    paths: Vec<std::path::PathBuf>,
    armed: bool,
}

#[cfg(windows)]
impl FileCleanupGuard {
    fn new(paths: Vec<std::path::PathBuf>) -> Self {
        Self { paths, armed: true }
    }
}

#[cfg(windows)]
impl Drop for FileCleanupGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        for path in &self.paths {
            let _ = fs::remove_file(path);
        }
    }
}

fn parse_numeric_part(part: &str) -> Option<u64> {
    if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    part.parse::<u64>().ok()
}

pub(crate) fn normalize_version(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let without_v = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    parse_semver(without_v)?;
    Some(without_v.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PrereleaseIdent {
    Numeric(u64),
    AlphaNumeric(String),
}

impl PartialOrd for PrereleaseIdent {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for PrereleaseIdent {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        match (self, other) {
            (Self::Numeric(a), Self::Numeric(b)) => a.cmp(b),
            (Self::Numeric(_), Self::AlphaNumeric(_)) => Ordering::Less,
            (Self::AlphaNumeric(_), Self::Numeric(_)) => Ordering::Greater,
            (Self::AlphaNumeric(a), Self::AlphaNumeric(b)) => a.cmp(b),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SemVer {
    pub(crate) major: u64,
    pub(crate) minor: u64,
    pub(crate) patch: u64,
    pub(crate) prerelease: Vec<PrereleaseIdent>,
}

pub(crate) fn parse_semver(raw: &str) -> Option<SemVer> {
    let trimmed = raw.trim();
    let without_v = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    if without_v.is_empty() {
        return None;
    }
    let without_build = match without_v.split_once('+') {
        Some((prefix, build)) => {
            if build.is_empty()
                || !build
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
            {
                return None;
            }
            prefix
        }
        None => without_v,
    };
    let (core, prerelease) = match without_build.split_once('-') {
        Some((core_part, pre)) => {
            if pre.is_empty() {
                return None;
            }
            let mut idents = Vec::new();
            for ident in pre.split('.') {
                if ident.is_empty()
                    || !ident
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                {
                    return None;
                }
                if ident.bytes().all(|byte| byte.is_ascii_digit()) {
                    idents.push(PrereleaseIdent::Numeric(ident.parse::<u64>().ok()?));
                } else {
                    idents.push(PrereleaseIdent::AlphaNumeric(ident.to_string()));
                }
            }
            (core_part, idents)
        }
        None => (without_build, Vec::new()),
    };
    let mut parts = core.split('.');
    let major = parse_numeric_part(parts.next()?)?;
    let minor = match parts.next() {
        Some(part) => parse_numeric_part(part)?,
        None => 0,
    };
    let patch = match parts.next() {
        Some(part) => parse_numeric_part(part)?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    Some(SemVer {
        major,
        minor,
        patch,
        prerelease,
    })
}

fn is_hotfix_prerelease(prerelease: &[PrereleaseIdent]) -> bool {
    matches!(
        prerelease.first(),
        Some(PrereleaseIdent::AlphaNumeric(ident))
            if ident.to_ascii_lowercase().starts_with("hotfix")
    )
}

fn suffix_rank(prerelease: &[PrereleaseIdent]) -> u8 {
    if prerelease.is_empty() {
        1
    } else if is_hotfix_prerelease(prerelease) {
        2
    } else {
        0
    }
}

pub(crate) fn is_newer_version(current: &str, latest: &str) -> bool {
    let Some(cur) = parse_semver(current) else {
        return false;
    };
    let Some(lat) = parse_semver(latest) else {
        return false;
    };
    let cur_rank = suffix_rank(&cur.prerelease);
    let lat_rank = suffix_rank(&lat.prerelease);
    if cur_rank >= 1 && lat_rank == 0 {
        return false;
    }
    let cur_core = (cur.major, cur.minor, cur.patch);
    let lat_core = (lat.major, lat.minor, lat.patch);
    if lat_core != cur_core {
        return lat_core > cur_core;
    }
    (lat_rank, &lat.prerelease) > (cur_rank, &cur.prerelease)
}

pub(crate) fn is_same_version(a: &str, b: &str) -> bool {
    match (parse_semver(a), parse_semver(b)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

pub(crate) fn validate_repo_release_url(raw: &str) -> Result<Url, String> {
    let trimmed = raw.trim();
    if let Some(after_scheme) = trimmed
        .strip_prefix("https://")
        .or_else(|| {
            trimmed
                .get(..8)
                .filter(|s| s.eq_ignore_ascii_case("https://"))
                .and_then(|_| trimmed.get(8..))
        })
    {
        let path_and_rest = after_scheme
            .split_once('/')
            .map(|(_, rest)| rest)
            .unwrap_or("");
        let raw_path = path_and_rest.split(['?', '#']).next().unwrap_or("");
        if raw_path.contains('\\')
            || raw_path.split('/').any(|seg| seg == "." || seg == "..")
        {
            return Err("Update URL contains invalid path segments.".to_string());
        }
    }
    let parsed = Url::parse(trimmed)
        .map_err(|err| format!("Invalid update URL: {err}"))?;
    if parsed.scheme() != "https" {
        return Err("Update URL must use HTTPS.".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Update URL must not contain credentials.".to_string());
    }
    if parsed.port().is_some() {
        return Err("Update URL must use the default HTTPS port.".to_string());
    }
    let Some(host) = parsed.host_str() else {
        return Err("Update URL is missing a host.".to_string());
    };
    if !host.eq_ignore_ascii_case("github.com") {
        return Err(format!("Disallowed update release host: {host}"));
    }
    let path = parsed.path();
    if path.contains('\\') {
        return Err("Update URL must not contain backslashes.".to_string());
    }
    let lower_path = path.to_ascii_lowercase();
    if lower_path.contains("%2e")
        || lower_path.contains("%5c")
        || lower_path.contains("%2f")
    {
        return Err("Update URL contains encoded path separators.".to_string());
    }
    const PREFIX: &str = "/khoasupert1/cookielauncher/releases/download/";
    let Some(rest) = lower_path.strip_prefix(PREFIX) else {
        return Err(
            "Update URL does not match the CookieLauncher releases path.".to_string(),
        );
    };
    let segments: Vec<&str> = rest.split('/').collect();
    if segments.len() != 2
        || segments
            .iter()
            .any(|seg| seg.is_empty() || *seg == "." || *seg == "..")
    {
        return Err(
            "Update URL must reference a release tag and asset name.".to_string(),
        );
    }
    Ok(parsed)
}

pub(crate) fn validate_github_https_url(raw: &str) -> Result<Url, String> {
    let parsed = Url::parse(raw.trim())
        .map_err(|err| format!("Invalid update URL: {err}"))?;
    if parsed.scheme() != "https" {
        return Err("Update URL must use HTTPS.".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Update URL must not contain credentials.".to_string());
    }
    if parsed.port().is_some() {
        return Err("Update URL must use the default HTTPS port.".to_string());
    }
    let Some(host) = parsed.host_str() else {
        return Err("Update URL is missing a host.".to_string());
    };
    let lower_host = host.to_ascii_lowercase();
    if !ALLOWED_GITHUB_HOSTS.contains(&lower_host.as_str()) {
        return Err(format!("Disallowed update host: {lower_host}"));
    }
    Ok(parsed)
}

fn has_x64_token(lower_name: &str) -> bool {
    lower_name.contains("x86_64")
        || lower_name.contains("x64")
        || lower_name.contains("amd64")
        || lower_name.contains("win64")
}

fn has_arm64_token(lower_name: &str) -> bool {
    lower_name.contains("arm64") || lower_name.contains("aarch64")
}

pub(crate) fn select_windows_asset(
    assets: &[GithubReleaseAsset],
    current_arch: &str,
    prefer_installer: bool,
) -> Option<(GithubReleaseAsset, bool)> {
    let is_arm64 = matches!(current_arch, "aarch64" | "arm64");
    let is_x64 = matches!(current_arch, "x86_64" | "x64" | "amd64");
    if !is_arm64 && !is_x64 {
        return None;
    }

    let mut best: Option<((u8, u8), GithubReleaseAsset, bool)> = None;
    for asset in assets {
        let lower = asset.name.to_ascii_lowercase();
        if !lower.ends_with(".exe") {
            continue;
        }
        if validate_repo_release_url(&asset.browser_download_url).is_err() {
            continue;
        }
        let mentions_x64 = has_x64_token(&lower);
        let mentions_arm64 = has_arm64_token(&lower);
        if (is_x64 && mentions_arm64) || (is_arm64 && mentions_x64) {
            continue;
        }
        let explicit_arch = (is_x64 && mentions_x64) || (is_arm64 && mentions_arm64);
        let is_installer = lower.contains("setup") || lower.contains("installer");
        let score = (u8::from(is_installer == prefer_installer), u8::from(explicit_arch));
        if best.as_ref().is_none_or(|(best_score, _, _)| score > *best_score) {
            best = Some((score, asset.clone(), is_installer));
        }
    }

    best.map(|(_, asset, is_installer)| (asset, is_installer))
}

pub(crate) fn find_checksum_asset_url(
    assets: &[GithubReleaseAsset],
    selected_asset_name: &str,
) -> Option<(String, bool)> {
    let target_lower = selected_asset_name.to_ascii_lowercase();
    let exact_sha256 = format!("{target_lower}.sha256");
    let exact_sha256sum = format!("{target_lower}.sha256sum");

    let mut best: Option<(u8, String, bool)> = None;
    for asset in assets {
        let lower = asset.name.to_ascii_lowercase();
        let (priority, allow_bare_hash) =
            if lower == exact_sha256 || lower == exact_sha256sum {
                (2, true)
            } else if lower.starts_with("sha256sums") || lower.starts_with("checksums") {
                (1, false)
            } else {
                continue;
            };

        let Ok(validated) = validate_repo_release_url(&asset.browser_download_url) else {
            continue;
        };
        if best
            .as_ref()
            .is_none_or(|(best_priority, _, _)| priority > *best_priority)
        {
            best = Some((priority, validated.to_string(), allow_bare_hash));
        }
    }

    best.map(|(_, url, allow_bare_hash)| (url, allow_bare_hash))
}

#[cfg(windows)]
fn is_exact_checksum_url_for_asset(checksum_url: &Url, asset_name: &str) -> bool {
    let target_lower = asset_name.to_ascii_lowercase();
    let Some(file_name) = checksum_url
        .path_segments()
        .and_then(|mut segments| segments.next_back())
    else {
        return false;
    };
    let decoded = urlencoding::decode(file_name);
    let lower = decoded
        .as_deref()
        .unwrap_or(file_name)
        .to_ascii_lowercase();
    lower == format!("{target_lower}.sha256")
        || lower == format!("{target_lower}.sha256sum")
}

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(crate) fn parse_github_asset_digest(digest: Option<&str>) -> Option<String> {
    let raw = digest?.trim();
    let hex = raw.get(7..).filter(|_| {
        raw.get(..7)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("sha256:"))
    })?;
    is_sha256_hex(hex).then(|| hex.to_ascii_lowercase())
}

pub(crate) fn verify_update_sha256(
    actual_sha256: &str,
    api_digest: Option<&str>,
    checksum_file_sha256: Option<&str>,
) -> Result<(), String> {
    if api_digest.is_none() && checksum_file_sha256.is_none() {
        return Err(
            "Release is missing a SHA-256 checksum or GitHub asset digest; aborting update for safety."
                .to_string(),
        );
    }
    if let Some(expected) = api_digest
        && expected != actual_sha256
    {
        return Err(format!(
            "SHA-256 digest mismatch against GitHub release metadata: expected {expected}, got {actual_sha256}."
        ));
    }
    if let Some(expected) = checksum_file_sha256
        && expected != actual_sha256
    {
        return Err(format!(
            "SHA-256 verification failed against release checksum file: expected {expected}, got {actual_sha256}."
        ));
    }
    Ok(())
}

pub(crate) fn validate_pe_file(path: &Path) -> Result<(), String> {
    use std::io::{Read, Seek, SeekFrom};

    let mut file = fs::File::open(path)
        .map_err(|err| format!("Failed to open downloaded update for verification: {err}"))?;
    let file_len = file
        .metadata()
        .map_err(|err| format!("Failed to inspect downloaded update: {err}"))?
        .len();
    if file_len < 64 {
        return Err("Downloaded file is too small to be a valid Windows executable.".to_string());
    }
    let mut dos_header = [0_u8; 64];
    file.read_exact(&mut dos_header)
        .map_err(|err| format!("Failed to read Windows executable header: {err}"))?;
    if !is_valid_pe_header(&dos_header[..2]) {
        return Err("Downloaded file is not a valid Windows executable.".to_string());
    }
    let pe_offset = u32::from_le_bytes([
        dos_header[0x3c],
        dos_header[0x3d],
        dos_header[0x3e],
        dos_header[0x3f],
    ]) as u64;
    if pe_offset < 64 || pe_offset.checked_add(4).is_none_or(|end| end > file_len) {
        return Err("Downloaded file has an invalid Windows PE header offset.".to_string());
    }
    file.seek(SeekFrom::Start(pe_offset))
        .map_err(|err| format!("Failed to seek to Windows PE header: {err}"))?;
    let mut pe_sig = [0_u8; 4];
    file.read_exact(&mut pe_sig)
        .map_err(|err| format!("Failed to read Windows PE signature: {err}"))?;
    if &pe_sig != b"PE\0\0" {
        return Err("Downloaded file is missing a valid Windows PE signature.".to_string());
    }
    Ok(())
}

fn checksum_filename_matches(candidate: &str, target_lower: &str) -> bool {
    let cleaned = candidate
        .trim()
        .strip_prefix("./")
        .unwrap_or(candidate.trim());
    let lower = cleaned.to_ascii_lowercase();
    if lower == target_lower {
        return true;
    }
    lower
        .rsplit(['/', '\\'])
        .next()
        .is_some_and(|base| base == target_lower)
}

pub(crate) fn parse_sha256_for_asset(
    checksum_text: &str,
    asset_name: &str,
    allow_bare_hash: bool,
) -> Option<String> {
    let stripped = checksum_text.strip_prefix('\u{feff}').unwrap_or(checksum_text);
    let lines: Vec<&str> = stripped
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if lines.is_empty() {
        return None;
    }

    if allow_bare_hash && lines.len() == 1 && is_sha256_hex(lines[0]) {
        return Some(lines[0].to_ascii_lowercase());
    }

    let target_lower = asset_name.to_ascii_lowercase();
    for line in lines {
        if let Some(prefix) = line.get(..8)
            && prefix.eq_ignore_ascii_case("sha256 (")
            && let Some((name_part, hash_part)) =
                line.get(8..).and_then(|rest| rest.split_once(") = "))
        {
            let hash = hash_part.trim();
            if is_sha256_hex(hash) && checksum_filename_matches(name_part, &target_lower) {
                return Some(hash.to_ascii_lowercase());
            }
            continue;
        }

        if let Some(split_index) = line.find(char::is_whitespace) {
            let hash = &line[..split_index];
            let remainder = line[split_index..].trim_start();
            let filename = remainder.strip_prefix('*').unwrap_or(remainder);
            if is_sha256_hex(hash) && checksum_filename_matches(filename, &target_lower) {
                return Some(hash.to_ascii_lowercase());
            }
        }
    }

    None
}

pub(crate) fn is_valid_pe_header(prefix: &[u8]) -> bool {
    prefix.len() >= 2 && prefix[0] == b'M' && prefix[1] == b'Z'
}

pub(crate) fn read_skipped_version(state_dir: &Path) -> Option<String> {
    let raw = fs::read_to_string(state_dir.join(UPDATER_STATE_FILENAME)).ok()?;
    let state: GithubUpdaterState = serde_json::from_str(&raw).ok()?;
    state.skipped_version.as_deref().and_then(normalize_version)
}

pub(crate) fn write_skipped_version(
    state_dir: &Path,
    version: Option<String>,
) -> Result<(), String> {
    fs::create_dir_all(state_dir)
        .map_err(|err| format!("Failed to create updater state directory: {err}"))?;
    let state = GithubUpdaterState {
        skipped_version: version,
    };
    let encoded = serde_json::to_vec_pretty(&state)
        .map_err(|err| format!("Failed to serialize updater state: {err}"))?;
    let temp_path = state_dir.join(format!(".{UPDATER_STATE_FILENAME}.{}.tmp", Uuid::new_v4()));
    let target_path = state_dir.join(UPDATER_STATE_FILENAME);

    let write_result = (|| -> Result<(), String> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)
            .map_err(|err| format!("Failed to create temporary state file: {err}"))?;
        file.write_all(&encoded)
            .map_err(|err| format!("Failed to write updater state file: {err}"))?;
        file.sync_all()
            .map_err(|err| format!("Failed to flush updater state file: {err}"))?;
        drop(file);
        fs::rename(&temp_path, &target_path)
            .map_err(|err| format!("Failed to commit updater state file: {err}"))?;
        Ok(())
    })();

    if write_result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    write_result
}

fn is_stale_update_artifact(name: &str) -> bool {
    (name.starts_with(".cookielauncher-update-")
        && (name.ends_with(".exe") || name.ends_with(".exe.part")))
        || (name.starts_with(".cookielauncher-old-") && name.ends_with(".bak"))
}

fn is_stale_installer_artifact(name: &str) -> bool {
    name.starts_with("CookieLauncher-setup-")
        && (name.ends_with(".exe") || name.ends_with(".exe.part"))
}

#[cfg(windows)]
fn is_reparse_point(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    fs::symlink_metadata(path)
        .map(|meta| meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
        .unwrap_or(true)
}

fn cleanup_matching_artifacts_in(dir: &Path, matcher: fn(&str) -> bool) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        if !matcher(name) {
            continue;
        }
        let path = entry.path();
        #[cfg(windows)]
        if is_reparse_point(&path) {
            continue;
        }
        for attempt in 0..CLEANUP_RETRY_ATTEMPTS {
            match fs::remove_file(&path) {
                Ok(()) => break,
                Err(err)
                    if is_retryable_rename_error(&err)
                        && attempt + 1 < CLEANUP_RETRY_ATTEMPTS =>
                {
                    std::thread::sleep(Duration::from_millis(CLEANUP_RETRY_DELAY_MS));
                }
                Err(_) => break,
            }
        }
    }
}

pub(crate) fn cleanup_stale_update_artifacts_in(exe_dir: &Path) {
    cleanup_matching_artifacts_in(exe_dir, is_stale_update_artifact);
}

pub(crate) fn cleanup_stale_installer_artifacts_in(temp_dir: &Path) {
    cleanup_matching_artifacts_in(temp_dir, is_stale_installer_artifact);
}

pub fn cleanup_stale_update_artifacts() {
    if let Ok(current_exe) = std::env::current_exe()
        && let Some(exe_dir) = current_exe.parent()
    {
        cleanup_stale_update_artifacts_in(exe_dir);
    }
    cleanup_stale_installer_artifacts_in(&std::env::temp_dir());
}

fn build_github_client(
    read_timeout_secs: u64,
    user_agent: &str,
) -> Result<reqwest::Client, String> {
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() > MAX_REDIRECTS {
            return attempt.error("Too many redirects while contacting GitHub.");
        }
        match validate_github_https_url(attempt.url().as_str()) {
            Ok(_) => attempt.follow(),
            Err(err) => attempt.error(format!("Blocked redirect: {err}")),
        }
    });

    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(DOWNLOAD_CONNECT_TIMEOUT_SECS))
        .read_timeout(Duration::from_secs(read_timeout_secs))
        .user_agent(user_agent)
        .redirect(policy)
        .build()
        .map_err(|err| format!("Failed to build HTTP client: {err}"))
}

#[cfg(windows)]
fn bytes_to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(windows)]
fn emit_progress(
    app: &tauri::AppHandle,
    stage: &str,
    downloaded_bytes: u64,
    total_bytes: Option<u64>,
    percent: u8,
    speed_bps: u64,
) {
    use tauri::Emitter;
    let payload = GithubUpdateProgressEvent {
        stage: stage.to_string(),
        downloaded_bytes,
        total_bytes,
        percent,
        speed_bps,
    };
    let _ = app.emit(PROGRESS_EVENT_NAME, payload);
}

async fn read_bounded_body(
    response: &mut reqwest::Response,
    max_bytes: usize,
    cancel_token: Option<&CancellationToken>,
    label: &str,
) -> Result<Vec<u8>, String> {
    if let Some(len) = response.content_length()
        && len > max_bytes as u64
    {
        return Err(format!("{label} exceeds maximum allowed size."));
    }
    let mut buffer = Vec::new();
    loop {
        let next_chunk = match cancel_token {
            Some(token) => tokio::select! {
                biased;
                () = token.cancelled() => {
                    return Err("Update download was cancelled.".to_string());
                }
                chunk = response.chunk() => {
                    chunk.map_err(|err| format!("Failed to read {label}: {err}"))?
                }
            },
            None => response
                .chunk()
                .await
                .map_err(|err| format!("Failed to read {label}: {err}"))?,
        };
        let Some(chunk) = next_chunk else {
            break;
        };
        if buffer.len().saturating_add(chunk.len()) > max_bytes {
            return Err(format!("{label} exceeds maximum allowed size."));
        }
        buffer.extend_from_slice(&chunk);
    }
    Ok(buffer)
}

#[cfg(windows)]
async fn download_checksum_text(
    client: &reqwest::Client,
    checksum_url: Url,
    cancel_token: &CancellationToken,
) -> Result<String, String> {
    let mut response = tokio::select! {
        biased;
        () = cancel_token.cancelled() => {
            return Err("Update download was cancelled.".to_string());
        }
        res = client
            .get(checksum_url)
            .timeout(Duration::from_secs(CHECK_TIMEOUT_SECS))
            .send() => {
            res.map_err(|err| format!("Failed to fetch release checksum: {err}"))?
        }
    };
    if !response.status().is_success() {
        return Err(format!(
            "Failed to fetch release checksum (HTTP {}).",
            response.status().as_u16()
        ));
    }
    let buffer = read_bounded_body(
        &mut response,
        MAX_CHECKSUM_BYTES,
        Some(cancel_token),
        "release checksum file",
    )
    .await?;
    String::from_utf8(buffer)
        .map_err(|err| format!("Release checksum file is not valid UTF-8: {err}"))
}

#[cfg(windows)]
fn probe_directory_writable(dir: &Path) -> Result<(), String> {
    let probe_path = dir.join(format!(".cookielauncher-write-probe-{}.tmp", Uuid::new_v4()));
    let probe_file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe_path)
        .map_err(|err| {
            format!(
                "Application directory is not writable ({err}). Please move CookieLauncher to a writable location or install the update manually."
            )
        })?;
    drop(probe_file);
    let _ = fs::remove_file(probe_path);
    Ok(())
}

async fn fetch_latest_verified_update(
    current_version: &str,
    client: &reqwest::Client,
) -> Result<Option<GithubUpdateInfo>, String> {
    let mut response = client
        .get(GITHUB_LATEST_RELEASE_URL)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .timeout(Duration::from_secs(CHECK_TIMEOUT_SECS))
        .send()
        .await
        .map_err(|err| format!("Failed to check GitHub releases: {err}"))?;

    if response.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(format!(
            "GitHub update check failed with HTTP {}.",
            response.status().as_u16()
        ));
    }

    let body = read_bounded_body(
        &mut response,
        MAX_RELEASE_JSON_BYTES,
        None,
        "GitHub release metadata",
    )
    .await?;
    let release: GithubRelease = serde_json::from_slice(&body)
        .map_err(|err| format!("Failed to parse GitHub release metadata: {err}"))?;

    if release.draft || release.prerelease {
        return Ok(None);
    }

    let latest_version = normalize_version(&release.tag_name)
        .ok_or_else(|| format!("Invalid GitHub release version tag: {}", release.tag_name))?;

    if !is_newer_version(current_version, &latest_version) {
        return Ok(None);
    }

    let Some((asset, is_installer)) =
        select_windows_asset(&release.assets, std::env::consts::ARCH, false)
    else {
        return Ok(None);
    };

    if asset.size == 0 || asset.size > MAX_RELEASE_ASSET_BYTES {
        return Err(format!(
            "Release asset size must be between 1 and {MAX_RELEASE_ASSET_BYTES} bytes."
        ));
    }

    let download_url = validate_repo_release_url(&asset.browser_download_url)?.to_string();
    let checksum_url =
        find_checksum_asset_url(&release.assets, &asset.name).map(|(url, _)| url);
    let expected_sha256 = parse_github_asset_digest(asset.digest.as_deref());
    let release_url = release
        .html_url
        .as_deref()
        .and_then(|url| validate_github_https_url(url).ok())
        .map_or_else(
            || {
                format!(
                    "https://github.com/{GITHUB_REPO_OWNER}/{GITHUB_REPO_NAME}/releases/tag/{}",
                    release.tag_name
                )
            },
            |url| url.to_string(),
        );
    let release_name = release
        .name
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| release.tag_name.clone());

    Ok(Some(GithubUpdateInfo {
        current_version: current_version.to_string(),
        latest_version,
        tag_name: release.tag_name,
        release_name,
        release_notes: release.body.unwrap_or_default(),
        release_url,
        published_at: release.published_at,
        asset_name: asset.name,
        asset_size: asset.size,
        download_url,
        checksum_url,
        expected_sha256,
        is_installer,
    }))
}

#[tauri::command]
pub async fn github_check_for_update(
    app: tauri::AppHandle,
    manager: tauri::State<'_, GithubUpdaterManager>,
    ignore_skipped: Option<bool>,
) -> Result<GithubUpdateCheckResult, String> {
    let current_version = app.package_info().version.to_string();
    let skipped_version = match app.path().app_data_dir().ok() {
        Some(dir) => tokio::task::spawn_blocking(move || read_skipped_version(&dir))
            .await
            .map_err(|err| format!("Failed to read updater state: {err}"))?,
        None => None,
    };

    let client = manager.client(&format!("CookieLauncher/{current_version}"))?;
    let Some(info) = fetch_latest_verified_update(&current_version, client).await? else {
        manager.set_verified_update(None);
        return Ok(GithubUpdateCheckResult {
            update_available: false,
            skipped: false,
            skipped_version,
            current_version,
            update: None,
        });
    };

    manager.set_verified_update(Some(info.clone()));
    let is_skipped = !ignore_skipped.unwrap_or(false)
        && skipped_version
            .as_deref()
            .is_some_and(|skipped| is_same_version(skipped, &info.latest_version));

    Ok(GithubUpdateCheckResult {
        update_available: !is_skipped,
        skipped: is_skipped,
        skipped_version,
        current_version,
        update: Some(info),
    })
}

#[tauri::command]
pub async fn github_skip_update_version(
    app: tauri::AppHandle,
    version: String,
) -> Result<(), String> {
    let normalized = normalize_version(&version)
        .ok_or_else(|| format!("Invalid version string: {version}"))?;
    let state_dir = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("Failed to resolve app data directory: {err}"))?;
    tokio::task::spawn_blocking(move || write_skipped_version(&state_dir, Some(normalized)))
        .await
        .map_err(|err| format!("Failed to persist updater state: {err}"))?
}

#[tauri::command]
pub async fn github_clear_skipped_update(app: tauri::AppHandle) -> Result<(), String> {
    let state_dir = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("Failed to resolve app data directory: {err}"))?;
    tokio::task::spawn_blocking(move || write_skipped_version(&state_dir, None))
        .await
        .map_err(|err| format!("Failed to persist updater state: {err}"))?
}

#[tauri::command]
pub async fn github_cancel_update_download(
    manager: tauri::State<'_, GithubUpdaterManager>,
) -> Result<(), String> {
    manager.cancel();
    Ok(())
}

#[tauri::command]
pub async fn github_download_and_install_update(
    app: tauri::AppHandle,
    manager: tauri::State<'_, GithubUpdaterManager>,
    update: GithubUpdateInfo,
) -> Result<(), String> {
    let (cancel_token, _update_guard) = manager.try_begin()?;
    if crate::bedrock_core::is_busy_if_initialized() {
        return Err(
            "Wait for active Bedrock downloads, migrations, or launches to finish before updating."
                .to_string(),
        );
    }
    let current_version = app.package_info().version.to_string();
    let client = manager.client(&format!("CookieLauncher/{current_version}"))?;

    let verified = match manager.get_verified_update(&update.latest_version) {
        Some(info) => info,
        None => {
            let fresh = fetch_latest_verified_update(&current_version, client)
                .await?
                .ok_or_else(|| "No verified update is currently available.".to_string())?;
            if fresh.latest_version != update.latest_version {
                manager.set_verified_update(Some(fresh));
                return Err(
                    "Requested update version does not match the latest verified release."
                        .to_string(),
                );
            }
            manager.set_verified_update(Some(fresh.clone()));
            fresh
        }
    };

    let download_url = validate_repo_release_url(&verified.download_url)?;
    let checksum_url = verified
        .checksum_url
        .as_deref()
        .map(validate_repo_release_url)
        .transpose()?;
    if verified.asset_size == 0 || verified.asset_size > MAX_RELEASE_ASSET_BYTES {
        return Err(format!(
            "Release asset size must be between 1 and {MAX_RELEASE_ASSET_BYTES} bytes."
        ));
    }

    #[cfg(not(windows))]
    {
        let _ = (app, cancel_token, download_url, checksum_url, verified);
        Err("Automatic updates are currently supported on Windows only.".to_string())
    }

    #[cfg(windows)]
    {
        use sha2::{Digest, Sha256};
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        use tokio::io::{AsyncWriteExt, BufWriter};
        use tokio::time::Instant;

        let update_id = Uuid::new_v4();
        let required_space = verified
            .asset_size
            .saturating_add(UPDATE_SPACE_HEADROOM_BYTES);
        let (part_path, staged_path, target_exe, backup_path) = if verified.is_installer {
            let temp_dir = std::env::temp_dir();
            let space_dir = temp_dir.clone();
            tokio::task::spawn_blocking(move || check_free_disk_space(&space_dir, required_space))
                .await
                .map_err(|err| format!("Failed to check disk space: {err}"))??;
            (
                temp_dir.join(format!("CookieLauncher-setup-{update_id}.exe.part")),
                temp_dir.join(format!("CookieLauncher-setup-{update_id}.exe")),
                None,
                None,
            )
        } else {
            let current_exe = std::env::current_exe()
                .map_err(|err| format!("Failed to locate current executable: {err}"))?;
            let target_check = current_exe.clone();
            tokio::task::spawn_blocking(move || {
                if is_reparse_point(&target_check) {
                    return Err(
                        "Cannot auto-update through a symlinked or reparse executable path."
                            .to_string(),
                    );
                }
                Ok(())
            })
            .await
            .map_err(|err| format!("Failed to inspect current executable: {err}"))??;
            let exe_dir = current_exe
                .parent()
                .ok_or_else(|| "Failed to resolve executable directory.".to_string())?
                .to_path_buf();
            let probe_dir = exe_dir.clone();
            tokio::task::spawn_blocking(move || {
                probe_directory_writable(&probe_dir)?;
                check_free_disk_space(&probe_dir, required_space)
            })
            .await
            .map_err(|err| format!("Failed to verify directory permissions: {err}"))??;
            let part_path =
                exe_dir.join(format!(".cookielauncher-update-{update_id}.exe.part"));
            let staged_path =
                exe_dir.join(format!(".cookielauncher-update-{update_id}.exe"));
            let backup_path =
                exe_dir.join(format!(".cookielauncher-old-{update_id}.bak"));
            (part_path, staged_path, Some(current_exe), Some(backup_path))
        };

        let mut cleanup_guard =
            FileCleanupGuard::new(vec![part_path.clone(), staged_path.clone()]);

        let mut response = tokio::select! {
            biased;
            () = cancel_token.cancelled() => {
                return Err("Update download was cancelled.".to_string());
            }
            res = client
                .get(download_url)
                .header(reqwest::header::ACCEPT, "application/octet-stream")
                .send() => {
                res.map_err(|err| format!("Failed to start update download: {err}"))?
            }
        };

        if !response.status().is_success() {
            return Err(format!(
                "Update download failed with HTTP {}.",
                response.status().as_u16()
            ));
        }

        let total_bytes = response
            .content_length()
            .filter(|&len| len > 0)
            .or(Some(verified.asset_size));
        if let Some(total) = total_bytes
            && total > MAX_RELEASE_ASSET_BYTES
        {
            return Err(format!(
                "Release asset exceeds maximum allowed size of {MAX_RELEASE_ASSET_BYTES} bytes."
            ));
        }

        let file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part_path)
            .await
            .map_err(|err| format!("Failed to create staging file: {err}"))?;
        let mut writer = BufWriter::with_capacity(256 * 1024, file);
        let mut hasher = Sha256::new();
        let mut prefix = Vec::with_capacity(2);
        let mut downloaded_bytes: u64 = 0;
        let started_at = Instant::now();
        let mut last_emit = Instant::now();

        emit_progress(&app, "downloading", 0, total_bytes, 0, 0);

        loop {
            let next_chunk = tokio::select! {
                biased;
                () = cancel_token.cancelled() => {
                    return Err("Update download was cancelled.".to_string());
                }
                chunk = response.chunk() => {
                    chunk.map_err(|err| format!("Failed while downloading update: {err}"))?
                }
            };
            let Some(chunk) = next_chunk else {
                break;
            };
            if cancel_token.is_cancelled() {
                return Err("Update download was cancelled.".to_string());
            }
            downloaded_bytes = downloaded_bytes
                .checked_add(chunk.len() as u64)
                .ok_or_else(|| "Download size overflow.".to_string())?;
            if downloaded_bytes > MAX_RELEASE_ASSET_BYTES {
                return Err(format!(
                    "Downloaded update exceeds maximum allowed size of {MAX_RELEASE_ASSET_BYTES} bytes."
                ));
            }
            if prefix.len() < 2 {
                let remaining = 2 - prefix.len();
                let copy_len = remaining.min(chunk.len());
                prefix.extend_from_slice(&chunk[..copy_len]);
            }
            hasher.update(&chunk);
            writer
                .write_all(&chunk)
                .await
                .map_err(|err| format!("Failed to write update file: {err}"))?;

            if last_emit.elapsed() >= Duration::from_millis(100) {
                let elapsed_secs = started_at.elapsed().as_secs_f64();
                let speed_bps = if elapsed_secs > 0.0 {
                    (downloaded_bytes as f64 / elapsed_secs) as u64
                } else {
                    0
                };
                let percent = total_bytes
                    .filter(|&total| total > 0)
                    .map_or(0, |total| {
                        (downloaded_bytes.saturating_mul(100) / total).min(99) as u8
                    });
                emit_progress(
                    &app,
                    "downloading",
                    downloaded_bytes,
                    total_bytes,
                    percent,
                    speed_bps,
                );
                last_emit = Instant::now();
            }
        }

        writer
            .flush()
            .await
            .map_err(|err| format!("Failed to flush update file: {err}"))?;
        writer
            .get_ref()
            .sync_all()
            .await
            .map_err(|err| format!("Failed to sync update file: {err}"))?;
        drop(writer);

        emit_progress(&app, "verifying", downloaded_bytes, total_bytes, 100, 0);

        if downloaded_bytes == 0 {
            return Err("Downloaded update file is empty.".to_string());
        }
        if downloaded_bytes != verified.asset_size {
            return Err(format!(
                "Downloaded update size mismatch: expected {} bytes, got {downloaded_bytes} bytes.",
                verified.asset_size
            ));
        }
        if !is_valid_pe_header(&prefix) {
            return Err("Downloaded file is not a valid Windows executable.".to_string());
        }
        let pe_verify_path = part_path.clone();
        tokio::task::spawn_blocking(move || validate_pe_file(&pe_verify_path))
            .await
            .map_err(|err| format!("Failed to verify Windows executable structure: {err}"))??;

        let actual_sha256 = bytes_to_hex(hasher.finalize().as_slice());
        let api_digest = verified
            .expected_sha256
            .as_deref()
            .filter(|digest| is_sha256_hex(digest));
        let checksum_file_sha256 = if let Some(checksum_url) = checksum_url {
            let allow_bare_hash =
                is_exact_checksum_url_for_asset(&checksum_url, &verified.asset_name);
            let checksum_text =
                download_checksum_text(client, checksum_url, &cancel_token).await?;
            let expected_sha256 = parse_sha256_for_asset(
                &checksum_text,
                &verified.asset_name,
                allow_bare_hash,
            )
            .ok_or_else(|| {
                format!(
                    "No SHA-256 entry found for {} in release checksum file.",
                    verified.asset_name
                )
            })?;
            Some(expected_sha256)
        } else {
            None
        };
        verify_update_sha256(
            &actual_sha256,
            api_digest,
            checksum_file_sha256.as_deref(),
        )?;

        let rename_from = part_path.clone();
        let rename_to = staged_path.clone();
        tokio::task::spawn_blocking(move || rename_with_retry(&rename_from, &rename_to))
            .await
            .map_err(|err| format!("Failed to finalize staged update executable: {err}"))?
            .map_err(|err| format!("Failed to finalize staged update executable: {err}"))?;

        emit_progress(&app, "installing", downloaded_bytes, total_bytes, 100, 0);

        if crate::bedrock_core::is_busy_if_initialized() {
            return Err(
                "A Bedrock operation started while downloading; please retry the update once it finishes."
                    .to_string(),
            );
        }
        let _ = theseus::minecraft_skins::flush_pending_skin_change().await;
        crate::bedrock_core::shutdown_if_initialized().await;

        if verified.is_installer {
            let installer_path = staged_path.clone();
            tokio::task::spawn_blocking(move || {
                Command::new(&installer_path)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .creation_flags(CREATE_NEW_PROCESS_GROUP)
                    .spawn()
            })
            .await
            .map_err(|err| format!("Failed to launch installer: {err}"))?
            .map_err(|err| format!("Failed to launch installer: {err}"))?;
        } else {
            let target_exe = target_exe
                .ok_or_else(|| "Missing target executable path.".to_string())?;
            let backup_path = backup_path
                .ok_or_else(|| "Missing backup executable path.".to_string())?;
            let spawn_staged_path = staged_path.clone();
            let current_pid = std::process::id().to_string();

            tokio::task::spawn_blocking(move || {
                apply_portable_update_with_spawner(
                    &target_exe,
                    &spawn_staged_path,
                    &backup_path,
                    &current_pid,
                    |exe, pid| {
                        Command::new(exe)
                            .env(WAIT_PID_ENV_VAR, pid)
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .creation_flags(CREATE_NEW_PROCESS_GROUP)
                            .spawn()
                            .map(|_| ())
                    },
                )
            })
            .await
            .map_err(|err| format!("Failed to apply portable update: {err}"))??;
        }

        cleanup_guard.armed = false;

        emit_progress(&app, "restarting", downloaded_bytes, total_bytes, 100, 0);
        tracing::info!(
            "Update {} staged successfully; exiting for installation.",
            verified.latest_version
        );

        let exit_handle = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_millis(150)).await;
            exit_handle.exit(0);
        });

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(name: &str, url: &str) -> GithubReleaseAsset {
        GithubReleaseAsset {
            name: name.to_string(),
            size: 1024,
            digest: None,
            browser_download_url: url.to_string(),
        }
    }

    #[test]
    fn semver_normalization_and_comparison() {
        assert_eq!(normalize_version(" v1.3 "), Some("1.3".to_string()));
        assert_eq!(normalize_version("V1.3.2"), Some("1.3.2".to_string()));
        assert_eq!(
            normalize_version("v2.0.0-beta.1+build.4"),
            Some("2.0.0-beta.1+build.4".to_string())
        );
        assert_eq!(normalize_version(""), None);
        assert_eq!(normalize_version("v"), None);
        assert_eq!(normalize_version("1.2.3.4"), None);
        assert_eq!(normalize_version("1.2."), None);
        assert_eq!(normalize_version("1.2.3-"), None);
        assert_eq!(normalize_version("1.2.3+"), None);

        assert_eq!(
            parse_semver("v1.3"),
            Some(SemVer {
                major: 1,
                minor: 3,
                patch: 0,
                prerelease: Vec::new(),
            })
        );
        assert_eq!(
            parse_semver("1.3.2"),
            Some(SemVer {
                major: 1,
                minor: 3,
                patch: 2,
                prerelease: Vec::new(),
            })
        );
        assert_eq!(
            parse_semver("v2.0.0-beta.1"),
            Some(SemVer {
                major: 2,
                minor: 0,
                patch: 0,
                prerelease: vec![
                    PrereleaseIdent::AlphaNumeric("beta".to_string()),
                    PrereleaseIdent::Numeric(1),
                ],
            })
        );
        assert_eq!(
            parse_semver("2.0.0-rc.1+sha.deadbeef"),
            Some(SemVer {
                major: 2,
                minor: 0,
                patch: 0,
                prerelease: vec![
                    PrereleaseIdent::AlphaNumeric("rc".to_string()),
                    PrereleaseIdent::Numeric(1),
                ],
            })
        );
        assert_eq!(parse_semver("1.2.3-alpha..1"), None);

        assert!(!is_newer_version("1.3.3", "v1.3.2"));
        assert!(is_newer_version("1.3.3", "v1.4"));
        assert!(!is_newer_version("1.3.0", "v1.3"));
        assert!(is_newer_version("1.3.3", "v1.3.4"));
        assert!(!is_newer_version("1.3.4", "1.4.0-rc.1"));
        assert!(!is_newer_version("1.3.3", "v1.4.0-rc.1"));
        assert!(is_newer_version("1.4.0-beta.1", "1.4.0-beta.2"));
        assert!(is_newer_version("1.4.0-beta.2", "1.4.0-beta.10"));
        assert!(is_newer_version("1.4.0-beta.2", "1.4.0-rc.1"));
        assert!(is_newer_version("1.4.0-rc.1", "1.4.0"));
        assert!(is_newer_version("1.4.0-1", "1.4.0-alpha"));
        assert!(is_newer_version("1.4.0-alpha", "1.4.0-alpha.1"));
        assert!(!is_newer_version("1.4.0-beta.2", "1.4.0-beta.1"));
        assert!(is_newer_version("1.4.1", "1.4.1-hotfix"));
        assert!(is_newer_version("1.4.1-hotfix", "1.4.1-hotfix.2"));
        assert!(is_newer_version("1.4.1-hotfix", "1.4.2"));
        assert!(is_newer_version("1.4.1", "1.4.2-hotfix"));
        assert!(is_newer_version("1.4.1", "1.5.0"));
        assert!(!is_newer_version("1.4.1", "1.5.0-rc.1"));
        assert!(!is_newer_version("1.4.1-hotfix", "1.4.1"));
        assert!(is_newer_version("1.3.4", "1.3.4-hotfix"));
        assert!(is_same_version("1.4", "v1.4.0"));
        assert!(is_same_version("1.4.0-beta.1+b1", "1.4.0-beta.1+b2"));
        assert!(!is_same_version("1.4.0-beta.1", "1.4.0-beta.2"));
        assert!(!is_same_version("1.4.0", "1.4.1"));
    }

    #[test]
    fn repo_release_url_validation() {
        assert!(
            validate_repo_release_url(
                "https://github.com/KhoaSuperT1/CookieLauncher/releases/download/v1.4.0/CookieLauncher_1.4.0_x64.exe"
            )
            .is_ok()
        );
        assert!(
            validate_repo_release_url(
                "https://GITHUB.COM/khoasupert1/cookielauncher/releases/download/v1.4.0/SHA256SUMS.txt"
            )
            .is_ok()
        );

        assert!(
            validate_repo_release_url(
                "https://github.com/evil/repo/releases/download/v1/x.exe"
            )
            .is_err()
        );
        assert!(
            validate_repo_release_url(
                "https://github.com/KhoaSuperT1/CookieLauncher/releases/download/v1.4.0/../other/x.exe"
            )
            .is_err()
        );
        assert!(
            validate_repo_release_url(
                "https://github.com/KhoaSuperT1/CookieLauncher/releases/download/v1.4.0/./x.exe"
            )
            .is_err()
        );
        assert!(
            validate_repo_release_url(
                "https://github.com/KhoaSuperT1/CookieLauncher/releases/download/v1.4.0/%2e%2e/x.exe"
            )
            .is_err()
        );
        assert!(
            validate_repo_release_url(
                "https://github.com/KhoaSuperT1/CookieLauncher/releases/download/v1.4.0/sub\\x.exe"
            )
            .is_err()
        );
        assert!(
            validate_repo_release_url(
                "https://objects.githubusercontent.com/KhoaSuperT1/CookieLauncher/releases/download/v1.4.0/x.exe"
            )
            .is_err()
        );
        assert!(
            validate_repo_release_url(
                "http://github.com/KhoaSuperT1/CookieLauncher/releases/download/v1.4.0/x.exe"
            )
            .is_err()
        );
        assert!(
            validate_repo_release_url(
                "https://user:pass@github.com/KhoaSuperT1/CookieLauncher/releases/download/v1.4.0/x.exe"
            )
            .is_err()
        );
        assert!(
            validate_repo_release_url(
                "https://github.com:8443/KhoaSuperT1/CookieLauncher/releases/download/v1.4.0/x.exe"
            )
            .is_err()
        );
        assert!(
            validate_repo_release_url(
                "https://github.com/KhoaSuperT1/CookieLauncher/releases/download/v1.4.0/"
            )
            .is_err()
        );
    }

    #[test]
    fn swap_executable_files_swaps_and_backs_up() {
        let temp_dir = tempfile::tempdir().unwrap();
        let target = temp_dir.path().join("CookieLauncher.exe");
        let staged = temp_dir.path().join(".cookielauncher-update.exe");
        let backup = temp_dir.path().join(".cookielauncher-old.bak");
        fs::write(&target, b"old-binary").unwrap();
        fs::write(&staged, b"new-binary").unwrap();

        swap_executable_files(&target, &staged, &backup).unwrap();

        assert_eq!(fs::read(&target).unwrap(), b"new-binary");
        assert_eq!(fs::read(&backup).unwrap(), b"old-binary");
        assert!(!staged.exists());
    }

    #[test]
    fn swap_executable_files_rolls_back_when_staged_missing() {
        let temp_dir = tempfile::tempdir().unwrap();
        let target = temp_dir.path().join("CookieLauncher.exe");
        let staged = temp_dir.path().join(".cookielauncher-missing.exe");
        let backup = temp_dir.path().join(".cookielauncher-old.bak");
        fs::write(&target, b"old-binary").unwrap();

        let result = swap_executable_files(&target, &staged, &backup);

        assert!(result.is_err());
        assert_eq!(fs::read(&target).unwrap(), b"old-binary");
        assert!(!backup.exists());
    }

    #[test]
    fn github_url_allowlist_validation() {
        assert!(validate_github_https_url("https://github.com/KhoaSuperT1/CookieLauncher/releases/download/v1.4.0/app.exe").is_ok());
        assert!(validate_github_https_url("https://objects.githubusercontent.com/some/path").is_ok());
        assert!(validate_github_https_url("https://release-assets.githubusercontent.com/some/path").is_ok());
        assert!(validate_github_https_url("https://api.github.com/repos/KhoaSuperT1/CookieLauncher/releases/latest").is_ok());
        assert!(validate_github_https_url("https://github-releases.githubusercontent.com/some/path").is_ok());

        assert!(validate_github_https_url("http://github.com/KhoaSuperT1/CookieLauncher").is_err());
        assert!(validate_github_https_url("https://evil.com/app.exe").is_err());
        assert!(validate_github_https_url("https://169.254.169.254/latest/meta-data").is_err());
        assert!(validate_github_https_url("file:///C:/Windows/System32/cmd.exe").is_err());
        assert!(validate_github_https_url("https://user:pass@github.com/file.exe").is_err());
        assert!(validate_github_https_url("https://user@github.com/file.exe").is_err());
        assert!(validate_github_https_url("https://github.com:8443/file.exe").is_err());
    }

    #[test]
    fn windows_asset_and_checksum_selection() {
        let base = "https://github.com/KhoaSuperT1/CookieLauncher/releases/download/v1.4.0";
        let assets = vec![
            asset(
                "CookieLauncher_1.4.0_x64-setup.exe",
                &format!("{base}/CookieLauncher_1.4.0_x64-setup.exe"),
            ),
            asset(
                "CookieLauncher_1.4.0_x64.exe",
                &format!("{base}/CookieLauncher_1.4.0_x64.exe"),
            ),
            asset(
                "CookieLauncher_1.4.0_arm64.exe",
                &format!("{base}/CookieLauncher_1.4.0_arm64.exe"),
            ),
            asset(
                "CookieLauncher_1.4.0_x64.exe.sha256",
                &format!("{base}/CookieLauncher_1.4.0_x64.exe.sha256"),
            ),
            asset("SHA256SUMS.txt", &format!("{base}/SHA256SUMS.txt")),
            asset(
                "CookieLauncher_1.4.0_x64.msi",
                &format!("{base}/CookieLauncher_1.4.0_x64.msi"),
            ),
        ];

        let (portable, is_installer) =
            select_windows_asset(&assets, "x86_64", false).unwrap();
        assert_eq!(portable.name, "CookieLauncher_1.4.0_x64.exe");
        assert!(!is_installer);

        let (setup, is_installer) =
            select_windows_asset(&assets, "x86_64", true).unwrap();
        assert_eq!(setup.name, "CookieLauncher_1.4.0_x64-setup.exe");
        assert!(is_installer);

        let (arm64, is_installer) =
            select_windows_asset(&assets, "aarch64", false).unwrap();
        assert_eq!(arm64.name, "CookieLauncher_1.4.0_arm64.exe");
        assert!(!is_installer);

        let x64_only = vec![asset(
            "CookieLauncher_1.4.0_x64.exe",
            &format!("{base}/CookieLauncher_1.4.0_x64.exe"),
        )];
        assert!(select_windows_asset(&x64_only, "aarch64", false).is_none());

        assert_eq!(
            find_checksum_asset_url(&assets, "CookieLauncher_1.4.0_x64.exe"),
            Some((format!("{base}/CookieLauncher_1.4.0_x64.exe.sha256"), true))
        );
        assert_eq!(
            find_checksum_asset_url(&assets, "CookieLauncher_1.4.0_arm64.exe"),
            Some((format!("{base}/SHA256SUMS.txt"), false))
        );

        let exact_sha256sum = vec![asset(
            "CookieLauncher_1.4.0_x64.exe.sha256sum",
            &format!("{base}/CookieLauncher_1.4.0_x64.exe.sha256sum"),
        )];
        assert_eq!(
            find_checksum_asset_url(&exact_sha256sum, "CookieLauncher_1.4.0_x64.exe"),
            Some((format!("{base}/CookieLauncher_1.4.0_x64.exe.sha256sum"), true))
        );

        let unrelated_sha = vec![
            asset(
                "CookieLauncher_1.4.0_x64.exe.sha256",
                &format!("{base}/CookieLauncher_1.4.0_x64.exe.sha256"),
            ),
            asset(
                "CookieLauncher_1.4.0_x64.msi.sha256",
                &format!("{base}/CookieLauncher_1.4.0_x64.msi.sha256"),
            ),
            asset(
                "CookieLauncher_1.4.0_arm64.dmg.sha256",
                &format!("{base}/CookieLauncher_1.4.0_arm64.dmg.sha256"),
            ),
        ];
        assert_eq!(
            find_checksum_asset_url(&unrelated_sha, "CookieLauncher_1.4.0_arm64.exe"),
            None
        );

        let generic_sha = vec![asset(
            "release.sha256",
            &format!("{base}/release.sha256"),
        )];
        assert_eq!(
            find_checksum_asset_url(&generic_sha, "CookieLauncher_1.4.0_x64.exe"),
            None
        );

        let portable_without_arch = vec![
            asset(
                "CookieLauncher_1.4.2_x64-setup.exe",
                "https://github.com/KhoaSuperT1/CookieLauncher/releases/download/v1.4.2/CookieLauncher_1.4.2_x64-setup.exe",
            ),
            asset(
                "CookieLauncher.exe",
                "https://github.com/KhoaSuperT1/CookieLauncher/releases/download/v1.4.2/CookieLauncher.exe",
            ),
        ];
        let (preferred, is_installer) =
            select_windows_asset(&portable_without_arch, "x86_64", false).unwrap();
        assert_eq!(preferred.name, "CookieLauncher.exe");
        assert!(!is_installer);
    }

    #[test]
    fn sha256_checksum_parsing() {
        let hash = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let upper = hash.to_ascii_uppercase();

        assert_eq!(
            parse_sha256_for_asset(&upper, "CookieLauncher.exe", true),
            Some(hash.to_string())
        );
        assert_eq!(
            parse_sha256_for_asset(&upper, "CookieLauncher.exe", false),
            None
        );
        assert_eq!(
            parse_sha256_for_asset(
                &format!("{upper}  CookieLauncher.exe\n"),
                "cookielauncher.exe",
                false
            ),
            Some(hash.to_string())
        );
        assert_eq!(
            parse_sha256_for_asset(
                &format!("{hash} *./CookieLauncher.exe\n"),
                "CookieLauncher.exe",
                false
            ),
            Some(hash.to_string())
        );
        assert_eq!(
            parse_sha256_for_asset(
                &format!("SHA256 (CookieLauncher.exe) = {upper}\n"),
                "CookieLauncher.exe",
                false
            ),
            Some(hash.to_string())
        );
        assert_eq!(
            parse_sha256_for_asset(
                &format!("{hash}  OtherFile.exe\n"),
                "CookieLauncher.exe",
                true
            ),
            None
        );
        assert_eq!(
            parse_sha256_for_asset("not-a-hash", "CookieLauncher.exe", true),
            None
        );
        assert_eq!(
            parse_sha256_for_asset(
                &format!("ééééé\n{hash}  CookieLauncher.exe\n"),
                "CookieLauncher.exe",
                false
            ),
            Some(hash.to_string())
        );
    }

    #[test]
    fn skipped_version_persistence_is_atomic() {
        let temp_dir = tempfile::tempdir().unwrap();
        let state_dir = temp_dir.path().join("state");

        assert_eq!(read_skipped_version(&state_dir), None);

        write_skipped_version(&state_dir, Some("1.4.0".to_string())).unwrap();
        assert_eq!(read_skipped_version(&state_dir), Some("1.4.0".to_string()));

        write_skipped_version(&state_dir, Some("1.5.0".to_string())).unwrap();
        assert_eq!(read_skipped_version(&state_dir), Some("1.5.0".to_string()));

        write_skipped_version(&state_dir, None).unwrap();
        assert_eq!(read_skipped_version(&state_dir), None);
    }

    #[test]
    fn pe_header_validation() {
        assert!(is_valid_pe_header(b"MZ"));
        assert!(is_valid_pe_header(b"MZ\x90\x00"));
        assert!(!is_valid_pe_header(b"M"));
        assert!(!is_valid_pe_header(b""));
        assert!(!is_valid_pe_header(b"\x7fELF"));
        assert!(!is_valid_pe_header(b"<!DOCTYPE html>"));
    }

    #[test]
    fn stale_artifact_cleanup_targets_only_updater_files() {
        let temp_dir = tempfile::tempdir().unwrap();
        let dir = temp_dir.path();
        let stale_exe = dir.join(".cookielauncher-update-abc.exe");
        let stale_part = dir.join(".cookielauncher-update-abc.exe.part");
        let stale_bak = dir.join(".cookielauncher-old-abc.bak");
        let keep_exe = dir.join("CookieLauncher.exe");
        let keep_db = dir.join("app.db");

        for path in [&stale_exe, &stale_part, &stale_bak, &keep_exe, &keep_db] {
            fs::write(path, b"test").unwrap();
        }

        cleanup_stale_update_artifacts_in(dir);

        assert!(!stale_exe.exists());
        assert!(!stale_part.exists());
        assert!(!stale_bak.exists());
        assert!(keep_exe.exists());
        assert!(keep_db.exists());

        let stale_setup_exe = dir.join("CookieLauncher-setup-abc.exe");
        let stale_setup_part = dir.join("CookieLauncher-setup-abc.exe.part");
        let keep_other = dir.join("other-setup.exe");
        for path in [&stale_setup_exe, &stale_setup_part, &keep_other] {
            fs::write(path, b"test").unwrap();
        }

        cleanup_stale_installer_artifacts_in(dir);

        assert!(!stale_setup_exe.exists());
        assert!(!stale_setup_part.exists());
        assert!(keep_other.exists());
    }

    #[test]
    fn github_asset_digest_and_verification_policy() {
        let hash = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let other = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

        assert_eq!(
            parse_github_asset_digest(Some(&format!("sha256:{}", hash.to_ascii_uppercase()))),
            Some(hash.to_string())
        );
        assert_eq!(parse_github_asset_digest(Some("sha512:abc")), None);
        assert_eq!(parse_github_asset_digest(Some("sha256:short")), None);
        assert_eq!(parse_github_asset_digest(None), None);

        assert!(verify_update_sha256(hash, Some(hash), None).is_ok());
        assert!(verify_update_sha256(hash, None, Some(hash)).is_ok());
        assert!(verify_update_sha256(hash, Some(hash), Some(hash)).is_ok());
        assert!(verify_update_sha256(hash, Some(other), None).is_err());
        assert!(verify_update_sha256(hash, None, Some(other)).is_err());
        assert!(verify_update_sha256(hash, Some(hash), Some(other)).is_err());
        assert!(verify_update_sha256(hash, None, None).is_err());
    }

    #[test]
    fn validate_pe_file_accepts_real_exe_and_rejects_corrupt_files() {
        let current_exe = std::env::current_exe().unwrap();
        assert!(validate_pe_file(&current_exe).is_ok());

        let temp_dir = tempfile::tempdir().unwrap();
        let valid_pe = temp_dir.path().join("valid.exe");
        let mut pe_bytes = vec![0_u8; 128];
        pe_bytes[0..2].copy_from_slice(b"MZ");
        pe_bytes[0x3c..0x40].copy_from_slice(&64_u32.to_le_bytes());
        pe_bytes[64..68].copy_from_slice(b"PE\0\0");
        fs::write(&valid_pe, &pe_bytes).unwrap();
        assert!(validate_pe_file(&valid_pe).is_ok());

        let mz_only = temp_dir.path().join("mz_only.exe");
        fs::write(&mz_only, b"MZ").unwrap();
        assert!(validate_pe_file(&mz_only).is_err());

        let bad_offset = temp_dir.path().join("bad_offset.exe");
        let mut bad_bytes = vec![0_u8; 128];
        bad_bytes[0..2].copy_from_slice(b"MZ");
        bad_bytes[0x3c..0x40].copy_from_slice(&512_u32.to_le_bytes());
        fs::write(&bad_offset, &bad_bytes).unwrap();
        assert!(validate_pe_file(&bad_offset).is_err());

        let html_file = temp_dir.path().join("error.exe");
        fs::write(&html_file, vec![b'a'; 128]).unwrap();
        assert!(validate_pe_file(&html_file).is_err());
    }

    #[test]
    fn portable_update_preserves_user_data_and_rolls_back_on_spawn_failure() {
        let temp_dir = tempfile::tempdir().unwrap();
        let root = temp_dir.path();
        let app_db = root.join("app.db");
        let bedrock_db = root.join("bedrock").join("bedrock.db");
        let world_level = root.join("instances").join("World1").join("level.dat");
        fs::create_dir_all(bedrock_db.parent().unwrap()).unwrap();
        fs::create_dir_all(world_level.parent().unwrap()).unwrap();
        fs::write(&app_db, b"sqlite-app-data").unwrap();
        fs::write(&bedrock_db, b"sqlite-bedrock-data").unwrap();
        fs::write(&world_level, b"world-level-bytes").unwrap();

        let target = root.join("CookieLauncher.exe");
        let staged = root.join(".cookielauncher-update-1.exe");
        let backup = root.join(".cookielauncher-old-1.bak");
        fs::write(&target, b"old-exe").unwrap();
        fs::write(&staged, b"new-exe").unwrap();

        let failed = apply_portable_update_with_spawner(
            &target,
            &staged,
            &backup,
            "1234",
            |_, _| Err(std::io::Error::other("simulated spawn error")),
        );
        assert!(failed.is_err());
        assert_eq!(fs::read(&target).unwrap(), b"old-exe");
        assert_eq!(fs::read(&staged).unwrap(), b"new-exe");
        assert!(!backup.exists());
        assert_eq!(fs::read(&app_db).unwrap(), b"sqlite-app-data");
        assert_eq!(fs::read(&bedrock_db).unwrap(), b"sqlite-bedrock-data");
        assert_eq!(fs::read(&world_level).unwrap(), b"world-level-bytes");

        let succeeded = apply_portable_update_with_spawner(
            &target,
            &staged,
            &backup,
            "1234",
            |exe, pid| {
                assert_eq!(exe, target.as_path());
                assert_eq!(pid, "1234");
                Ok(())
            },
        );
        assert!(succeeded.is_ok());
        assert_eq!(fs::read(&target).unwrap(), b"new-exe");
        assert_eq!(fs::read(&backup).unwrap(), b"old-exe");
        assert!(!staged.exists());
        assert_eq!(fs::read(&app_db).unwrap(), b"sqlite-app-data");
        assert_eq!(fs::read(&bedrock_db).unwrap(), b"sqlite-bedrock-data");
        assert_eq!(fs::read(&world_level).unwrap(), b"world-level-bytes");
    }

    #[cfg(windows)]
    #[test]
    fn wait_for_pid_waits_for_exiting_child_process() {
        assert!(!wait_for_pid(0, 100));
        assert!(!wait_for_pid(std::process::id(), 100));

        let mut child = std::process::Command::new("cmd.exe")
            .args(["/C", "ping -n 2 127.0.0.1 >nul"])
            .spawn()
            .unwrap();
        let waited = wait_for_pid(child.id(), 10_000);
        let exited = matches!(child.try_wait(), Ok(Some(_)));
        let _ = child.wait();
        assert!(waited);
        assert!(exited);
    }
}
