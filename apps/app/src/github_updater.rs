use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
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
#[cfg(windows)]
const DOWNLOAD_READ_TIMEOUT_SECS: u64 = 60;
const MAX_REDIRECTS: usize = 8;
#[cfg(windows)]
const PROGRESS_EVENT_NAME: &str = "github-update://progress";
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

#[derive(Default)]
pub struct GithubUpdaterManager {
    in_progress: AtomicBool,
    cancel_token: Mutex<Option<CancellationToken>>,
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

pub(crate) fn parse_semver(raw: &str) -> Option<(u64, u64, u64, bool)> {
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
    let (core, is_prerelease) = match without_build.split_once('-') {
        Some((core_part, pre)) => {
            if pre.is_empty()
                || !pre
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
            {
                return None;
            }
            (core_part, true)
        }
        None => (without_build, false),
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
    Some((major, minor, patch, is_prerelease))
}

pub(crate) fn is_newer_version(current: &str, latest: &str) -> bool {
    let Some((cur_maj, cur_min, cur_pat, cur_pre)) = parse_semver(current) else {
        return false;
    };
    let Some((lat_maj, lat_min, lat_pat, lat_pre)) = parse_semver(latest) else {
        return false;
    };
    let cur_core = (cur_maj, cur_min, cur_pat);
    let lat_core = (lat_maj, lat_min, lat_pat);
    if lat_core != cur_core {
        return lat_core > cur_core;
    }
    cur_pre && !lat_pre
}

pub(crate) fn is_same_version(a: &str, b: &str) -> bool {
    match (parse_semver(a), parse_semver(b)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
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
        if validate_github_https_url(&asset.browser_download_url).is_err() {
            continue;
        }
        let mentions_x64 = has_x64_token(&lower);
        let mentions_arm64 = has_arm64_token(&lower);
        if (is_x64 && mentions_arm64) || (is_arm64 && mentions_x64) {
            continue;
        }
        let explicit_arch = (is_x64 && mentions_x64) || (is_arm64 && mentions_arm64);
        let is_installer = lower.contains("setup") || lower.contains("installer");
        let score = (u8::from(explicit_arch), u8::from(is_installer == prefer_installer));
        if best.as_ref().is_none_or(|(best_score, _, _)| score > *best_score) {
            best = Some((score, asset.clone(), is_installer));
        }
    }

    best.map(|(_, asset, is_installer)| (asset, is_installer))
}

pub(crate) fn find_checksum_asset_url(
    assets: &[GithubReleaseAsset],
    selected_asset_name: &str,
) -> Option<String> {
    let target_lower = selected_asset_name.to_ascii_lowercase();
    let exact_name = format!("{target_lower}.sha256");

    let mut best: Option<(u8, String)> = None;
    for asset in assets {
        let lower = asset.name.to_ascii_lowercase();
        let priority = if lower == exact_name {
            3
        } else if matches!(
            lower.as_str(),
            "sha256sums.txt" | "sha256sums" | "checksums.txt" | "checksums.sha256"
        ) {
            2
        } else if lower.ends_with(".sha256") && !lower.ends_with(".exe.sha256") {
            1
        } else {
            continue;
        };

        let Ok(validated) = validate_github_https_url(&asset.browser_download_url) else {
            continue;
        };
        if best.as_ref().is_none_or(|(best_priority, _)| priority > *best_priority) {
            best = Some((priority, validated.to_string()));
        }
    }

    best.map(|(_, url)| url)
}

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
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

    if lines.len() == 1 && is_sha256_hex(lines[0]) {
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

#[cfg(windows)]
fn is_reparse_point(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    fs::symlink_metadata(path)
        .map(|meta| meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
        .unwrap_or(true)
}

pub(crate) fn cleanup_stale_update_artifacts_in(exe_dir: &Path) {
    let Ok(entries) = fs::read_dir(exe_dir) else {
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
        if !is_stale_update_artifact(name) {
            continue;
        }
        let path = entry.path();
        #[cfg(windows)]
        if is_reparse_point(&path) {
            continue;
        }
        let _ = fs::remove_file(path);
    }
}

pub fn cleanup_stale_update_artifacts() {
    let Ok(current_exe) = std::env::current_exe() else {
        return;
    };
    let Some(exe_dir) = current_exe.parent() else {
        return;
    };
    cleanup_stale_update_artifacts_in(exe_dir);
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

#[cfg(windows)]
fn write_portable_apply_script(script_path: &Path) -> Result<(), String> {
    let script = r#"$ErrorActionPreference = 'Stop'
$oldPid = 0
[void][int]::TryParse($env:CL_OLD_PID, [ref]$oldPid)
$targetExe = $env:CL_TARGET_EXE
$stagedExe = $env:CL_STAGED_EXE
$backupExe = $env:CL_BACKUP_EXE
$scriptPath = $env:CL_SCRIPT_PATH

if ($oldPid -gt 0) {
    $deadline = (Get-Date).AddSeconds(30)
    while ((Get-Date) -lt $deadline) {
        $proc = Get-Process -Id $oldPid -ErrorAction SilentlyContinue
        if (-not $proc) { break }
        Start-Sleep -Milliseconds 200
    }
}

$movedBackup = $false
$swapped = $false
for ($i = 0; $i -lt 30; $i++) {
    try {
        if (-not $movedBackup -and (Test-Path -LiteralPath $targetExe)) {
            if (Test-Path -LiteralPath $backupExe) {
                Remove-Item -LiteralPath $backupExe -Force -ErrorAction SilentlyContinue
            }
            Move-Item -LiteralPath $targetExe -Destination $backupExe -Force
            $movedBackup = $true
        }
        Move-Item -LiteralPath $stagedExe -Destination $targetExe -Force
        $swapped = $true
        break
    } catch {
        Start-Sleep -Milliseconds 250
    }
}

if ($swapped) {
    $started = $false
    $workDir = [System.IO.Path]::GetDirectoryName($targetExe)
    Start-Sleep -Milliseconds 300
    for ($attempt = 0; $attempt -lt 3; $attempt++) {
        try {
            Start-Process -FilePath $targetExe -WorkingDirectory $workDir | Out-Null
            $started = $true
            break
        } catch {
            Start-Sleep -Milliseconds 500
        }
    }
    if ($started) {
        if (Test-Path -LiteralPath $backupExe) {
            Remove-Item -LiteralPath $backupExe -Force -ErrorAction SilentlyContinue
        }
    } elseif ($movedBackup -and (Test-Path -LiteralPath $backupExe)) {
        try {
            if (Test-Path -LiteralPath $targetExe) {
                Remove-Item -LiteralPath $targetExe -Force -ErrorAction SilentlyContinue
            }
            Move-Item -LiteralPath $backupExe -Destination $targetExe -Force
            Start-Process -FilePath $targetExe -WorkingDirectory $workDir | Out-Null
        } catch {}
    }
} else {
    if ($movedBackup -and (Test-Path -LiteralPath $backupExe) -and -not (Test-Path -LiteralPath $targetExe)) {
        try {
            $workDir = [System.IO.Path]::GetDirectoryName($targetExe)
            Move-Item -LiteralPath $backupExe -Destination $targetExe -Force
            Start-Process -FilePath $targetExe -WorkingDirectory $workDir | Out-Null
        } catch {}
    }
    if (Test-Path -LiteralPath $stagedExe) {
        Remove-Item -LiteralPath $stagedExe -Force -ErrorAction SilentlyContinue
    }
}

if ($scriptPath -and (Test-Path -LiteralPath $scriptPath)) {
    Remove-Item -LiteralPath $scriptPath -Force -ErrorAction SilentlyContinue
}
"#;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(script_path)
        .map_err(|err| format!("Failed to create updater helper script: {err}"))?;
    file.write_all(script.as_bytes())
        .map_err(|err| format!("Failed to write updater helper script: {err}"))?;
    file.sync_all()
        .map_err(|err| format!("Failed to flush updater helper script: {err}"))?;
    Ok(())
}

#[tauri::command]
pub async fn github_check_for_update(
    app: tauri::AppHandle,
    ignore_skipped: Option<bool>,
) -> Result<GithubUpdateCheckResult, String> {
    let current_version = app.package_info().version.to_string();
    let skipped_version = app
        .path()
        .app_data_dir()
        .ok()
        .and_then(|dir| read_skipped_version(&dir));

    let client = build_github_client(
        CHECK_TIMEOUT_SECS,
        &format!("CookieLauncher/{current_version}"),
    )?;
    let mut response = client
        .get(GITHUB_LATEST_RELEASE_URL)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .timeout(Duration::from_secs(CHECK_TIMEOUT_SECS))
        .send()
        .await
        .map_err(|err| format!("Failed to check GitHub releases: {err}"))?;

    if response.status() == StatusCode::NOT_FOUND {
        return Ok(GithubUpdateCheckResult {
            update_available: false,
            skipped: false,
            skipped_version,
            current_version,
            update: None,
        });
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
        return Ok(GithubUpdateCheckResult {
            update_available: false,
            skipped: false,
            skipped_version,
            current_version,
            update: None,
        });
    }

    let latest_version = normalize_version(&release.tag_name)
        .ok_or_else(|| format!("Invalid GitHub release version tag: {}", release.tag_name))?;

    if !is_newer_version(&current_version, &latest_version) {
        return Ok(GithubUpdateCheckResult {
            update_available: false,
            skipped: false,
            skipped_version,
            current_version,
            update: None,
        });
    }

    let Some((asset, is_installer)) =
        select_windows_asset(&release.assets, std::env::consts::ARCH, false)
    else {
        return Ok(GithubUpdateCheckResult {
            update_available: false,
            skipped: false,
            skipped_version,
            current_version,
            update: None,
        });
    };

    if asset.size > MAX_RELEASE_ASSET_BYTES {
        return Err(format!(
            "Release asset exceeds maximum allowed size of {MAX_RELEASE_ASSET_BYTES} bytes."
        ));
    }

    let download_url = validate_github_https_url(&asset.browser_download_url)?.to_string();
    let checksum_url = find_checksum_asset_url(&release.assets, &asset.name);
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

    let info = GithubUpdateInfo {
        current_version: current_version.clone(),
        latest_version: latest_version.clone(),
        tag_name: release.tag_name,
        release_name,
        release_notes: release.body.unwrap_or_default(),
        release_url,
        published_at: release.published_at,
        asset_name: asset.name,
        asset_size: asset.size,
        download_url,
        checksum_url,
        is_installer,
    };

    let is_skipped = !ignore_skipped.unwrap_or(false)
        && skipped_version
            .as_deref()
            .is_some_and(|skipped| is_same_version(skipped, &latest_version));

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
    write_skipped_version(&state_dir, Some(normalized))
}

#[tauri::command]
pub async fn github_clear_skipped_update(app: tauri::AppHandle) -> Result<(), String> {
    let state_dir = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("Failed to resolve app data directory: {err}"))?;
    write_skipped_version(&state_dir, None)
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
    let download_url = validate_github_https_url(&update.download_url)?;
    let checksum_url = update
        .checksum_url
        .as_deref()
        .map(validate_github_https_url)
        .transpose()?;
    if update.asset_size > MAX_RELEASE_ASSET_BYTES {
        return Err(format!(
            "Release asset exceeds maximum allowed size of {MAX_RELEASE_ASSET_BYTES} bytes."
        ));
    }

    #[cfg(not(windows))]
    {
        let _ = (app, cancel_token, download_url, checksum_url);
        Err("Automatic updates are currently supported on Windows only.".to_string())
    }

    #[cfg(windows)]
    {
        use sha2::{Digest, Sha256};
        use std::io::BufWriter;
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        use tokio::time::Instant;

        let update_id = Uuid::new_v4();
        let (part_path, staged_path, target_exe, backup_path) = if update.is_installer {
            let temp_dir = std::env::temp_dir();
            (
                temp_dir.join(format!("CookieLauncher-setup-{update_id}.exe.part")),
                temp_dir.join(format!("CookieLauncher-setup-{update_id}.exe")),
                None,
                None,
            )
        } else {
            let current_exe = std::env::current_exe()
                .map_err(|err| format!("Failed to locate current executable: {err}"))?;
            let exe_dir = current_exe
                .parent()
                .ok_or_else(|| "Failed to resolve executable directory.".to_string())?;
            probe_directory_writable(exe_dir)?;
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

        let client = build_github_client(
            DOWNLOAD_READ_TIMEOUT_SECS,
            &format!("CookieLauncher/{}", app.package_info().version),
        )?;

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
            .or_else(|| (update.asset_size > 0).then_some(update.asset_size));
        if let Some(total) = total_bytes
            && total > MAX_RELEASE_ASSET_BYTES
        {
            return Err(format!(
                "Release asset exceeds maximum allowed size of {MAX_RELEASE_ASSET_BYTES} bytes."
            ));
        }

        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part_path)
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
            .map_err(|err| format!("Failed to flush update file: {err}"))?;
        let raw_file = writer
            .into_inner()
            .map_err(|err| format!("Failed to finalize buffered writer: {}", err.error()))?;
        raw_file
            .sync_all()
            .map_err(|err| format!("Failed to sync update file: {err}"))?;
        drop(raw_file);

        emit_progress(&app, "verifying", downloaded_bytes, total_bytes, 100, 0);

        if downloaded_bytes == 0 {
            return Err("Downloaded update file is empty.".to_string());
        }
        if update.asset_size > 0 && downloaded_bytes != update.asset_size {
            return Err(format!(
                "Downloaded update size mismatch: expected {} bytes, got {downloaded_bytes} bytes.",
                update.asset_size
            ));
        }
        if !is_valid_pe_header(&prefix) {
            return Err("Downloaded file is not a valid Windows executable.".to_string());
        }

        if let Some(checksum_url) = checksum_url {
            let actual_sha256 = bytes_to_hex(hasher.finalize().as_slice());
            let checksum_text =
                download_checksum_text(&client, checksum_url, &cancel_token).await?;
            let expected_sha256 = parse_sha256_for_asset(&checksum_text, &update.asset_name)
                .ok_or_else(|| {
                    format!(
                        "No SHA-256 entry found for {} in release checksum file.",
                        update.asset_name
                    )
                })?;
            if expected_sha256 != actual_sha256 {
                return Err(format!(
                    "SHA-256 verification failed: expected {expected_sha256}, got {actual_sha256}."
                ));
            }
        }

        fs::rename(&part_path, &staged_path)
            .map_err(|err| format!("Failed to finalize staged update executable: {err}"))?;

        emit_progress(&app, "installing", downloaded_bytes, total_bytes, 100, 0);

        if update.is_installer {
            Command::new(&staged_path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NEW_PROCESS_GROUP)
                .spawn()
                .map_err(|err| format!("Failed to launch installer: {err}"))?;
        } else {
            let target_exe = target_exe
                .ok_or_else(|| "Missing target executable path.".to_string())?;
            let backup_path = backup_path
                .ok_or_else(|| "Missing backup executable path.".to_string())?;
            let script_path =
                std::env::temp_dir().join(format!("cookielauncher-apply-{update_id}.ps1"));
            write_portable_apply_script(&script_path)?;
            cleanup_guard.paths.push(script_path.clone());

            Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                ])
                .arg(&script_path)
                .env("CL_OLD_PID", std::process::id().to_string())
                .env("CL_TARGET_EXE", &target_exe)
                .env("CL_STAGED_EXE", &staged_path)
                .env("CL_BACKUP_EXE", &backup_path)
                .env("CL_SCRIPT_PATH", &script_path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP)
                .spawn()
                .map_err(|err| format!("Failed to launch update helper: {err}"))?;
        }

        cleanup_guard.armed = false;

        emit_progress(&app, "restarting", downloaded_bytes, total_bytes, 100, 0);
        tracing::info!(
            "Update {} staged successfully; exiting for installation.",
            update.latest_version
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

        assert_eq!(parse_semver("v1.3"), Some((1, 3, 0, false)));
        assert_eq!(parse_semver("1.3.2"), Some((1, 3, 2, false)));
        assert_eq!(parse_semver("v2.0.0-beta.1"), Some((2, 0, 0, true)));
        assert_eq!(parse_semver("2.0.0-rc.1+sha.deadbeef"), Some((2, 0, 0, true)));

        assert!(!is_newer_version("1.3.3", "v1.3.2"));
        assert!(is_newer_version("1.3.3", "v1.4"));
        assert!(!is_newer_version("1.3.0", "v1.3"));
        assert!(is_newer_version("1.3.3", "v1.3.4"));
        assert!(is_newer_version("1.3.3", "v1.4.0-rc.1"));
        assert!(is_newer_version("1.4.0-rc.1", "1.4.0"));
        assert!(is_same_version("1.4", "v1.4.0"));
        assert!(!is_same_version("1.4.0", "1.4.1"));
    }

    #[cfg(windows)]
    #[test]
    fn portable_updater_spawn_flags_and_script_syntax_are_valid() {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};

        let temp_dir = tempfile::tempdir().unwrap();
        let script_path = temp_dir.path().join("apply.ps1");
        write_portable_apply_script(&script_path).unwrap();

        let status = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "$errors = $null; [void][System.Management.Automation.Language.Parser]::ParseFile($env:CL_TEST_SCRIPT, [ref]$null, [ref]$errors); if ($errors -and $errors.Count -gt 0) { exit 2 }",
            ])
            .env("CL_TEST_SCRIPT", &script_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP)
            .status()
            .unwrap();
        assert!(status.success());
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
            Some(format!("{base}/CookieLauncher_1.4.0_x64.exe.sha256"))
        );
        assert_eq!(
            find_checksum_asset_url(&assets, "CookieLauncher_1.4.0_arm64.exe"),
            Some(format!("{base}/SHA256SUMS.txt"))
        );

        let unrelated_sha = vec![asset(
            "CookieLauncher_1.4.0_x64.exe.sha256",
            &format!("{base}/CookieLauncher_1.4.0_x64.exe.sha256"),
        )];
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
            Some(format!("{base}/release.sha256"))
        );
    }

    #[test]
    fn sha256_checksum_parsing() {
        let hash = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let upper = hash.to_ascii_uppercase();

        assert_eq!(
            parse_sha256_for_asset(&upper, "CookieLauncher.exe"),
            Some(hash.to_string())
        );
        assert_eq!(
            parse_sha256_for_asset(
                &format!("{upper}  CookieLauncher.exe\n"),
                "cookielauncher.exe"
            ),
            Some(hash.to_string())
        );
        assert_eq!(
            parse_sha256_for_asset(
                &format!("{hash} *./CookieLauncher.exe\n"),
                "CookieLauncher.exe"
            ),
            Some(hash.to_string())
        );
        assert_eq!(
            parse_sha256_for_asset(
                &format!("SHA256 (CookieLauncher.exe) = {upper}\n"),
                "CookieLauncher.exe"
            ),
            Some(hash.to_string())
        );
        assert_eq!(
            parse_sha256_for_asset(
                &format!("{hash}  OtherFile.exe\n"),
                "CookieLauncher.exe"
            ),
            None
        );
        assert_eq!(parse_sha256_for_asset("not-a-hash", "CookieLauncher.exe"), None);
        assert_eq!(
            parse_sha256_for_asset(
                &format!("ééééé\n{hash}  CookieLauncher.exe\n"),
                "CookieLauncher.exe"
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
    }
}
