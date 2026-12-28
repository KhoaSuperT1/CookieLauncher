use crate::BedrockState;
use crate::downloader::{CleanupDirGuard, ensure_safe_dir_inside, validate_zip_entry_name};
use crate::error::{BedrockError, Result, is_io_locked_or_access_denied};
use crate::installations::{fetch_installation, is_reparse_point_or_symlink};
use crate::models::{
    BedrockBackup, BedrockChannel, BedrockInstallation, BedrockPackageFormat, BedrockSettings,
    MAX_DOWNLOAD_BUFFER_BYTES, MAX_KEEP_BACKUPS_LIMIT, MIN_DOWNLOAD_BUFFER_BYTES,
    MIN_KEEP_BACKUPS_LIMIT,
};
use crate::paths::{
    BedrockPaths, to_windows_long_path, validate_custom_dir_path, validate_directory_name,
    validate_no_parent_traversal,
};
use crate::system::{find_free_disk_bytes_opt, is_bedrock_running_async};
use crate::versions::is_strict_child_of;
use chrono::Utc;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, BufWriter, ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub const KEY_ACTIVE_SYNCED_UWP_INSTALLATION_ID: &str = "active_synced_uwp_installation_id";
pub const KEY_ACTIVE_SYNCED_GDK_INSTALLATION_ID: &str = "active_synced_gdk_installation_id";
pub const KEY_ACTIVE_SYNCED_PREVIEW_UWP_INSTALLATION_ID: &str =
    "active_synced_preview_uwp_installation_id";
pub const KEY_ACTIVE_SYNCED_PREVIEW_GDK_INSTALLATION_ID: &str =
    "active_synced_preview_gdk_installation_id";
pub const KEY_LEGACY_ACTIVE_SYNCED_INSTALLATION_ID: &str = "active_synced_installation_id";

pub fn active_synced_key_for_format(format: BedrockPackageFormat) -> &'static str {
    active_synced_key_for_channel_and_format(BedrockChannel::Release, format)
}

pub fn active_synced_key_for_channel_and_format(
    channel: BedrockChannel,
    format: BedrockPackageFormat,
) -> &'static str {
    match (channel, format) {
        (BedrockChannel::Preview, BedrockPackageFormat::UwpAppx) => {
            KEY_ACTIVE_SYNCED_PREVIEW_UWP_INSTALLATION_ID
        }
        (BedrockChannel::Preview, BedrockPackageFormat::GdkMsixvc) => {
            KEY_ACTIVE_SYNCED_PREVIEW_GDK_INSTALLATION_ID
        }
        (BedrockChannel::Release | BedrockChannel::Beta, BedrockPackageFormat::UwpAppx) => {
            KEY_ACTIVE_SYNCED_UWP_INSTALLATION_ID
        }
        (BedrockChannel::Release | BedrockChannel::Beta, BedrockPackageFormat::GdkMsixvc) => {
            KEY_ACTIVE_SYNCED_GDK_INSTALLATION_ID
        }
    }
}

pub(crate) async fn resolve_installation_target(
    pool: &SqlitePool,
    installation: &BedrockInstallation,
) -> (BedrockChannel, BedrockPackageFormat) {
    if let Ok(concrete) =
        crate::versions::resolve_concrete_version(pool, &installation.version_uuid).await
    {
        return (concrete.channel, concrete.package_format);
    }
    let row = sqlx::query("SELECT channel, package_format FROM bedrock_versions WHERE uuid = ?")
        .bind(&installation.version_uuid)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten();
    match row {
        Some(r) => {
            let channel = r
                .try_get::<String, _>("channel")
                .ok()
                .and_then(|v| BedrockChannel::from_db_str(&v).ok())
                .unwrap_or(BedrockChannel::Release);
            let format = r
                .try_get::<String, _>("package_format")
                .ok()
                .and_then(|v| BedrockPackageFormat::from_db_str(&v).ok())
                .unwrap_or(BedrockPackageFormat::UwpAppx);
            (channel, format)
        }
        None => (BedrockChannel::Release, BedrockPackageFormat::UwpAppx),
    }
}
pub const AUTO_BACKUP_LABEL_PREFIX: &str = "Auto backup before ";
const GDK_USERS_ZIP_PREFIX: &str = "__gdk_users__";
const TEMP_DIR_PREFIXES: &[&str] = &[
    ".staging-",
    ".restoring-",
    ".rollback-",
    ".revert-",
    ".migrating-",
    ".deleting-",
];

const MAX_BACKUP_LABEL_CHARS: usize = 120;
const MIN_BACKUP_FREE_DISK_BYTES: u64 = 256 * 1024 * 1024;
const RESTORE_HEADROOM_BYTES: u64 = 128 * 1024 * 1024;
const MAX_UNCOMPRESSED_RESTORE_BYTES: u64 = 16 * 1024 * 1024 * 1024;
const MAX_RESTORE_ENTRIES: usize = 250_000;
const MAX_ESTIMATE_ENTRIES: usize = 250_000;
const PROGRESS_THROTTLE: Duration = Duration::from_millis(100);

pub type ProgressCallback = Arc<dyn Fn(u8) + Send + Sync>;

struct ProgressScaler {
    callback: Option<ProgressCallback>,
    start_pct: u8,
    end_pct: u8,
    total_bytes: u64,
    last_emit: Instant,
    last_pct: u8,
}

impl ProgressScaler {
    fn new(callback: Option<ProgressCallback>, start_pct: u8, end_pct: u8, total_bytes: u64) -> Self {
        if let Some(ref cb) = callback {
            cb(start_pct);
        }
        Self {
            callback,
            start_pct,
            end_pct: end_pct.max(start_pct),
            total_bytes,
            last_emit: Instant::now(),
            last_pct: start_pct,
        }
    }

    fn update(&mut self, bytes_done: u64) {
        let Some(ref cb) = self.callback else {
            return;
        };
        if self.total_bytes == 0 || self.last_emit.elapsed() < PROGRESS_THROTTLE {
            return;
        }
        let span = u64::from(self.end_pct - self.start_pct);
        let scaled = ((bytes_done.min(self.total_bytes) as u128 * span as u128)
            / self.total_bytes as u128) as u8;
        let next_pct = self.start_pct.saturating_add(scaled).min(self.end_pct);
        if next_pct > self.last_pct {
            cb(next_pct);
            self.last_pct = next_pct;
            self.last_emit = Instant::now();
        }
    }

    fn finish(self) {
        if let Some(ref cb) = self.callback
            && self.end_pct > self.last_pct
        {
            cb(self.end_pct);
        }
    }
}

struct CleanupFileGuard {
    path: Option<PathBuf>,
}

impl CleanupFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    fn disarm(&mut self) {
        self.path = None;
    }
}

impl Drop for CleanupFileGuard {
    fn drop(&mut self) {
        if let Some(ref path) = self.path {
            let long_path = to_windows_long_path(path);
            if long_path.exists()
                && let Err(err) = std::fs::remove_file(&long_path)
            {
                tracing::warn!(
                    "Failed to clean up partial backup archive '{}': {err}",
                    path.display()
                );
            }
        }
    }
}

pub fn default_gdk_com_mojang_dir() -> Result<PathBuf> {
    default_gdk_com_mojang_dir_for_channel(BedrockChannel::Release)
}

pub fn default_gdk_com_mojang_dir_for_channel(channel: BedrockChannel) -> Result<PathBuf> {
    #[cfg(windows)]
    {
        let app_data = dirs::data_dir().ok_or_else(|| {
            BedrockError::InvalidPathOrTraversal(
                "Unable to resolve Windows Roaming AppData directory".to_string(),
            )
        })?;
        Ok(app_data
            .join(channel.gdk_data_folder_name())
            .join("Users")
            .join("Shared")
            .join("games")
            .join("com.mojang"))
    }

    #[cfg(not(windows))]
    {
        let _ = channel;
        Err(BedrockError::UnsupportedPlatform(
            "Default Minecraft Bedrock GDK com.mojang path is only available on Windows"
                .to_string(),
        ))
    }
}

pub fn resolve_active_com_mojang_dir(format: BedrockPackageFormat) -> Result<PathBuf> {
    resolve_active_com_mojang_dir_for_channel(BedrockChannel::Release, format)
}

pub fn resolve_active_com_mojang_dir_for_channel(
    channel: BedrockChannel,
    format: BedrockPackageFormat,
) -> Result<PathBuf> {
    match format {
        BedrockPackageFormat::UwpAppx => default_uwp_com_mojang_dir_for_channel(channel),
        BedrockPackageFormat::GdkMsixvc => default_gdk_com_mojang_dir_for_channel(channel),
    }
}

pub(crate) fn resolve_backups_root(
    paths: &BedrockPaths,
    settings: &BedrockSettings,
) -> Result<PathBuf> {
    match settings.custom_backups_dir {
        Some(ref custom) => {
            validate_custom_dir_path(custom, "Custom backups directory")?;
            Ok(PathBuf::from(custom))
        }
        None => Ok(paths.com_mojang_backups_dir()),
    }
}

pub fn default_gdk_users_dir_for_channel(channel: BedrockChannel) -> Result<PathBuf> {
    #[cfg(windows)]
    {
        let app_data = dirs::data_dir().ok_or_else(|| {
            BedrockError::InvalidPathOrTraversal(
                "Unable to resolve Windows Roaming AppData directory".to_string(),
            )
        })?;
        Ok(app_data.join(channel.gdk_data_folder_name()).join("Users"))
    }

    #[cfg(not(windows))]
    {
        let _ = channel;
        Err(BedrockError::UnsupportedPlatform(
            "Default Minecraft Bedrock GDK Users path is only available on Windows".to_string(),
        ))
    }
}

pub(crate) fn gdk_users_dir_from_shared_com_mojang(live_com_mojang_dir: &Path) -> Option<PathBuf> {
    let name = live_com_mojang_dir.file_name()?.to_str()?;
    if !name.eq_ignore_ascii_case("com.mojang") {
        return None;
    }
    let games = live_com_mojang_dir.parent()?;
    if !games.file_name()?.to_str()?.eq_ignore_ascii_case("games") {
        return None;
    }
    let shared = games.parent()?;
    if !shared.file_name()?.to_str()?.eq_ignore_ascii_case("Shared") {
        return None;
    }
    let users = shared.parent()?;
    if !users.file_name()?.to_str()?.eq_ignore_ascii_case("Users") {
        return None;
    }
    Some(users.to_path_buf())
}

fn is_temp_dir_name(name: &str) -> bool {
    TEMP_DIR_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

pub(crate) fn discover_gdk_user_com_mojang_dirs(users_dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let long_users = to_windows_long_path(users_dir);
    let users_meta = match std::fs::symlink_metadata(&long_users) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(map_data_io_error(users_dir, err)),
    };
    if is_reparse_point_or_symlink(&users_meta) || !users_meta.is_dir() {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "GDK Users directory '{}' must be a regular directory",
            users_dir.display()
        )));
    }

    let mut found = Vec::new();
    let entries = std::fs::read_dir(&long_users).map_err(|err| map_data_io_error(users_dir, err))?;
    for item in entries {
        let entry = item.map_err(|err| map_data_io_error(users_dir, err))?;
        let name_os = entry.file_name();
        let Some(uid) = name_os.to_str() else {
            continue;
        };
        if uid.eq_ignore_ascii_case("Shared") || is_temp_dir_name(uid) {
            continue;
        }
        if validate_directory_name(uid).is_err() {
            tracing::warn!("Skipping GDK user folder with unexpected name '{uid}'");
            continue;
        }
        let user_root = users_dir.join(uid);
        let Ok(user_meta) = std::fs::symlink_metadata(to_windows_long_path(&user_root)) else {
            continue;
        };
        if is_reparse_point_or_symlink(&user_meta) || !user_meta.is_dir() {
            continue;
        }
        let games_dir = user_root.join("games");
        let games_meta = match std::fs::symlink_metadata(to_windows_long_path(&games_dir)) {
            Ok(meta) => meta,
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            Err(err) => return Err(map_data_io_error(&games_dir, err)),
        };
        if is_reparse_point_or_symlink(&games_meta) || !games_meta.is_dir() {
            return Err(BedrockError::InvalidPathOrTraversal(format!(
                "Refusing to access symlink or reparse point '{}'",
                games_dir.display()
            )));
        }
        let com_mojang = games_dir.join("com.mojang");
        ensure_live_com_mojang_not_reparse(&com_mojang)?;
        found.push((uid.to_string(), com_mojang));
    }

    found.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(found)
}

pub(crate) fn gdk_user_com_mojang_dirs_for_channel(
    channel: BedrockChannel,
) -> Result<Vec<(String, PathBuf)>> {
    let users_dir = default_gdk_users_dir_for_channel(channel)?;
    discover_gdk_user_com_mojang_dirs(&users_dir)
}

pub(crate) fn pick_preferred_gdk_user_dir(
    dirs: &[(String, PathBuf)],
) -> Option<(String, PathBuf)> {
    let mut existing: Vec<(Option<std::time::SystemTime>, &String, &PathBuf)> = dirs
        .iter()
        .filter(|(_, path)| path.is_dir())
        .map(|(uid, path)| {
            let worlds = path.join("minecraftWorlds");
            let mtime = std::fs::symlink_metadata(to_windows_long_path(&worlds))
                .and_then(|meta| meta.modified())
                .ok()
                .or_else(|| {
                    std::fs::symlink_metadata(to_windows_long_path(path))
                        .and_then(|meta| meta.modified())
                        .ok()
                });
            (mtime, uid, path)
        })
        .collect();
    if existing.is_empty() {
        return dirs.first().cloned();
    }
    existing.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    existing
        .first()
        .map(|(_, uid, path)| ((*uid).clone(), (*path).clone()))
}

pub(crate) fn installation_gdk_users_dir(
    paths: &BedrockPaths,
    directory_name: &str,
) -> Result<PathBuf> {
    validate_directory_name(directory_name)?;
    let installations_root = paths.installations_dir();
    let inst_dir = installations_root.join(directory_name);
    if inst_dir.parent() != Some(installations_root.as_path()) {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Installation directory '{}' escapes installations root",
            inst_dir.display()
        )));
    }
    ensure_not_reparse_if_exists(&inst_dir)?;
    let gdk_users = inst_dir.join("gdk-users");
    if gdk_users.parent() != Some(inst_dir.as_path()) {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Profile GDK users directory '{}' escapes installation directory",
            gdk_users.display()
        )));
    }
    ensure_not_reparse_if_exists(&gdk_users)?;
    Ok(gdk_users)
}

pub(crate) fn installation_gdk_user_com_mojang_dir(
    paths: &BedrockPaths,
    directory_name: &str,
    user_id: &str,
) -> Result<PathBuf> {
    validate_directory_name(user_id)?;
    if user_id.eq_ignore_ascii_case("Shared") {
        return Err(BedrockError::InvalidPathOrTraversal(
            "GDK user ID cannot be 'Shared'".to_string(),
        ));
    }
    let gdk_users = installation_gdk_users_dir(paths, directory_name)?;
    let user_dir = gdk_users.join(user_id);
    if user_dir.parent() != Some(gdk_users.as_path()) {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Profile GDK user directory '{}' escapes gdk-users root",
            user_dir.display()
        )));
    }
    ensure_not_reparse_if_exists(&user_dir)?;
    let profile_dir = user_dir.join("com.mojang");
    if profile_dir.parent() != Some(user_dir.as_path()) {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Profile GDK com.mojang directory '{}' escapes user directory",
            profile_dir.display()
        )));
    }
    ensure_not_reparse_if_exists(&profile_dir)?;
    Ok(profile_dir)
}

pub(crate) fn discover_profile_gdk_user_dirs(
    paths: &BedrockPaths,
    directory_name: &str,
) -> Result<Vec<(String, PathBuf)>> {
    let gdk_users = installation_gdk_users_dir(paths, directory_name)?;
    let long_root = to_windows_long_path(&gdk_users);
    if !long_root.exists() {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    let entries = std::fs::read_dir(&long_root).map_err(|err| map_data_io_error(&gdk_users, err))?;
    for item in entries {
        let entry = item.map_err(|err| map_data_io_error(&gdk_users, err))?;
        let name_os = entry.file_name();
        let Some(uid) = name_os.to_str() else {
            continue;
        };
        if uid.eq_ignore_ascii_case("Shared") || is_temp_dir_name(uid) {
            continue;
        }
        if validate_directory_name(uid).is_err() {
            continue;
        }
        let com_mojang = installation_gdk_user_com_mojang_dir(paths, directory_name, uid)?;
        if com_mojang.is_dir() {
            found.push((uid.to_string(), com_mojang));
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(found)
}

struct LiveComMojangCandidates {
    release_gdk_users: Vec<(String, PathBuf)>,
    release_gdk_shared: PathBuf,
    release_uwp: PathBuf,
    preview_gdk_users: Vec<(String, PathBuf)>,
    preview_gdk_shared: PathBuf,
    preview_uwp: PathBuf,
    installed_format: Option<BedrockPackageFormat>,
}

fn discover_live_com_mojang_candidates() -> Result<LiveComMojangCandidates> {
    Ok(LiveComMojangCandidates {
        release_gdk_users: gdk_user_com_mojang_dirs_for_channel(BedrockChannel::Release)?,
        release_gdk_shared: default_gdk_com_mojang_dir_for_channel(BedrockChannel::Release)?,
        release_uwp: default_uwp_com_mojang_dir_for_channel(BedrockChannel::Release)?,
        preview_gdk_users: gdk_user_com_mojang_dirs_for_channel(BedrockChannel::Preview)?,
        preview_gdk_shared: default_gdk_com_mojang_dir_for_channel(BedrockChannel::Preview)?,
        preview_uwp: default_uwp_com_mojang_dir_for_channel(BedrockChannel::Preview)?,
        installed_format: crate::system::detect_installed_package_format_best_effort(),
    })
}

pub(crate) fn detect_live_com_mojang_dir() -> Result<PathBuf> {
    let c = discover_live_com_mojang_candidates()?;
    Ok(pick_live_com_mojang_dir(
        &c.release_gdk_users,
        &c.release_gdk_shared,
        &c.release_uwp,
        &c.preview_gdk_users,
        &c.preview_gdk_shared,
        &c.preview_uwp,
        c.installed_format,
    ))
}

pub(crate) fn detect_live_backup_root_dir() -> Result<PathBuf> {
    let c = discover_live_com_mojang_candidates()?;
    Ok(pick_live_backup_root_dir(
        &c.release_gdk_users,
        &c.release_gdk_shared,
        &c.release_uwp,
        &c.preview_gdk_users,
        &c.preview_gdk_shared,
        &c.preview_uwp,
        c.installed_format,
    ))
}

pub(crate) fn pick_live_backup_root_dir(
    release_gdk_users: &[(String, PathBuf)],
    release_gdk_shared: &Path,
    release_uwp: &Path,
    preview_gdk_users: &[(String, PathBuf)],
    preview_gdk_shared: &Path,
    preview_uwp: &Path,
    installed_format: Option<BedrockPackageFormat>,
) -> PathBuf {
    if release_gdk_shared.is_dir() || release_gdk_users.iter().any(|(_, p)| p.is_dir()) {
        return release_gdk_shared.to_path_buf();
    }
    if release_uwp.is_dir() {
        return release_uwp.to_path_buf();
    }
    if preview_gdk_shared.is_dir() || preview_gdk_users.iter().any(|(_, p)| p.is_dir()) {
        return preview_gdk_shared.to_path_buf();
    }
    if preview_uwp.is_dir() {
        return preview_uwp.to_path_buf();
    }
    if installed_format == Some(BedrockPackageFormat::GdkMsixvc) {
        release_gdk_shared.to_path_buf()
    } else {
        release_uwp.to_path_buf()
    }
}

async fn detect_live_backup_root_dir_async() -> Result<PathBuf> {
    tokio::task::spawn_blocking(detect_live_backup_root_dir)
        .await
        .map_err(|err| {
            BedrockError::WinRtError(format!("Backup root detection worker failed: {err}"))
        })?
}

pub(crate) fn pick_live_com_mojang_dir(
    release_gdk_users: &[(String, PathBuf)],
    release_gdk_shared: &Path,
    release_uwp: &Path,
    preview_gdk_users: &[(String, PathBuf)],
    preview_gdk_shared: &Path,
    preview_uwp: &Path,
    installed_format: Option<BedrockPackageFormat>,
) -> PathBuf {
    if let Some((_, dir)) = pick_preferred_gdk_user_dir(
        &release_gdk_users
            .iter()
            .filter(|(_, p)| p.is_dir())
            .cloned()
            .collect::<Vec<_>>(),
    ) {
        return dir;
    }
    if release_gdk_shared.is_dir() {
        return release_gdk_shared.to_path_buf();
    }
    if release_uwp.is_dir() {
        return release_uwp.to_path_buf();
    }
    if let Some((_, dir)) = pick_preferred_gdk_user_dir(
        &preview_gdk_users
            .iter()
            .filter(|(_, p)| p.is_dir())
            .cloned()
            .collect::<Vec<_>>(),
    ) {
        return dir;
    }
    if preview_gdk_shared.is_dir() {
        return preview_gdk_shared.to_path_buf();
    }
    if preview_uwp.is_dir() {
        return preview_uwp.to_path_buf();
    }
    if installed_format == Some(BedrockPackageFormat::GdkMsixvc) {
        release_gdk_shared.to_path_buf()
    } else {
        release_uwp.to_path_buf()
    }
}

async fn detect_live_com_mojang_dir_async() -> Result<PathBuf> {
    tokio::task::spawn_blocking(detect_live_com_mojang_dir)
        .await
        .map_err(|err| {
            BedrockError::WinRtError(format!("com.mojang detection worker failed: {err}"))
        })?
}

pub(crate) fn installation_has_com_mojang_data(paths: &BedrockPaths, directory_name: &str) -> bool {
    installation_com_mojang_dir(paths, directory_name)
        .ok()
        .is_some_and(|dir| dir.exists())
        || discover_profile_gdk_user_dirs(paths, directory_name)
            .ok()
            .is_some_and(|dirs| !dirs.is_empty())
}

pub fn default_uwp_com_mojang_dir() -> Result<PathBuf> {
    default_uwp_com_mojang_dir_for_channel(BedrockChannel::Release)
}

pub fn default_uwp_com_mojang_dir_for_channel(channel: BedrockChannel) -> Result<PathBuf> {
    #[cfg(windows)]
    {
        let local_app_data = dirs::data_local_dir().ok_or_else(|| {
            BedrockError::InvalidPathOrTraversal(
                "Unable to resolve Windows LocalAppData directory".to_string(),
            )
        })?;
        Ok(local_app_data
            .join("Packages")
            .join(channel.package_family_name())
            .join("LocalState")
            .join("games")
            .join("com.mojang"))
    }

    #[cfg(not(windows))]
    {
        let _ = channel;
        Err(BedrockError::UnsupportedPlatform(
            "Default Minecraft Bedrock com.mojang path is only available on Windows".to_string(),
        ))
    }
}

pub fn copy_dir_streaming(src: &Path, dst: &Path, buffer_bytes: usize) -> Result<u64> {
    copy_dir_streaming_with_progress(src, dst, buffer_bytes, None)
}

fn copy_dir_streaming_with_progress(
    src: &Path,
    dst: &Path,
    buffer_bytes: usize,
    mut progress: Option<ProgressScaler>,
) -> Result<u64> {
    let long_src = to_windows_long_path(src);
    let src_meta =
        std::fs::symlink_metadata(&long_src).map_err(|err| map_data_io_error(src, err))?;
    if is_reparse_point_or_symlink(&src_meta) || !src_meta.is_dir() {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Copy source '{}' must be a regular directory",
            src.display()
        )));
    }

    ensure_dir_ready(dst)?;

    let clamped = buffer_bytes
        .clamp(MIN_DOWNLOAD_BUFFER_BYTES as usize, MAX_DOWNLOAD_BUFFER_BYTES as usize);
    let mut buffer = vec![0_u8; clamped];
    let mut copied_bytes: u64 = 0;
    let mut stack = vec![src.to_path_buf()];

    while let Some(current_dir) = stack.pop() {
        let rel_dir = current_dir.strip_prefix(src).map_err(|_| {
            BedrockError::InvalidPathOrTraversal(format!(
                "Source path '{}' escaped root '{}'",
                current_dir.display(),
                src.display()
            ))
        })?;
        let target_dir = if rel_dir.as_os_str().is_empty() {
            dst.to_path_buf()
        } else {
            dst.join(rel_dir)
        };
        ensure_dir_ready(&target_dir)?;

        let read_dir = std::fs::read_dir(to_windows_long_path(&current_dir))
            .map_err(|err| map_data_io_error(&current_dir, err))?;
        for item in read_dir {
            let entry = item.map_err(|err| map_data_io_error(&current_dir, err))?;
            let entry_path = current_dir.join(entry.file_name());
            let long_entry = to_windows_long_path(&entry_path);
            let entry_meta = std::fs::symlink_metadata(&long_entry)
                .map_err(|err| map_data_io_error(&entry_path, err))?;
            if is_reparse_point_or_symlink(&entry_meta) {
                return Err(BedrockError::InvalidPathOrTraversal(format!(
                    "Refusing to follow symlink or reparse point '{}'. Remove the symlink or replace it with a real folder/file inside your external world or pack.",
                    entry_path.display()
                )));
            }

            if entry_meta.is_dir() {
                stack.push(entry_path);
            } else if entry_meta.is_file() {
                let rel_file = entry_path.strip_prefix(src).map_err(|_| {
                    BedrockError::InvalidPathOrTraversal(format!(
                        "Source file '{}' escaped root '{}'",
                        entry_path.display(),
                        src.display()
                    ))
                })?;
                let target_file = dst.join(rel_file);
                let long_target_file = to_windows_long_path(&target_file);
                if let Ok(existing_meta) = std::fs::symlink_metadata(&long_target_file)
                    && is_reparse_point_or_symlink(&existing_meta)
                {
                    return Err(BedrockError::InvalidPathOrTraversal(format!(
                        "Refusing to overwrite symlink or reparse point '{}'",
                        target_file.display()
                    )));
                }

                let mut reader = File::open(&long_entry)
                    .map_err(|err| map_data_io_error(&entry_path, err))?;
                let mut writer = File::create(&long_target_file)
                    .map_err(|err| map_data_io_error(&target_file, err))?;

                loop {
                    let read_len = reader
                        .read(&mut buffer)
                        .map_err(|err| map_data_io_error(&entry_path, err))?;
                    if read_len == 0 {
                        break;
                    }
                    writer
                        .write_all(&buffer[..read_len])
                        .map_err(|err| map_data_io_error(&target_file, err))?;
                    copied_bytes = copied_bytes.saturating_add(read_len as u64);
                    if let Some(ref mut scaler) = progress {
                        scaler.update(copied_bytes);
                    }
                }
                writer
                    .flush()
                    .map_err(|err| map_data_io_error(&target_file, err))?;
            }
        }
    }

    if let Some(scaler) = progress {
        scaler.finish();
    }

    Ok(copied_bytes)
}

pub fn swap_directory_atomic(staged: &Path, destination: &Path) -> Result<()> {
    let long_staged = to_windows_long_path(staged);
    let long_destination = to_windows_long_path(destination);
    let staged_meta =
        std::fs::symlink_metadata(&long_staged).map_err(|err| map_data_io_error(staged, err))?;
    if is_reparse_point_or_symlink(&staged_meta) || !staged_meta.is_dir() {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Staged directory '{}' must be a regular directory",
            staged.display()
        )));
    }

    let parent = destination.parent().ok_or_else(|| {
        BedrockError::InvalidPathOrTraversal(format!(
            "Destination '{}' has no parent directory",
            destination.display()
        ))
    })?;
    ensure_dir_ready(parent)?;

    let rollback_path = match std::fs::symlink_metadata(&long_destination) {
        Ok(meta) => {
            if is_reparse_point_or_symlink(&meta) {
                return Err(BedrockError::InvalidPathOrTraversal(format!(
                    "Refusing to replace symlink or reparse point '{}'",
                    destination.display()
                )));
            }
            let rb = parent.join(format!(".rollback-{}", Uuid::new_v4()));
            std::fs::rename(&long_destination, to_windows_long_path(&rb))
                .map_err(|err| map_rename_io_error(destination, err))?;
            Some(rb)
        }
        Err(err) if err.kind() == ErrorKind::NotFound => None,
        Err(err) => return Err(map_data_io_error(destination, err)),
    };

    if let Err(err) = std::fs::rename(&long_staged, &long_destination) {
        if let Some(ref rb) = rollback_path
            && let Err(restore_err) =
                std::fs::rename(to_windows_long_path(rb), &long_destination)
        {
            tracing::warn!(
                "Failed to restore rollback directory '{}' to '{}': {restore_err}",
                rb.display(),
                destination.display()
            );
            let msg = format!(
                "Failed to swap '{}' ({err}) and failed to restore rollback directory '{}' ({restore_err}). Previous data remains at '{}'.",
                destination.display(),
                rb.display(),
                rb.display()
            );
            return Err(if is_io_locked_or_access_denied(&err) {
                BedrockError::IoLocked(msg)
            } else {
                BedrockError::InvalidPathOrTraversal(msg)
            });
        }
        return Err(map_rename_io_error(destination, err));
    }

    if let Some(ref rb) = rollback_path
        && let Err(err) = std::fs::remove_dir_all(to_windows_long_path(rb))
    {
        tracing::warn!(
            "Failed to clean up rollback directory '{}': {err}",
            rb.display()
        );
    }

    Ok(())
}

pub async fn maybe_auto_backup_live_com_mojang(
    pool: &SqlitePool,
    paths: &BedrockPaths,
    settings: &BedrockSettings,
    target_installation: &BedrockInstallation,
    live_com_mojang_dir: &Path,
) -> Result<Option<String>> {
    maybe_auto_backup_live_com_mojang_with_progress(
        pool,
        paths,
        settings,
        target_installation,
        live_com_mojang_dir,
        None,
    )
    .await
}

pub async fn maybe_auto_backup_live_com_mojang_with_progress(
    pool: &SqlitePool,
    paths: &BedrockPaths,
    settings: &BedrockSettings,
    target_installation: &BedrockInstallation,
    live_com_mojang_dir: &Path,
    on_progress: Option<ProgressCallback>,
) -> Result<Option<String>> {
    ensure_live_com_mojang_not_reparse(live_com_mojang_dir)?;
    let live_has_shared =
        live_com_mojang_dir.exists() && dir_has_entries(live_com_mojang_dir)?;
    let live_gdk_users = gdk_users_dir_from_shared_com_mojang(live_com_mojang_dir)
        .map(|users_dir| discover_gdk_user_com_mojang_dirs(&users_dir))
        .transpose()?
        .unwrap_or_default();
    let live_has_users = live_gdk_users
        .iter()
        .any(|(_, dir)| dir.is_dir() && dir_has_entries(dir).unwrap_or(false));
    if !settings.auto_backup_before_switch || (!live_has_shared && !live_has_users) {
        if let Some(cb) = on_progress {
            cb(30);
        }
        return Ok(None);
    }

    let buffer_bytes = clamp_buffer_bytes(settings.download_buffer_bytes);
    let (channel, format) = resolve_installation_target(pool, target_installation).await;
    let active_id =
        get_active_synced_installation_id_for_channel_and_format(pool, channel, format).await?;
    let owner_id = match active_id {
        Some(ref id) if id != &target_installation.id => {
            find_installation_optional(pool, id)
                .await?
                .map(|inst| inst.id)
        }
        None => {
            if !installation_has_com_mojang_data(paths, &target_installation.directory_name) {
                Some(target_installation.id.clone())
            } else {
                None
            }
        }
        _ => {
            if let Some(cb) = on_progress {
                cb(30);
            }
            return Ok(None);
        }
    };

    let label = format_auto_backup_label(&target_installation.name);
    let backups_dir = resolve_backups_root(paths, settings)?;
    let backup = create_backup_archive_and_record(
        pool,
        &backups_dir,
        live_com_mojang_dir,
        live_gdk_users,
        owner_id,
        label,
        buffer_bytes,
        on_progress.map(|cb| (cb, 10, 30)),
    )
    .await?;
    prune_auto_backups(pool, &backups_dir, settings.keep_backups_limit).await?;
    Ok(Some(backup.id))
}

pub async fn sync_com_mojang_for_installation(
    pool: &SqlitePool,
    paths: &BedrockPaths,
    settings: &BedrockSettings,
    target_installation: &BedrockInstallation,
    live_com_mojang_dir: &Path,
    allow_auto_backup: bool,
) -> Result<Option<String>> {
    sync_com_mojang_for_installation_with_progress(
        pool,
        paths,
        settings,
        target_installation,
        live_com_mojang_dir,
        allow_auto_backup,
        None,
    )
    .await
}

pub async fn sync_com_mojang_for_installation_with_progress(
    pool: &SqlitePool,
    paths: &BedrockPaths,
    settings: &BedrockSettings,
    target_installation: &BedrockInstallation,
    live_com_mojang_dir: &Path,
    allow_auto_backup: bool,
    on_progress: Option<ProgressCallback>,
) -> Result<Option<String>> {
    let buffer_bytes = clamp_buffer_bytes(settings.download_buffer_bytes);
    let (channel, format) = resolve_installation_target(pool, target_installation).await;
    let active_id =
        get_active_synced_installation_id_for_channel_and_format(pool, channel, format).await?;
    let target_profile_dir = installation_com_mojang_dir(paths, &target_installation.directory_name)?;
    ensure_com_mojang_ancestors_not_reparse(live_com_mojang_dir)?;

    let gdk_users_dir = if format == BedrockPackageFormat::GdkMsixvc {
        gdk_users_dir_from_shared_com_mojang(live_com_mojang_dir)
    } else {
        None
    };

    if active_id.is_none() {
        let live_exists = live_com_mojang_dir.exists();
        let target_exists = target_profile_dir.exists();
        let live_user_dirs = gdk_users_dir
            .as_deref()
            .map(discover_gdk_user_com_mojang_dirs)
            .transpose()?
            .unwrap_or_default();
        let target_user_dirs = if format == BedrockPackageFormat::GdkMsixvc {
            discover_profile_gdk_user_dirs(paths, &target_installation.directory_name)?
        } else {
            Vec::new()
        };
        let live_has_any = live_exists
            || live_user_dirs.iter().any(|(_, dir)| dir.is_dir());
        let target_has_any = target_exists || !target_user_dirs.is_empty();

        if !target_has_any && live_has_any {
            let mut backup_id = None;
            let live_has_shared_entries =
                live_exists && dir_has_entries(live_com_mojang_dir)?;
            let live_has_user_entries = live_user_dirs
                .iter()
                .any(|(_, dir)| dir.is_dir() && dir_has_entries(dir).unwrap_or(false));
            if allow_auto_backup
                && settings.auto_backup_before_switch
                && (live_has_shared_entries || live_has_user_entries)
            {
                let label = format_auto_backup_label(&target_installation.name);
                let backups_dir = resolve_backups_root(paths, settings)?;
                let backup = create_backup_archive_and_record(
                    pool,
                    &backups_dir,
                    live_com_mojang_dir,
                    live_user_dirs.clone(),
                    Some(target_installation.id.clone()),
                    label,
                    buffer_bytes,
                    None,
                )
                .await?;
                prune_auto_backups(pool, &backups_dir, settings.keep_backups_limit).await?;
                backup_id = Some(backup.id);
            }

            let mut staged_items: Vec<(PathBuf, PathBuf, CleanupDirGuard)> = Vec::new();
            let existing_live_users: Vec<(String, PathBuf)> = if gdk_users_dir.is_some() {
                live_user_dirs
                    .into_iter()
                    .filter(|(_, dir)| dir.is_dir())
                    .collect()
            } else {
                Vec::new()
            };
            let total_ops_u8 = usize::from(live_exists)
                .saturating_add(existing_live_users.len())
                .max(1) as u8;
            let mut op_idx: u8 = 0;

            if live_exists {
                let (start, end) = progress_slice(72, 88, op_idx, total_ops_u8);
                let (staged, guard) = stage_dir_copy(
                    live_com_mojang_dir,
                    &target_profile_dir,
                    buffer_bytes,
                    on_progress.as_ref().map(|cb| (Arc::clone(cb), start, end)),
                )
                .await?;
                staged_items.push((staged, target_profile_dir.clone(), guard));
                op_idx = op_idx.saturating_add(1);
            }
            for (uid, live_user_dir) in existing_live_users {
                ensure_com_mojang_ancestors_not_reparse(&live_user_dir)?;
                let dst = installation_gdk_user_com_mojang_dir(
                    paths,
                    &target_installation.directory_name,
                    &uid,
                )?;
                let (start, end) = progress_slice(72, 88, op_idx, total_ops_u8);
                let (staged, guard) = stage_dir_copy(
                    &live_user_dir,
                    &dst,
                    buffer_bytes,
                    on_progress.as_ref().map(|cb| (Arc::clone(cb), start, end)),
                )
                .await?;
                staged_items.push((staged, dst, guard));
                op_idx = op_idx.saturating_add(1);
            }
            let committed = commit_staged_swaps_async(&mut staged_items).await?;
            if let Err(err) = set_active_synced_installation_id_for_channel_and_format(
                pool,
                channel,
                format,
                &target_installation.id,
            )
            .await
            {
                rollback_swaps_async(committed).await;
                return Err(err);
            }
            finalize_swaps_async(committed).await;
            if let Some(cb) = on_progress {
                cb(88);
            }
            return Ok(backup_id);
        }

        if target_has_any {
            let mut backup_id = None;
            let live_has_shared_entries =
                live_exists && dir_has_entries(live_com_mojang_dir)?;
            let live_has_user_entries = live_user_dirs
                .iter()
                .any(|(_, dir)| dir.is_dir() && dir_has_entries(dir).unwrap_or(false));
            if allow_auto_backup
                && settings.auto_backup_before_switch
                && (live_has_shared_entries || live_has_user_entries)
            {
                let label = format_auto_backup_label(&target_installation.name);
                let backups_dir = resolve_backups_root(paths, settings)?;
                let backup = create_backup_archive_and_record(
                    pool,
                    &backups_dir,
                    live_com_mojang_dir,
                    live_user_dirs.clone(),
                    None,
                    label,
                    buffer_bytes,
                    None,
                )
                .await?;
                prune_auto_backups(pool, &backups_dir, settings.keep_backups_limit).await?;
                backup_id = Some(backup.id);
            }

            let mut staged_items: Vec<(PathBuf, PathBuf, CleanupDirGuard)> = Vec::new();
            let mut total_ops = usize::from(target_exists || live_exists);
            let live_map: BTreeMap<String, PathBuf> = live_user_dirs.into_iter().collect();
            let target_user_map: BTreeMap<String, PathBuf> = target_user_dirs.into_iter().collect();
            let mut all_uids = BTreeSet::new();
            if gdk_users_dir.is_some() {
                all_uids.extend(live_map.keys().cloned());
                all_uids.extend(target_user_map.keys().cloned());
                total_ops = total_ops.saturating_add(all_uids.len());
            }
            let total_ops_u8 = total_ops.max(1) as u8;
            let mut op_idx: u8 = 0;

            if target_exists {
                let (start, end) = progress_slice(72, 88, op_idx, total_ops_u8);
                let (staged, guard) = stage_dir_copy(
                    &target_profile_dir,
                    live_com_mojang_dir,
                    buffer_bytes,
                    on_progress.as_ref().map(|cb| (Arc::clone(cb), start, end)),
                )
                .await?;
                staged_items.push((staged, live_com_mojang_dir.to_path_buf(), guard));
                op_idx = op_idx.saturating_add(1);
            } else if live_exists {
                let (staged, guard) = stage_empty_dir(live_com_mojang_dir).await?;
                staged_items.push((staged, live_com_mojang_dir.to_path_buf(), guard));
                op_idx = op_idx.saturating_add(1);
            }

            if let Some(ref users_dir) = gdk_users_dir {
                for uid in all_uids {
                    let live_user_dir = users_dir.join(&uid).join("games").join("com.mojang");
                    ensure_com_mojang_ancestors_not_reparse(&live_user_dir)?;
                    let (start, end) = progress_slice(72, 88, op_idx, total_ops_u8);
                    if let Some(target_user_dir) = target_user_map.get(&uid) {
                        let (staged, guard) = stage_dir_copy(
                            target_user_dir,
                            &live_user_dir,
                            buffer_bytes,
                            on_progress.as_ref().map(|cb| (Arc::clone(cb), start, end)),
                        )
                        .await?;
                        staged_items.push((staged, live_user_dir, guard));
                    } else if live_user_dir.exists() {
                        let (staged, guard) = stage_empty_dir(&live_user_dir).await?;
                        staged_items.push((staged, live_user_dir, guard));
                    }
                    op_idx = op_idx.saturating_add(1);
                }
            }

            let committed = commit_staged_swaps_async(&mut staged_items).await?;
            if let Err(err) = set_active_synced_installation_id_for_channel_and_format(
                pool,
                channel,
                format,
                &target_installation.id,
            )
            .await
            {
                rollback_swaps_async(committed).await;
                return Err(err);
            }
            finalize_swaps_async(committed).await;
            if let Some(cb) = on_progress {
                cb(88);
            }
            return Ok(backup_id);
        }

        set_active_synced_installation_id_for_channel_and_format(
            pool,
            channel,
            format,
            &target_installation.id,
        )
        .await?;
        if let Some(cb) = on_progress {
            cb(88);
        }
        return Ok(None);
    }

    if active_id.as_deref() == Some(target_installation.id.as_str()) {
        if !live_com_mojang_dir.exists() && target_profile_dir.exists() {
            stage_and_swap_copy(
                &target_profile_dir,
                live_com_mojang_dir,
                buffer_bytes,
                on_progress.as_ref().map(|cb| (Arc::clone(cb), 72, 80)),
            )
            .await?;
        }
        if let Some(ref users_dir) = gdk_users_dir {
            let target_user_dirs =
                discover_profile_gdk_user_dirs(paths, &target_installation.directory_name)?;
            for (uid, profile_user_dir) in target_user_dirs {
                let live_user_dir = users_dir.join(&uid).join("games").join("com.mojang");
                ensure_com_mojang_ancestors_not_reparse(&live_user_dir)?;
                if !live_user_dir.exists() {
                    stage_and_swap_copy(&profile_user_dir, &live_user_dir, buffer_bytes, None)
                        .await?;
                }
            }
        }
        if let Some(cb) = on_progress {
            cb(88);
        }
        return Ok(None);
    }

    let prev_id = active_id.unwrap_or_default();
    let prev_installation = find_installation_optional(pool, &prev_id).await?;
    let live_user_dirs = gdk_users_dir
        .as_deref()
        .map(discover_gdk_user_com_mojang_dirs)
        .transpose()?
        .unwrap_or_default();

    let mut backup_id = None;
    let live_has_shared_entries =
        live_com_mojang_dir.exists() && dir_has_entries(live_com_mojang_dir)?;
    let live_has_user_entries = live_user_dirs
        .iter()
        .any(|(_, dir)| dir.is_dir() && dir_has_entries(dir).unwrap_or(false));
    if allow_auto_backup
        && settings.auto_backup_before_switch
        && (live_has_shared_entries || live_has_user_entries)
    {
        let label = format_auto_backup_label(&target_installation.name);
        let backups_dir = resolve_backups_root(paths, settings)?;
        let backup = create_backup_archive_and_record(
            pool,
            &backups_dir,
            live_com_mojang_dir,
            live_user_dirs.clone(),
            prev_installation.as_ref().map(|inst| inst.id.clone()),
            label,
            buffer_bytes,
            None,
        )
        .await?;
        prune_auto_backups(pool, &backups_dir, settings.keep_backups_limit).await?;
        backup_id = Some(backup.id);
    }

    let will_copy_prev = prev_installation.is_some() && live_com_mojang_dir.exists();
    let will_copy_target = target_profile_dir.exists();
    let target_user_dirs = if gdk_users_dir.is_some() {
        discover_profile_gdk_user_dirs(paths, &target_installation.directory_name)?
    } else {
        Vec::new()
    };

    if let Some(ref prev) = prev_installation {
        if live_com_mojang_dir.exists() {
            let prev_profile_dir = installation_com_mojang_dir(paths, &prev.directory_name)?;
            let prev_range = on_progress.as_ref().map(|cb| {
                let end = if will_copy_target || !target_user_dirs.is_empty() {
                    80
                } else {
                    88
                };
                (Arc::clone(cb), 72, end)
            });
            stage_and_swap_copy(live_com_mojang_dir, &prev_profile_dir, buffer_bytes, prev_range)
                .await?;
        }
        if gdk_users_dir.is_some() {
            for (uid, live_user_dir) in &live_user_dirs {
                if live_user_dir.is_dir() {
                    ensure_com_mojang_ancestors_not_reparse(live_user_dir)?;
                    let prev_user_dir =
                        installation_gdk_user_com_mojang_dir(paths, &prev.directory_name, uid)?;
                    stage_and_swap_copy(live_user_dir, &prev_user_dir, buffer_bytes, None).await?;
                }
            }
        }
    }

    let live_map: BTreeMap<String, PathBuf> = live_user_dirs.into_iter().collect();
    let target_user_map: BTreeMap<String, PathBuf> = target_user_dirs.into_iter().collect();
    let mut all_uids = BTreeSet::new();
    if gdk_users_dir.is_some() {
        all_uids.extend(live_map.keys().cloned());
        all_uids.extend(target_user_map.keys().cloned());
    }

    let stage_start: u8 = if will_copy_prev { 80 } else { 72 };
    let total_stage_ops = (usize::from(will_copy_target || live_com_mojang_dir.exists())
        .saturating_add(all_uids.len()))
    .max(1) as u8;
    let mut stage_idx: u8 = 0;
    let mut staged_items: Vec<(PathBuf, PathBuf, CleanupDirGuard)> = Vec::new();

    if will_copy_target {
        let (start, end) = progress_slice(stage_start, 88, stage_idx, total_stage_ops);
        let (staged, guard) = stage_dir_copy(
            &target_profile_dir,
            live_com_mojang_dir,
            buffer_bytes,
            on_progress.as_ref().map(|cb| (Arc::clone(cb), start, end)),
        )
        .await?;
        staged_items.push((staged, live_com_mojang_dir.to_path_buf(), guard));
        stage_idx = stage_idx.saturating_add(1);
    } else if live_com_mojang_dir.exists() {
        let (staged, guard) = stage_empty_dir(live_com_mojang_dir).await?;
        staged_items.push((staged, live_com_mojang_dir.to_path_buf(), guard));
        stage_idx = stage_idx.saturating_add(1);
    }

    if let Some(ref users_dir) = gdk_users_dir {
        for uid in all_uids {
            let live_user_dir = users_dir.join(&uid).join("games").join("com.mojang");
            ensure_com_mojang_ancestors_not_reparse(&live_user_dir)?;
            let (start, end) = progress_slice(stage_start, 88, stage_idx, total_stage_ops);
            if let Some(target_user_dir) = target_user_map.get(&uid) {
                let (staged, guard) = stage_dir_copy(
                    target_user_dir,
                    &live_user_dir,
                    buffer_bytes,
                    on_progress.as_ref().map(|cb| (Arc::clone(cb), start, end)),
                )
                .await?;
                staged_items.push((staged, live_user_dir, guard));
            } else if live_user_dir.exists() {
                let (staged, guard) = stage_empty_dir(&live_user_dir).await?;
                staged_items.push((staged, live_user_dir, guard));
            }
            stage_idx = stage_idx.saturating_add(1);
        }
    }

    let committed = commit_staged_swaps_async(&mut staged_items).await?;
    if let Err(err) = set_active_synced_installation_id_for_channel_and_format(
        pool,
        channel,
        format,
        &target_installation.id,
    )
    .await
    {
        rollback_swaps_async(committed).await;
        return Err(err);
    }
    finalize_swaps_async(committed).await;
    if let Some(cb) = on_progress {
        cb(88);
    }
    Ok(backup_id)
}

pub async fn create_com_mojang_backup(
    state: &BedrockState,
    installation_id: Option<String>,
    label: String,
) -> Result<BedrockBackup> {
    let _guard = state.launch_lock.try_lock().map_err(|_| {
        BedrockError::IoLocked(
            "Another Bedrock launch, backup, or restore operation is already in progress"
                .to_string(),
        )
    })?;

    if is_bedrock_running_async().await {
        return Err(BedrockError::GameAlreadyRunning(
            "Close Minecraft Bedrock Edition before creating a com.mojang backup".to_string(),
        ));
    }

    let (db, paths) = {
        let storage = state.storage_read().await?;
        (storage.db.clone(), storage.paths.clone())
    };
    let settings = crate::settings::get_settings(db.pool()).await?;
    let live_dir = match installation_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(inst_id) => {
            let mut conn = db.pool().acquire().await?;
            let inst = fetch_installation(&mut conn, inst_id).await?;
            drop(conn);
            let (channel, format) = resolve_installation_target(db.pool(), &inst).await;
            resolve_active_com_mojang_dir_for_channel(channel, format)?
        }
        None => detect_live_backup_root_dir_async().await?,
    };
    create_com_mojang_backup_with_live_dir(
        db.pool(),
        &paths,
        &settings,
        installation_id,
        label,
        &live_dir,
    )
    .await
}

pub async fn create_com_mojang_backup_with_live_dir(
    pool: &SqlitePool,
    paths: &BedrockPaths,
    settings: &BedrockSettings,
    installation_id: Option<String>,
    label: String,
    live_com_mojang_dir: &Path,
) -> Result<BedrockBackup> {
    let normalized_label = validate_backup_label(&label)?;
    let normalized_installation_id = installation_id.and_then(|raw| {
        let trimmed = raw.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    });

    let (source_dir, extra_user_dirs) = match normalized_installation_id {
        None => {
            ensure_com_mojang_ancestors_not_reparse(live_com_mojang_dir)?;
            let extra_users = discover_existing_live_gdk_user_dirs(live_com_mojang_dir)?;
            if !live_com_mojang_dir.exists() && extra_users.is_empty() {
                return Err(BedrockError::DataDirMissing(
                    "No com.mojang folder was found yet. Launch Minecraft Bedrock Edition once before backing up."
                        .to_string(),
                ));
            }
            (live_com_mojang_dir.to_path_buf(), extra_users)
        }
        Some(ref inst_id) => {
            let mut conn = pool.acquire().await?;
            let inst = fetch_installation(&mut conn, inst_id).await?;
            drop(conn);

            let (channel, format) = resolve_installation_target(pool, &inst).await;
            let active_id =
                get_active_synced_installation_id_for_channel_and_format(pool, channel, format)
                    .await?;
            if active_id.as_deref() == Some(inst_id.as_str()) {
                let extra_users = discover_existing_live_gdk_user_dirs(live_com_mojang_dir)?;
                if live_com_mojang_dir.exists() || !extra_users.is_empty() {
                    ensure_com_mojang_ancestors_not_reparse(live_com_mojang_dir)?;
                    (live_com_mojang_dir.to_path_buf(), extra_users)
                } else {
                    let profile_dir = installation_com_mojang_dir(paths, &inst.directory_name)?;
                    let profile_users = if format == BedrockPackageFormat::GdkMsixvc {
                        discover_profile_gdk_user_dirs(paths, &inst.directory_name)?
                    } else {
                        Vec::new()
                    };
                    if !profile_dir.exists() && profile_users.is_empty() {
                        return Err(BedrockError::DataDirMissing(format!(
                            "Installation '{}' does not have any com.mojang data to back up yet.",
                            inst.name
                        )));
                    }
                    (profile_dir, profile_users)
                }
            } else {
                let profile_dir = installation_com_mojang_dir(paths, &inst.directory_name)?;
                let profile_users = if format == BedrockPackageFormat::GdkMsixvc {
                    discover_profile_gdk_user_dirs(paths, &inst.directory_name)?
                } else {
                    Vec::new()
                };
                if !profile_dir.exists() && profile_users.is_empty() {
                    return Err(BedrockError::DataDirMissing(format!(
                        "Installation '{}' does not have any com.mojang data to back up yet.",
                        inst.name
                    )));
                }
                (profile_dir, profile_users)
            }
        }
    };

    let buffer_bytes = clamp_buffer_bytes(settings.download_buffer_bytes);
    let backups_dir = resolve_backups_root(paths, settings)?;
    create_backup_archive_and_record(
        pool,
        &backups_dir,
        &source_dir,
        extra_user_dirs,
        normalized_installation_id,
        normalized_label,
        buffer_bytes,
        None,
    )
    .await
}

pub async fn restore_com_mojang_backup(state: &BedrockState, backup_id: &str) -> Result<()> {
    let _guard = state.launch_lock.try_lock().map_err(|_| {
        BedrockError::IoLocked(
            "Another Bedrock launch, backup, or restore operation is already in progress"
                .to_string(),
        )
    })?;

    if is_bedrock_running_async().await {
        return Err(BedrockError::GameAlreadyRunning(
            "Close Minecraft Bedrock Edition before restoring a com.mojang backup".to_string(),
        ));
    }

    let (db, paths) = {
        let storage = state.storage_read().await?;
        (storage.db.clone(), storage.paths.clone())
    };
    let settings = crate::settings::get_settings(db.pool()).await?;
    let backup = fetch_backup(db.pool(), backup_id).await?;
    let live_dir = match backup.installation_id.as_deref() {
        Some(inst_id) => match find_installation_optional(db.pool(), inst_id).await? {
            Some(inst) => {
                let (channel, format) = resolve_installation_target(db.pool(), &inst).await;
                resolve_active_com_mojang_dir_for_channel(channel, format)?
            }
            None => detect_live_backup_root_dir_async().await?,
        },
        None => detect_live_backup_root_dir_async().await?,
    };
    restore_com_mojang_backup_with_live_dir(
        db.pool(),
        &paths,
        &settings,
        backup_id,
        &live_dir,
    )
    .await
}

pub async fn restore_com_mojang_backup_with_live_dir(
    pool: &SqlitePool,
    paths: &BedrockPaths,
    settings: &BedrockSettings,
    backup_id: &str,
    live_com_mojang_dir: &Path,
) -> Result<()> {
    let backup = fetch_backup(pool, backup_id).await?;
    validate_no_parent_traversal(&backup.archive_path)?;

    let backups_dir = resolve_backups_root(paths, settings)?;
    ensure_not_reparse_if_exists(&backups_dir)?;
    let archive_path = PathBuf::from(&backup.archive_path);
    if !is_strict_child_of(&archive_path, &backups_dir) {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Backup archive '{}' is outside the backups directory",
            archive_path.display()
        )));
    }

    let archive_meta = tokio::fs::symlink_metadata(to_windows_long_path(&archive_path))
        .await
        .map_err(|err| map_data_io_error(&archive_path, err))?;
    if is_reparse_point_or_symlink(&archive_meta) || !archive_meta.is_file() {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Backup archive '{}' must be a regular file",
            archive_path.display()
        )));
    }

    let (target_dir, gdk_users_restore) = match backup.installation_id {
        None => {
            let users_target = gdk_users_dir_from_shared_com_mojang(live_com_mojang_dir)
                .map(GdkUsersRestoreTarget::LiveUsersDir);
            (live_com_mojang_dir.to_path_buf(), users_target)
        }
        Some(ref inst_id) => match find_installation_optional(pool, inst_id).await? {
            Some(inst) => {
                let (channel, format) = resolve_installation_target(pool, &inst).await;
                let active_id =
                    get_active_synced_installation_id_for_channel_and_format(pool, channel, format)
                        .await?;
                if active_id.as_deref() == Some(inst_id.as_str()) {
                    let users_target = gdk_users_dir_from_shared_com_mojang(live_com_mojang_dir)
                        .map(GdkUsersRestoreTarget::LiveUsersDir);
                    (live_com_mojang_dir.to_path_buf(), users_target)
                } else {
                    let profile_users = (format == BedrockPackageFormat::GdkMsixvc)
                        .then(|| installation_gdk_users_dir(paths, &inst.directory_name))
                        .transpose()?
                        .map(GdkUsersRestoreTarget::ProfileGdkUsersDir);
                    (
                        installation_com_mojang_dir(paths, &inst.directory_name)?,
                        profile_users,
                    )
                }
            }
            None => {
                let users_target = gdk_users_dir_from_shared_com_mojang(live_com_mojang_dir)
                    .map(GdkUsersRestoreTarget::LiveUsersDir);
                (live_com_mojang_dir.to_path_buf(), users_target)
            }
        },
    };
    if target_dir == live_com_mojang_dir || gdk_users_restore.is_some() {
        ensure_com_mojang_ancestors_not_reparse(&target_dir)?;
    }

    let buffer_bytes = clamp_buffer_bytes(settings.download_buffer_bytes);
    tokio::task::spawn_blocking(move || {
        restore_zip_streaming_with_extras(&archive_path, &target_dir, gdk_users_restore, buffer_bytes)
    })
    .await
    .map_err(|err| BedrockError::WinRtError(format!("Restore worker failed: {err}")))?
}

pub async fn list_backups(
    pool: &SqlitePool,
    installation_id: Option<String>,
) -> Result<Vec<BedrockBackup>> {
    let filter = installation_id.and_then(|raw| {
        let trimmed = raw.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    });

    let rows = match filter {
        Some(ref inst_id) => {
            sqlx::query(
                "SELECT id, installation_id, label, archive_path, size_bytes, created_at
                 FROM bedrock_backups
                 WHERE installation_id = ?
                 ORDER BY created_at DESC, rowid DESC",
            )
            .bind(inst_id)
            .fetch_all(pool)
            .await?
        }
        None => {
            sqlx::query(
                "SELECT id, installation_id, label, archive_path, size_bytes, created_at
                 FROM bedrock_backups
                 ORDER BY created_at DESC, rowid DESC",
            )
            .fetch_all(pool)
            .await?
        }
    };

    rows.into_iter().map(row_to_backup).collect()
}

pub(crate) fn pick_active_installation_folder(
    format: BedrockPackageFormat,
    gdk_users_dir: Option<&Path>,
    gdk_shared_dir: Option<&Path>,
    uwp_live_dir: Option<&Path>,
) -> Result<Option<PathBuf>> {
    match format {
        BedrockPackageFormat::GdkMsixvc => {
            if let Some(users_dir) = gdk_users_dir {
                let existing_users: Vec<(String, PathBuf)> =
                    discover_gdk_user_com_mojang_dirs(users_dir)?
                        .into_iter()
                        .filter(|(_, p)| p.is_dir())
                        .collect();
                if existing_users.len() == 1 {
                    return Ok(Some(existing_users[0].1.clone()));
                }
                if existing_users.len() > 1 {
                    return Ok(Some(users_dir.to_path_buf()));
                }
            }
            if let Some(shared) = gdk_shared_dir
                && shared.is_dir()
            {
                return Ok(Some(shared.to_path_buf()));
            }
            Ok(None)
        }
        BedrockPackageFormat::UwpAppx => Ok(uwp_live_dir
            .filter(|dir| dir.is_dir())
            .map(|dir| dir.to_path_buf())),
    }
}

pub async fn resolve_data_folder_target(
    pool: &SqlitePool,
    paths: &BedrockPaths,
    target: &str,
) -> Result<(PathBuf, bool)> {
    let trimmed = target.trim();
    match trimmed {
        "root" => Ok((paths.root().to_path_buf(), true)),
        "backups" => {
            let settings = crate::settings::get_settings(pool).await?;
            Ok((resolve_backups_root(paths, &settings)?, true))
        }
        "versions" => {
            let settings = crate::settings::get_settings(pool).await?;
            Ok((crate::downloader::resolve_versions_root(paths, &settings)?, true))
        }
        "com_mojang" => Ok((detect_live_com_mojang_dir_async().await?, false)),
        other => {
            let Some(inst_id) = other.strip_prefix("installation:") else {
                return Err(BedrockError::InvalidPathOrTraversal(format!(
                    "Unsupported data folder target '{other}'"
                )));
            };
            if inst_id.is_empty()
                || inst_id.contains('\0')
                || inst_id.contains('/')
                || inst_id.contains('\\')
                || inst_id.contains(':')
                || inst_id.contains("..")
            {
                return Err(BedrockError::InvalidPathOrTraversal(format!(
                    "Invalid installation target '{other}'"
                )));
            }
            let mut conn = pool.acquire().await?;
            let inst = fetch_installation(&mut conn, inst_id).await?;
            drop(conn);
            let (channel, format) = resolve_installation_target(pool, &inst).await;
            let active_id =
                get_active_synced_installation_id_for_channel_and_format(pool, channel, format)
                    .await?;
            if active_id.as_deref() == Some(inst.id.as_str()) {
                let gdk_users_dir = default_gdk_users_dir_for_channel(channel).ok();
                let gdk_shared_dir = default_gdk_com_mojang_dir_for_channel(channel).ok();
                let uwp_live_dir = default_uwp_com_mojang_dir_for_channel(channel).ok();
                if let Some(active_dir) = pick_active_installation_folder(
                    format,
                    gdk_users_dir.as_deref(),
                    gdk_shared_dir.as_deref(),
                    uwp_live_dir.as_deref(),
                )? {
                    return Ok((active_dir, false));
                }
            }
            if format == BedrockPackageFormat::GdkMsixvc
                && !discover_profile_gdk_user_dirs(paths, &inst.directory_name)?.is_empty()
            {
                let inst_dir = paths.installations_dir().join(&inst.directory_name);
                ensure_not_reparse_if_exists(&inst_dir)?;
                return Ok((inst_dir, true));
            }
            let dir = installation_com_mojang_dir(paths, &inst.directory_name)?;
            Ok((dir, true))
        }
    }
}

pub async fn open_data_folder(
    pool: &SqlitePool,
    paths: &BedrockPaths,
    target: &str,
) -> Result<()> {
    let (resolved, auto_create) = resolve_data_folder_target(pool, paths, target).await?;
    let to_open = if auto_create {
        ensure_not_reparse_if_exists(&resolved)?;
        tokio::fs::create_dir_all(&resolved)
            .await
            .map_err(|err| map_data_io_error(&resolved, err))?;
        resolved
    } else if target.trim() == "com_mojang" {
        ensure_live_com_mojang_not_reparse(&resolved)?;
        if let Some(parent) = resolved.parent() {
            ensure_not_reparse_if_exists(parent)?;
        }
        if resolved.is_dir() {
            resolved
        } else if let Some(parent) = resolved.parent()
            && parent.is_dir()
        {
            parent.to_path_buf()
        } else if let Some(alt_dir) = [
            default_gdk_com_mojang_dir_for_channel(BedrockChannel::Release).ok(),
            default_uwp_com_mojang_dir_for_channel(BedrockChannel::Release).ok(),
            default_gdk_com_mojang_dir_for_channel(BedrockChannel::Preview).ok(),
            default_uwp_com_mojang_dir_for_channel(BedrockChannel::Preview).ok(),
        ]
            .into_iter()
            .flatten()
            .find(|candidate| candidate != &resolved && candidate.is_dir())
        {
            ensure_live_com_mojang_not_reparse(&alt_dir)?;
            alt_dir
        } else {
            return Err(BedrockError::DataDirMissing(
                "Minecraft Bedrock com.mojang folder does not exist yet. Launch the game at least once first."
                    .to_string(),
            ));
        }
    } else if resolved.is_dir() {
        ensure_not_reparse_if_exists(&resolved)?;
        resolved
    } else {
        return Err(BedrockError::DataDirMissing(format!(
            "Target directory '{}' does not exist",
            resolved.display()
        )));
    };

    tokio::task::spawn_blocking(move || {
        open::that_detached(&to_open).map_err(|err| {
            BedrockError::WinRtError(format!(
                "Failed to open folder '{}': {err}",
                to_open.display()
            ))
        })
    })
    .await
    .map_err(|err| BedrockError::WinRtError(format!("Open folder worker failed: {err}")))?
}

pub(crate) async fn flush_live_com_mojang_to_installation(
    pool: &SqlitePool,
    paths: &BedrockPaths,
    installation: &BedrockInstallation,
    matched_keys: &[String],
) -> Result<()> {
    let mut targets = Vec::new();
    for key in matched_keys {
        let target = match key.as_str() {
            KEY_ACTIVE_SYNCED_UWP_INSTALLATION_ID => {
                (BedrockChannel::Release, BedrockPackageFormat::UwpAppx)
            }
            KEY_ACTIVE_SYNCED_GDK_INSTALLATION_ID => {
                (BedrockChannel::Release, BedrockPackageFormat::GdkMsixvc)
            }
            KEY_ACTIVE_SYNCED_PREVIEW_UWP_INSTALLATION_ID => {
                (BedrockChannel::Preview, BedrockPackageFormat::UwpAppx)
            }
            KEY_ACTIVE_SYNCED_PREVIEW_GDK_INSTALLATION_ID => {
                (BedrockChannel::Preview, BedrockPackageFormat::GdkMsixvc)
            }
            _ => resolve_installation_target(pool, installation).await,
        };
        if !targets.contains(&target) {
            targets.push(target);
        }
    }

    let settings = crate::settings::get_settings(pool).await?;
    let buffer_bytes = clamp_buffer_bytes(settings.download_buffer_bytes);

    for (channel, format) in targets {
        let Ok(live_dir) = resolve_active_com_mojang_dir_for_channel(channel, format) else {
            continue;
        };
        flush_live_target_to_installation(paths, installation, &live_dir, format, buffer_bytes)
            .await?;
    }

    Ok(())
}

pub(crate) async fn flush_live_target_to_installation(
    paths: &BedrockPaths,
    installation: &BedrockInstallation,
    live_dir: &Path,
    format: BedrockPackageFormat,
    buffer_bytes: usize,
) -> Result<()> {
    let profile_dir = installation_com_mojang_dir(paths, &installation.directory_name)?;
    let check_dir = live_dir.to_path_buf();
    let has_entries = tokio::task::spawn_blocking(move || -> Result<bool> {
        ensure_live_com_mojang_not_reparse(&check_dir)?;
        dir_has_entries(&check_dir)
    })
    .await
    .map_err(|err| BedrockError::WinRtError(format!("Directory inspection worker failed: {err}")))??;
    if has_entries {
        stage_and_swap_copy(live_dir, &profile_dir, buffer_bytes, None).await?;
    }
    if format == BedrockPackageFormat::GdkMsixvc
        && let Some(users_dir) = gdk_users_dir_from_shared_com_mojang(live_dir)
    {
        let user_dirs = tokio::task::spawn_blocking(move || {
            discover_gdk_user_com_mojang_dirs(&users_dir)
        })
        .await
        .map_err(|err| {
            BedrockError::WinRtError(format!("GDK user discovery worker failed: {err}"))
        })??;
        for (uid, user_live_dir) in user_dirs {
            let check_user = user_live_dir.clone();
            let user_has_entries = tokio::task::spawn_blocking(move || -> Result<bool> {
                ensure_live_com_mojang_not_reparse(&check_user)?;
                dir_has_entries(&check_user)
            })
            .await
            .map_err(|err| {
                BedrockError::WinRtError(format!("Directory inspection worker failed: {err}"))
            })??;
            if user_has_entries {
                let profile_user_dir = installation_gdk_user_com_mojang_dir(
                    paths,
                    &installation.directory_name,
                    &uid,
                )?;
                stage_and_swap_copy(&user_live_dir, &profile_user_dir, buffer_bytes, None).await?;
            }
        }
    }
    Ok(())
}

enum GdkUsersRestoreTarget {
    LiveUsersDir(PathBuf),
    ProfileGdkUsersDir(PathBuf),
}

pub(crate) struct CommittedSwaps {
    entries: Vec<(PathBuf, Option<PathBuf>)>,
}

impl CommittedSwaps {
    pub(crate) fn finalize(mut self) {
        for (_, rb) in self.entries.drain(..) {
            if let Some(rb_path) = rb
                && let Err(err) = std::fs::remove_dir_all(to_windows_long_path(&rb_path))
            {
                tracing::warn!(
                    "Failed to clean up rollback directory '{}': {err}",
                    rb_path.display()
                );
            }
        }
    }

    pub(crate) fn rollback(mut self) {
        rollback_committed_entries(&mut self.entries);
    }
}

fn rollback_committed_entries(entries: &mut Vec<(PathBuf, Option<PathBuf>)>) {
    for (dest, rb) in entries.drain(..).rev() {
        let long_dest = to_windows_long_path(&dest);
        let revert_path = if std::fs::symlink_metadata(&long_dest).is_ok() {
            if let Some(parent) = dest.parent() {
                let candidate = parent.join(format!(".revert-{}", Uuid::new_v4()));
                let long_candidate = to_windows_long_path(&candidate);
                match std::fs::rename(&long_dest, &long_candidate) {
                    Ok(()) => Some(candidate),
                    Err(err) => {
                        tracing::warn!(
                            "Failed to move reverted directory '{}' aside ({err}); attempting removal",
                            dest.display()
                        );
                        if let Err(rm_err) = std::fs::remove_dir_all(&long_dest) {
                            tracing::warn!(
                                "Failed to remove '{}' during rollback: {rm_err}",
                                dest.display()
                            );
                        }
                        None
                    }
                }
            } else {
                None
            }
        } else {
            None
        };

        if let Some(rb_path) = rb {
            let long_rb = to_windows_long_path(&rb_path);
            if let Err(restore_err) = std::fs::rename(&long_rb, &long_dest) {
                tracing::warn!(
                    "Failed to restore rollback directory '{}' to '{}': {restore_err}",
                    rb_path.display(),
                    dest.display()
                );
                continue;
            }
        }

        if let Some(rev) = revert_path
            && let Err(rm_err) = std::fs::remove_dir_all(to_windows_long_path(&rev))
        {
            tracing::warn!(
                "Failed to clean up revert staging directory '{}': {rm_err}",
                rev.display()
            );
        }
    }
}

pub(crate) fn commit_staged_swaps(swaps: &[(PathBuf, PathBuf)]) -> Result<CommittedSwaps> {
    for (staged, destination) in swaps {
        let long_staged = to_windows_long_path(staged);
        let staged_meta =
            std::fs::symlink_metadata(&long_staged).map_err(|err| map_data_io_error(staged, err))?;
        if is_reparse_point_or_symlink(&staged_meta) || !staged_meta.is_dir() {
            return Err(BedrockError::InvalidPathOrTraversal(format!(
                "Staged directory '{}' must be a regular directory",
                staged.display()
            )));
        }
        let parent = destination.parent().ok_or_else(|| {
            BedrockError::InvalidPathOrTraversal(format!(
                "Destination '{}' has no parent directory",
                destination.display()
            ))
        })?;
        ensure_dir_ready(parent)?;
        match std::fs::symlink_metadata(to_windows_long_path(destination)) {
            Ok(meta) => {
                if is_reparse_point_or_symlink(&meta) {
                    return Err(BedrockError::InvalidPathOrTraversal(format!(
                        "Refusing to replace symlink or reparse point '{}'",
                        destination.display()
                    )));
                }
                if !meta.is_dir() {
                    return Err(BedrockError::InvalidPathOrTraversal(format!(
                        "Expected directory at '{}'",
                        destination.display()
                    )));
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => return Err(map_data_io_error(destination, err)),
        }
    }

    let mut entries: Vec<(PathBuf, Option<PathBuf>)> = Vec::with_capacity(swaps.len());
    for (staged, destination) in swaps {
        let long_staged = to_windows_long_path(staged);
        let long_destination = to_windows_long_path(destination);
        let parent = destination.parent().ok_or_else(|| {
            BedrockError::InvalidPathOrTraversal(format!(
                "Destination '{}' has no parent directory",
                destination.display()
            ))
        })?;

        let rollback_path = match std::fs::symlink_metadata(&long_destination) {
            Ok(_) => {
                let rb = parent.join(format!(".rollback-{}", Uuid::new_v4()));
                if let Err(err) = std::fs::rename(&long_destination, to_windows_long_path(&rb)) {
                    rollback_committed_entries(&mut entries);
                    return Err(map_rename_io_error(destination, err));
                }
                Some(rb)
            }
            Err(err) if err.kind() == ErrorKind::NotFound => None,
            Err(err) => {
                rollback_committed_entries(&mut entries);
                return Err(map_data_io_error(destination, err));
            }
        };

        if let Err(err) = std::fs::rename(&long_staged, &long_destination) {
            if let Some(ref rb) = rollback_path
                && let Err(restore_err) =
                    std::fs::rename(to_windows_long_path(rb), &long_destination)
            {
                tracing::warn!(
                    "Failed to restore rollback directory '{}' to '{}': {restore_err}",
                    rb.display(),
                    destination.display()
                );
            }
            rollback_committed_entries(&mut entries);
            return Err(map_rename_io_error(destination, err));
        }

        entries.push((destination.clone(), rollback_path));
    }

    Ok(CommittedSwaps { entries })
}

async fn commit_staged_swaps_async(
    staged_items: &mut [(PathBuf, PathBuf, CleanupDirGuard)],
) -> Result<CommittedSwaps> {
    let swaps: Vec<(PathBuf, PathBuf)> = staged_items
        .iter()
        .map(|(staged, dest, _)| (staged.clone(), dest.clone()))
        .collect();
    let committed = tokio::task::spawn_blocking(move || commit_staged_swaps(&swaps))
        .await
        .map_err(|err| BedrockError::WinRtError(format!("Directory commit worker failed: {err}")))??;
    for (_, _, guard) in staged_items.iter_mut() {
        guard.disarm();
    }
    Ok(committed)
}

async fn finalize_swaps_async(committed: CommittedSwaps) {
    if let Err(err) = tokio::task::spawn_blocking(move || committed.finalize()).await {
        tracing::warn!("Finalize swaps worker failed: {err}");
    }
}

async fn rollback_swaps_async(committed: CommittedSwaps) {
    if let Err(err) = tokio::task::spawn_blocking(move || committed.rollback()).await {
        tracing::warn!("Rollback swaps worker failed: {err}");
    }
}

fn progress_slice(range_start: u8, range_end: u8, index: u8, total: u8) -> (u8, u8) {
    let span = u16::from(range_end.saturating_sub(range_start));
    let denom = u16::from(total.max(1));
    let start = range_start.saturating_add(((span * u16::from(index)) / denom) as u8);
    let end = range_start.saturating_add(((span * u16::from(index.saturating_add(1))) / denom) as u8);
    (start, end.max(start).min(range_end))
}

fn discover_existing_live_gdk_user_dirs(
    live_com_mojang_dir: &Path,
) -> Result<Vec<(String, PathBuf)>> {
    Ok(gdk_users_dir_from_shared_com_mojang(live_com_mojang_dir)
        .map(|users_dir| discover_gdk_user_com_mojang_dirs(&users_dir))
        .transpose()?
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, dir)| dir.is_dir())
        .collect())
}

async fn create_backup_archive_and_record(
    pool: &SqlitePool,
    backups_dir: &Path,
    source_dir: &Path,
    extra_user_dirs: Vec<(String, PathBuf)>,
    installation_id: Option<String>,
    label: String,
    buffer_bytes: usize,
    progress_range: Option<(ProgressCallback, u8, u8)>,
) -> Result<BedrockBackup> {
    tokio::fs::create_dir_all(to_windows_long_path(backups_dir))
        .await
        .map_err(|err| map_data_io_error(backups_dir, err))?;
    ensure_not_reparse_if_exists(backups_dir)?;

    let source_for_est = source_dir.to_path_buf();
    let extras_for_est = extra_user_dirs.clone();
    let backups_for_space = backups_dir.to_path_buf();
    let (source_estimate, free_bytes) = tokio::task::spawn_blocking(move || -> Result<_> {
        let mut estimate = if source_for_est.is_dir() {
            estimate_dir_bytes(&source_for_est)?
        } else {
            0
        };
        for (_, user_dir) in &extras_for_est {
            if user_dir.is_dir() {
                estimate = estimate.saturating_add(estimate_dir_bytes(user_dir)?);
            }
        }
        let free = find_free_disk_bytes_opt(&backups_for_space);
        Ok((estimate, free))
    })
    .await
    .map_err(|err| BedrockError::WinRtError(format!("Backup preflight worker failed: {err}")))??;
    let required_bytes = source_estimate.max(MIN_BACKUP_FREE_DISK_BYTES);
    if let Some(free) = free_bytes
        && free < required_bytes
    {
        return Err(BedrockError::InsufficientDiskSpace(format!(
            "At least {required_bytes} bytes free are required for backup, found {free}"
        )));
    }

    let id = Uuid::new_v4().to_string();
    let short_id: String = id.chars().take(8).collect();
    let timestamp = Utc::now().format("%Y%m%dT%H%M%SZ");
    let final_path = backups_dir.join(format!("backup-{timestamp}-{short_id}.zip"));
    let part_path = backups_dir.join(format!("backup-{timestamp}-{short_id}.zip.part"));

    let src_owned = source_dir.to_path_buf();
    let part_owned = part_path.clone();
    let final_owned = final_path.clone();

    let size_u64 = tokio::task::spawn_blocking(move || {
        let scaler = progress_range.map(|(cb, start, end)| {
            ProgressScaler::new(Some(cb), start, end, source_estimate)
        });
        write_zip_streaming_with_extras(
            &src_owned,
            &extra_user_dirs,
            &part_owned,
            &final_owned,
            buffer_bytes,
            scaler,
        )
    })
    .await
    .map_err(|err| BedrockError::WinRtError(format!("Backup worker failed: {err}")))??;

    let backup = BedrockBackup {
        id,
        installation_id,
        label,
        archive_path: final_path.to_string_lossy().into_owned(),
        size_bytes: i64::try_from(size_u64).unwrap_or(i64::MAX),
        created_at: Utc::now().to_rfc3339(),
    };

    let insert_result = sqlx::query(
        "INSERT INTO bedrock_backups (id, installation_id, label, archive_path, size_bytes, created_at)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&backup.id)
    .bind(&backup.installation_id)
    .bind(&backup.label)
    .bind(&backup.archive_path)
    .bind(backup.size_bytes)
    .bind(&backup.created_at)
    .execute(pool)
    .await;

    if let Err(err) = insert_result {
        if let Err(rm_err) = tokio::fs::remove_file(&final_path).await {
            tracing::warn!(
                "Failed to clean up backup file '{}' after DB insert error: {rm_err}",
                final_path.display()
            );
        }
        return Err(BedrockError::from(err));
    }

    Ok(backup)
}

fn append_dir_to_zip<W: Write + std::io::Seek>(
    writer: &mut ZipWriter<W>,
    source_dir: &Path,
    zip_prefix: Option<&str>,
    part_path: &Path,
    buffer: &mut [u8],
    archived_bytes: &mut u64,
    progress: &mut Option<ProgressScaler>,
) -> Result<()> {
    let src_meta = std::fs::symlink_metadata(to_windows_long_path(source_dir))
        .map_err(|err| map_data_io_error(source_dir, err))?;
    if is_reparse_point_or_symlink(&src_meta) || !src_meta.is_dir() {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Backup source '{}' must be a regular directory",
            source_dir.display()
        )));
    }

    let mut stack = vec![source_dir.to_path_buf()];
    while let Some(current_dir) = stack.pop() {
        let read_dir = std::fs::read_dir(to_windows_long_path(&current_dir))
            .map_err(|err| map_data_io_error(&current_dir, err))?;
        for item in read_dir {
            let entry = item.map_err(|err| map_data_io_error(&current_dir, err))?;
            let entry_path = current_dir.join(entry.file_name());
            let long_entry = to_windows_long_path(&entry_path);
            let entry_meta = std::fs::symlink_metadata(&long_entry)
                .map_err(|err| map_data_io_error(&entry_path, err))?;
            if is_reparse_point_or_symlink(&entry_meta) {
                return Err(BedrockError::InvalidPathOrTraversal(format!(
                    "Refusing to archive symlink or reparse point '{}'. Remove the symlink or replace it with a real folder/file inside your external world or pack.",
                    entry_path.display()
                )));
            }

            let rel = relative_zip_path(source_dir, &entry_path)?;
            let zip_rel = match zip_prefix {
                Some(prefix) => format!("{prefix}/{rel}"),
                None => rel,
            };
            if entry_meta.is_dir() {
                let dir_options =
                    SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
                writer
                    .add_directory(format!("{zip_rel}/"), dir_options)
                    .map_err(|err| zip_write_error(part_path, err))?;
                stack.push(entry_path);
            } else if entry_meta.is_file() {
                let options = SimpleFileOptions::default()
                    .compression_method(CompressionMethod::Deflated)
                    .large_file(entry_meta.len() >= u32::MAX as u64);
                writer
                    .start_file(&zip_rel, options)
                    .map_err(|err| zip_write_error(part_path, err))?;

                let mut src_file = File::open(&long_entry)
                    .map_err(|err| map_data_io_error(&entry_path, err))?;
                loop {
                    let read_len = src_file
                        .read(buffer)
                        .map_err(|err| map_data_io_error(&entry_path, err))?;
                    if read_len == 0 {
                        break;
                    }
                    writer
                        .write_all(&buffer[..read_len])
                        .map_err(|err| map_data_io_error(part_path, err))?;
                    *archived_bytes = archived_bytes.saturating_add(read_len as u64);
                    if let Some(scaler) = progress.as_mut() {
                        scaler.update(*archived_bytes);
                    }
                }
            }
        }
    }
    Ok(())
}

fn write_zip_streaming_with_extras(
    source_dir: &Path,
    extra_user_dirs: &[(String, PathBuf)],
    part_path: &Path,
    final_path: &Path,
    buffer_bytes: usize,
    mut progress: Option<ProgressScaler>,
) -> Result<u64> {
    let mut file_guard = CleanupFileGuard::new(part_path.to_path_buf());
    let out_file = File::create(to_windows_long_path(part_path))
        .map_err(|err| map_data_io_error(part_path, err))?;
    let clamped = buffer_bytes
        .clamp(MIN_DOWNLOAD_BUFFER_BYTES as usize, MAX_DOWNLOAD_BUFFER_BYTES as usize);
    let mut writer = ZipWriter::new(BufWriter::with_capacity(clamped, out_file));

    let mut buffer = vec![0_u8; clamped];
    let mut archived_bytes: u64 = 0;

    if source_dir.is_dir() {
        append_dir_to_zip(
            &mut writer,
            source_dir,
            None,
            part_path,
            &mut buffer,
            &mut archived_bytes,
            &mut progress,
        )?;
    }
    for (uid, user_dir) in extra_user_dirs {
        if user_dir.is_dir() {
            validate_directory_name(uid)?;
            let prefix = format!("{GDK_USERS_ZIP_PREFIX}/{uid}");
            append_dir_to_zip(
                &mut writer,
                user_dir,
                Some(&prefix),
                part_path,
                &mut buffer,
                &mut archived_bytes,
                &mut progress,
            )?;
        }
    }

    let mut finished = writer
        .finish()
        .map_err(|err| zip_write_error(part_path, err))?;
    finished
        .flush()
        .map_err(|err| map_data_io_error(part_path, err))?;
    let out_file = finished
        .into_inner()
        .map_err(|err| map_data_io_error(part_path, err.into_error()))?;
    out_file
        .sync_all()
        .map_err(|err| map_data_io_error(part_path, err))?;
    let size_bytes = out_file
        .metadata()
        .map_err(|err| map_data_io_error(part_path, err))?
        .len();
    drop(out_file);

    std::fs::rename(
        to_windows_long_path(part_path),
        to_windows_long_path(final_path),
    )
    .map_err(|err| map_rename_io_error(final_path, err))?;
    file_guard.disarm();
    if let Some(scaler) = progress {
        scaler.finish();
    }
    Ok(size_bytes)
}

fn restore_zip_streaming_with_extras(
    archive_path: &Path,
    target_dir: &Path,
    gdk_users_restore: Option<GdkUsersRestoreTarget>,
    buffer_bytes: usize,
) -> Result<()> {
    let target_parent = target_dir.parent().ok_or_else(|| {
        BedrockError::InvalidPathOrTraversal(format!(
            "Restore target '{}' has no parent directory",
            target_dir.display()
        ))
    })?;
    if gdk_users_restore.is_some() {
        ensure_com_mojang_ancestors_not_reparse(target_dir)?;
    }
    ensure_dir_ready(target_parent)?;
    ensure_not_reparse_if_exists(target_dir)?;

    let archive_file = File::open(to_windows_long_path(archive_path))
        .map_err(|err| map_data_io_error(archive_path, err))?;
    let archive_reader = BufReader::with_capacity(256 * 1024, archive_file);
    let mut archive = ZipArchive::new(archive_reader).map_err(|err| {
        BedrockError::InvalidPathOrTraversal(format!(
            "Failed to open backup archive '{}': {err}",
            archive_path.display()
        ))
    })?;

    if archive.len() > MAX_RESTORE_ENTRIES {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Backup archive contains too many entries ({}, max {MAX_RESTORE_ENTRIES})",
            archive.len()
        )));
    }

    let mut declared_bytes: u64 = 0;
    let mut seen_uids: HashMap<String, String> = HashMap::new();
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index).map_err(|err| {
            BedrockError::InvalidPathOrTraversal(format!(
                "Failed to inspect backup entry {index}: {err}"
            ))
        })?;
        let raw_name = entry
            .name()
            .map_err(|err| {
                BedrockError::ZipSlipDetected(format!(
                    "Backup entry {index} has invalid filename encoding: {err}"
                ))
            })?
            .into_owned();
        validate_zip_entry_name(&raw_name)?;
        if entry.is_symlink() {
            return Err(BedrockError::ZipSlipDetected(format!(
                "Backup entry '{raw_name}' is a symbolic link"
            )));
        }
        let relative = entry.enclosed_name().ok_or_else(|| {
            BedrockError::ZipSlipDetected(format!(
                "Backup entry '{raw_name}' attempts to escape destination root"
            ))
        })?;
        let mut comps = relative.components();
        if comps.next().and_then(|c| c.as_os_str().to_str()) == Some(GDK_USERS_ZIP_PREFIX) {
            if gdk_users_restore.is_none() {
                return Err(BedrockError::InvalidPathOrTraversal(
                    "Backup contains GDK per-user world data that cannot be restored into a non-GDK target".to_string(),
                ));
            }
            if let Some(uid_comp) = comps.next() {
                let uid = uid_comp.as_os_str().to_str().ok_or_else(|| {
                    BedrockError::ZipSlipDetected(format!(
                        "Backup entry '{raw_name}' contains non-UTF-8 GDK user ID"
                    ))
                })?;
                validate_directory_name(uid)?;
                if uid.eq_ignore_ascii_case("Shared") {
                    return Err(BedrockError::ZipSlipDetected(format!(
                        "Backup entry '{raw_name}' uses reserved 'Shared' user ID"
                    )));
                }
                let uid_key = uid.to_ascii_lowercase();
                if let Some(existing) = seen_uids.get(&uid_key)
                    && existing != uid
                {
                    return Err(BedrockError::ZipSlipDetected(format!(
                        "Backup archive contains conflicting GDK user IDs '{existing}' and '{uid}'"
                    )));
                }
                seen_uids.entry(uid_key).or_insert_with(|| uid.to_string());
            }
        }
        declared_bytes = declared_bytes.saturating_add(entry.size());
        if declared_bytes > MAX_UNCOMPRESSED_RESTORE_BYTES {
            return Err(BedrockError::InsufficientDiskSpace(format!(
                "Backup archive exceeds maximum allowed restore size of {MAX_UNCOMPRESSED_RESTORE_BYTES} bytes"
            )));
        }
    }

    let free_bytes = find_free_disk_bytes_opt(target_parent);
    let required = declared_bytes.saturating_add(RESTORE_HEADROOM_BYTES);
    if let Some(free) = free_bytes
        && free < required
    {
        return Err(BedrockError::InsufficientDiskSpace(format!(
            "Need at least {required} bytes free to restore backup, found {free}"
        )));
    }

    let staging_dir = target_parent.join(format!(".restoring-{}", Uuid::new_v4()));
    let long_staging_dir = to_windows_long_path(&staging_dir);
    std::fs::create_dir_all(&long_staging_dir)
        .map_err(|err| map_data_io_error(&staging_dir, err))?;
    let mut staging_guard = CleanupDirGuard::new(staging_dir.clone());
    let canonical_staging = std::fs::canonicalize(&long_staging_dir)
        .map_err(|err| map_data_io_error(&staging_dir, err))?;

    let clamped = buffer_bytes
        .clamp(MIN_DOWNLOAD_BUFFER_BYTES as usize, MAX_DOWNLOAD_BUFFER_BYTES as usize);
    let mut buffer = vec![0_u8; clamped];
    let mut verified_dirs: HashSet<PathBuf> = HashSet::new();
    let mut extracted_bytes: u64 = 0;
    let mut has_root_entries = false;
    let mut user_stagings: BTreeMap<String, (PathBuf, PathBuf, PathBuf, CleanupDirGuard)> =
        BTreeMap::new();

    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|err| {
            BedrockError::InvalidPathOrTraversal(format!(
                "Failed to read backup entry {index}: {err}"
            ))
        })?;
        let raw_name = entry
            .name()
            .map_err(|err| {
                BedrockError::ZipSlipDetected(format!(
                    "Backup entry {index} has invalid filename encoding: {err}"
                ))
            })?
            .into_owned();

        validate_zip_entry_name(&raw_name)?;
        if entry.is_symlink() {
            return Err(BedrockError::ZipSlipDetected(format!(
                "Backup entry '{raw_name}' is a symbolic link"
            )));
        }

        let relative = entry.enclosed_name().ok_or_else(|| {
            BedrockError::ZipSlipDetected(format!(
                "Backup entry '{raw_name}' attempts to escape destination root"
            ))
        })?;
        if relative.as_os_str().is_empty() {
            continue;
        }

        let mut comps = relative.components();
        let first_comp = comps.next().and_then(|c| c.as_os_str().to_str());
        let (base_staging, base_canon, entry_rel) = if first_comp == Some(GDK_USERS_ZIP_PREFIX) {
            let Some(ref users_target) = gdk_users_restore else {
                return Err(BedrockError::InvalidPathOrTraversal(
                    "Backup contains GDK per-user world data that cannot be restored into a non-GDK target".to_string(),
                ));
            };
            let uid = comps
                .next()
                .and_then(|c| c.as_os_str().to_str())
                .ok_or_else(|| {
                    BedrockError::ZipSlipDetected(format!(
                        "Backup entry '{raw_name}' is missing GDK user ID"
                    ))
                })?
                .to_string();
            validate_directory_name(&uid)?;
            if uid.eq_ignore_ascii_case("Shared") {
                return Err(BedrockError::ZipSlipDetected(format!(
                    "Backup entry '{raw_name}' uses reserved 'Shared' user ID"
                )));
            }
            let sub_rel: PathBuf = comps.map(|c| c.as_os_str()).collect();
            if sub_rel.as_os_str().is_empty() {
                continue;
            }
            let uid_key = uid.to_ascii_lowercase();
            if !user_stagings.contains_key(&uid_key) {
                let user_target_dir = match users_target {
                    GdkUsersRestoreTarget::LiveUsersDir(root) => {
                        ensure_not_reparse_if_exists(root)?;
                        if let Some(root_parent) = root.parent() {
                            ensure_not_reparse_if_exists(root_parent)?;
                        }
                        ensure_not_reparse_if_exists(&root.join(&uid))?;
                        root.join(&uid).join("games").join("com.mojang")
                    }
                    GdkUsersRestoreTarget::ProfileGdkUsersDir(root) => {
                        ensure_not_reparse_if_exists(root)?;
                        ensure_not_reparse_if_exists(&root.join(&uid))?;
                        root.join(&uid).join("com.mojang")
                    }
                };
                ensure_com_mojang_ancestors_not_reparse(&user_target_dir)?;
                let user_parent = user_target_dir.parent().ok_or_else(|| {
                    BedrockError::InvalidPathOrTraversal(format!(
                        "Restore target '{}' has no parent directory",
                        user_target_dir.display()
                    ))
                })?;
                ensure_dir_ready(user_parent)?;
                let u_staging = user_parent.join(format!(".restoring-{}", Uuid::new_v4()));
                let long_u_staging = to_windows_long_path(&u_staging);
                std::fs::create_dir_all(&long_u_staging)
                    .map_err(|err| map_data_io_error(&u_staging, err))?;
                let guard = CleanupDirGuard::new(u_staging.clone());
                let u_canon = std::fs::canonicalize(&long_u_staging)
                    .map_err(|err| map_data_io_error(&u_staging, err))?;
                user_stagings.insert(uid_key.clone(), (u_staging, u_canon, user_target_dir, guard));
            }
            let (u_staging, u_canon, _, _) = &user_stagings[&uid_key];
            (u_staging.clone(), u_canon.clone(), sub_rel)
        } else {
            has_root_entries = true;
            (staging_dir.clone(), canonical_staging.clone(), relative)
        };

        let out_path = base_staging.join(&entry_rel);
        if !out_path.starts_with(&base_staging) {
            return Err(BedrockError::ZipSlipDetected(format!(
                "Backup entry '{raw_name}' escaped staging directory"
            )));
        }

        if entry.is_dir() || raw_name.ends_with('/') || raw_name.ends_with('\\') {
            if !verified_dirs.contains(&out_path) {
                ensure_safe_dir_inside(&base_staging, &base_canon, &out_path, &raw_name)?;
                verified_dirs.insert(out_path);
            }
        } else {
            let parent = out_path.parent().ok_or_else(|| {
                BedrockError::ZipSlipDetected(format!(
                    "Backup entry '{raw_name}' has no parent directory"
                ))
            })?;
            if !verified_dirs.contains(parent) {
                ensure_safe_dir_inside(&base_staging, &base_canon, parent, &raw_name)?;
                verified_dirs.insert(parent.to_path_buf());
            }

            let long_out_path = to_windows_long_path(&out_path);
            if let Ok(existing_meta) = std::fs::symlink_metadata(&long_out_path)
                && is_reparse_point_or_symlink(&existing_meta)
            {
                return Err(BedrockError::ZipSlipDetected(format!(
                    "Target restore path for '{raw_name}' is a symlink or reparse point"
                )));
            }

            let mut out_file =
                File::create(&long_out_path).map_err(|err| map_data_io_error(&out_path, err))?;
            loop {
                let read_len = entry.read(&mut buffer).map_err(|err| {
                    BedrockError::InvalidPathOrTraversal(format!(
                        "Failed while extracting backup entry '{raw_name}': {err}"
                    ))
                })?;
                if read_len == 0 {
                    break;
                }
                extracted_bytes = extracted_bytes.saturating_add(read_len as u64);
                if extracted_bytes > MAX_UNCOMPRESSED_RESTORE_BYTES {
                    return Err(BedrockError::InsufficientDiskSpace(format!(
                        "Backup restore exceeded maximum allowed size of {MAX_UNCOMPRESSED_RESTORE_BYTES} bytes"
                    )));
                }
                out_file
                    .write_all(&buffer[..read_len])
                    .map_err(|err| map_data_io_error(&out_path, err))?;
            }
            out_file
                .flush()
                .map_err(|err| map_data_io_error(&out_path, err))?;
        }
    }

    let mut swaps: Vec<(PathBuf, PathBuf)> = Vec::new();
    let commit_root = has_root_entries || user_stagings.is_empty();
    if commit_root {
        swaps.push((staging_dir, target_dir.to_path_buf()));
    }
    for (u_staging, _, user_target_dir, _) in user_stagings.values() {
        swaps.push((u_staging.clone(), user_target_dir.clone()));
    }
    let committed = commit_staged_swaps(&swaps)?;
    if commit_root {
        staging_guard.disarm();
    }
    for (_, _, _, guard) in user_stagings.values_mut() {
        guard.disarm();
    }
    committed.finalize();
    Ok(())
}

async fn stage_dir_copy(
    src: &Path,
    dst: &Path,
    buffer_bytes: usize,
    progress_range: Option<(ProgressCallback, u8, u8)>,
) -> Result<(PathBuf, CleanupDirGuard)> {
    let src_owned = src.to_path_buf();
    let dst_owned = dst.to_path_buf();
    let staged = tokio::task::spawn_blocking(move || -> Result<PathBuf> {
        let parent = dst_owned.parent().ok_or_else(|| {
            BedrockError::InvalidPathOrTraversal(format!(
                "Destination '{}' has no parent directory",
                dst_owned.display()
            ))
        })?;
        ensure_dir_ready(parent)?;
        let staged = parent.join(format!(".staging-{}", Uuid::new_v4()));
        std::fs::create_dir_all(to_windows_long_path(&staged))
            .map_err(|err| map_data_io_error(&staged, err))?;
        let mut guard = CleanupDirGuard::new(staged.clone());
        let scaler = if let Some((cb, start, end)) = progress_range {
            let total_bytes = estimate_dir_bytes(&src_owned).unwrap_or(0);
            Some(ProgressScaler::new(Some(cb), start, end, total_bytes))
        } else {
            None
        };
        copy_dir_streaming_with_progress(&src_owned, &staged, buffer_bytes, scaler)?;
        guard.disarm();
        Ok(staged)
    })
    .await
    .map_err(|err| BedrockError::WinRtError(format!("Directory stage worker failed: {err}")))??;
    let guard = CleanupDirGuard::new(staged.clone());
    Ok((staged, guard))
}

async fn stage_empty_dir(dst: &Path) -> Result<(PathBuf, CleanupDirGuard)> {
    let dst_owned = dst.to_path_buf();
    let staged = tokio::task::spawn_blocking(move || -> Result<PathBuf> {
        let parent = dst_owned.parent().ok_or_else(|| {
            BedrockError::InvalidPathOrTraversal(format!(
                "Destination '{}' has no parent directory",
                dst_owned.display()
            ))
        })?;
        ensure_dir_ready(parent)?;
        let staged = parent.join(format!(".staging-{}", Uuid::new_v4()));
        std::fs::create_dir_all(to_windows_long_path(&staged))
            .map_err(|err| map_data_io_error(&staged, err))?;
        Ok(staged)
    })
    .await
    .map_err(|err| BedrockError::WinRtError(format!("Directory empty stage worker failed: {err}")))??;
    let guard = CleanupDirGuard::new(staged.clone());
    Ok((staged, guard))
}

async fn stage_and_swap_copy(
    src: &Path,
    dst: &Path,
    buffer_bytes: usize,
    progress_range: Option<(ProgressCallback, u8, u8)>,
) -> Result<()> {
    let (staged, guard) = stage_dir_copy(src, dst, buffer_bytes, progress_range).await?;
    let mut items = vec![(staged, dst.to_path_buf(), guard)];
    let committed = commit_staged_swaps_async(&mut items).await?;
    finalize_swaps_async(committed).await;
    Ok(())
}

async fn prune_auto_backups(
    pool: &SqlitePool,
    backups_dir: &Path,
    keep_limit: u32,
) -> Result<()> {
    let keep = keep_limit.clamp(MIN_KEEP_BACKUPS_LIMIT, MAX_KEEP_BACKUPS_LIMIT) as usize;
    let pattern = format!("{AUTO_BACKUP_LABEL_PREFIX}%");
    let rows = sqlx::query(
        "SELECT id, label, archive_path
         FROM bedrock_backups
         WHERE label LIKE ?
         ORDER BY created_at DESC, rowid DESC",
    )
    .bind(&pattern)
    .fetch_all(pool)
    .await?;

    let mut seen_auto = 0_usize;
    for row in rows {
        let id: String = row.try_get("id")?;
        let label: String = row.try_get("label")?;
        if !label.starts_with(AUTO_BACKUP_LABEL_PREFIX) {
            continue;
        }
        seen_auto = seen_auto.saturating_add(1);
        if seen_auto <= keep {
            continue;
        }

        let archive_path_str: String = row.try_get("archive_path")?;
        let mut can_delete_row = true;
        if validate_no_parent_traversal(&archive_path_str).is_ok() {
            let archive_path = PathBuf::from(&archive_path_str);
            if is_strict_child_of(&archive_path, backups_dir) {
                let long_archive = to_windows_long_path(&archive_path);
                match tokio::fs::symlink_metadata(&long_archive).await {
                    Ok(meta) => {
                        if !is_reparse_point_or_symlink(&meta)
                            && meta.is_file()
                            && let Err(err) = tokio::fs::remove_file(&long_archive).await
                        {
                            can_delete_row = false;
                            tracing::warn!(
                                "Failed to remove pruned auto-backup '{}': {err}",
                                archive_path.display()
                            );
                        }
                    }
                    Err(err) if err.kind() == ErrorKind::NotFound => {}
                    Err(err) => {
                        can_delete_row = false;
                        tracing::warn!(
                            "Failed to inspect pruned auto-backup '{}': {err}",
                            archive_path.display()
                        );
                    }
                }
            }
        }

        if can_delete_row {
            sqlx::query("DELETE FROM bedrock_backups WHERE id = ?")
                .bind(&id)
                .execute(pool)
                .await?;
        }
    }

    Ok(())
}

pub async fn get_active_synced_installation_id_for_format(
    pool: &SqlitePool,
    format: BedrockPackageFormat,
) -> Result<Option<String>> {
    get_active_synced_installation_id_for_channel_and_format(pool, BedrockChannel::Release, format)
        .await
}

pub async fn get_active_synced_installation_id_for_channel_and_format(
    pool: &SqlitePool,
    channel: BedrockChannel,
    format: BedrockPackageFormat,
) -> Result<Option<String>> {
    let key = active_synced_key_for_channel_and_format(channel, format);
    let raw: Option<String> = sqlx::query_scalar(
        "SELECT value FROM bedrock_settings WHERE key = ?",
    )
    .bind(key)
    .fetch_optional(pool)
    .await?;

    let Some(value) = raw else {
        return Ok(None);
    };
    serde_json::from_str(&value).map_err(|err| {
        BedrockError::DbError(format!("Failed to decode setting '{key}': {err}"))
    })
}

async fn set_active_synced_installation_id_for_channel_and_format(
    pool: &SqlitePool,
    channel: BedrockChannel,
    format: BedrockPackageFormat,
    installation_id: &str,
) -> Result<()> {
    let key = active_synced_key_for_channel_and_format(channel, format);
    let encoded = serde_json::to_string(installation_id).map_err(|err| {
        BedrockError::DbError(format!("Failed to encode setting '{key}': {err}"))
    })?;
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO bedrock_settings (key, value, updated_at)
         VALUES (?, ?, ?)
         ON CONFLICT(key) DO UPDATE SET
            value = excluded.value,
            updated_at = excluded.updated_at",
    )
    .bind(key)
    .bind(encoded)
    .bind(now)
    .execute(pool)
    .await?;
    Ok(())
}

async fn find_installation_optional(
    pool: &SqlitePool,
    id: &str,
) -> Result<Option<BedrockInstallation>> {
    let row = sqlx::query(
        "SELECT id, name, version_uuid, icon, directory_name, last_played_at, created_at, updated_at
         FROM bedrock_installations
         WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;

    match row {
        Some(row) => Ok(Some(BedrockInstallation {
            id: row.try_get("id")?,
            name: row.try_get("name")?,
            version_uuid: row.try_get("version_uuid")?,
            icon: row.try_get("icon")?,
            directory_name: row.try_get("directory_name")?,
            last_played_at: row.try_get("last_played_at")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
        })),
        None => Ok(None),
    }
}

async fn fetch_backup(pool: &SqlitePool, backup_id: &str) -> Result<BedrockBackup> {
    let trimmed = backup_id.trim();
    let row = sqlx::query(
        "SELECT id, installation_id, label, archive_path, size_bytes, created_at
         FROM bedrock_backups
         WHERE id = ?",
    )
    .bind(trimmed)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| {
        BedrockError::NotFound(format!("Backup '{trimmed}' was not found"))
    })?;

    row_to_backup(row)
}

fn row_to_backup(row: SqliteRow) -> Result<BedrockBackup> {
    Ok(BedrockBackup {
        id: row.try_get("id")?,
        installation_id: row.try_get("installation_id")?,
        label: row.try_get("label")?,
        archive_path: row.try_get("archive_path")?,
        size_bytes: row.try_get("size_bytes")?,
        created_at: row.try_get("created_at")?,
    })
}

pub(crate) fn installation_com_mojang_dir(
    paths: &BedrockPaths,
    directory_name: &str,
) -> Result<PathBuf> {
    validate_directory_name(directory_name)?;
    let installations_root = paths.installations_dir();
    let inst_dir = installations_root.join(directory_name);
    if inst_dir.parent() != Some(installations_root.as_path()) {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Installation directory '{}' escapes installations root",
            inst_dir.display()
        )));
    }
    ensure_not_reparse_if_exists(&inst_dir)?;
    let profile_dir = inst_dir.join("com.mojang");
    if profile_dir.parent() != Some(inst_dir.as_path()) {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Profile directory '{}' escapes installation directory",
            profile_dir.display()
        )));
    }
    ensure_not_reparse_if_exists(&profile_dir)?;
    Ok(profile_dir)
}

fn ensure_dir_ready(dir: &Path) -> Result<()> {
    ensure_not_reparse_if_exists(dir)?;
    std::fs::create_dir_all(to_windows_long_path(dir))
        .map_err(|err| map_data_io_error(dir, err))?;
    ensure_not_reparse_if_exists(dir)
}

pub(crate) fn ensure_not_reparse_if_exists(path: &Path) -> Result<()> {
    match std::fs::symlink_metadata(to_windows_long_path(path)) {
        Ok(meta) => {
            if is_reparse_point_or_symlink(&meta) {
                return Err(BedrockError::InvalidPathOrTraversal(format!(
                    "Refusing to access symlink or reparse point '{}'",
                    path.display()
                )));
            }
            if !meta.is_dir() {
                return Err(BedrockError::InvalidPathOrTraversal(format!(
                    "Expected directory at '{}'",
                    path.display()
                )));
            }
            Ok(())
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(map_data_io_error(path, err)),
    }
}

pub(crate) fn ensure_com_mojang_ancestors_not_reparse(com_mojang_dir: &Path) -> Result<()> {
    ensure_live_com_mojang_not_reparse(com_mojang_dir)?;
    if let Some(parent) = com_mojang_dir.parent() {
        ensure_not_reparse_if_exists(parent)?;
        if let Some(grandparent) = parent.parent() {
            ensure_not_reparse_if_exists(grandparent)?;
        }
    }
    if let Some(users_dir) = gdk_users_dir_from_shared_com_mojang(com_mojang_dir) {
        ensure_not_reparse_if_exists(&users_dir)?;
        if let Some(users_parent) = users_dir.parent() {
            ensure_not_reparse_if_exists(users_parent)?;
        }
    }
    Ok(())
}

pub(crate) fn ensure_live_com_mojang_not_reparse(path: &Path) -> Result<()> {
    match std::fs::symlink_metadata(to_windows_long_path(path)) {
        Ok(meta) => {
            if is_reparse_point_or_symlink(&meta) {
                return Err(BedrockError::InvalidPathOrTraversal(format!(
                    "Detected a legacy junction or symlink at '{}' (common when migrating from BedrockLauncher). Replace it with a real directory before syncing or restoring data.",
                    path.display()
                )));
            }
            if !meta.is_dir() {
                return Err(BedrockError::InvalidPathOrTraversal(format!(
                    "Expected directory at '{}'",
                    path.display()
                )));
            }
            Ok(())
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(map_data_io_error(path, err)),
    }
}

fn dir_has_entries(dir: &Path) -> Result<bool> {
    let long_dir = to_windows_long_path(dir);
    match std::fs::symlink_metadata(&long_dir) {
        Ok(meta) => {
            if is_reparse_point_or_symlink(&meta) || !meta.is_dir() {
                return Err(BedrockError::InvalidPathOrTraversal(format!(
                    "Expected regular directory at '{}'",
                    dir.display()
                )));
            }
            let mut entries =
                std::fs::read_dir(&long_dir).map_err(|err| map_data_io_error(dir, err))?;
            Ok(entries.next().is_some())
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
        Err(err) => Err(map_data_io_error(dir, err)),
    }
}

fn validate_backup_label(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(BedrockError::InvalidPathOrTraversal(
            "Backup label cannot be empty".to_string(),
        ));
    }
    if trimmed.starts_with(AUTO_BACKUP_LABEL_PREFIX) {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Manual backup label must not start with reserved prefix '{AUTO_BACKUP_LABEL_PREFIX}'"
        )));
    }
    if trimmed.chars().count() > MAX_BACKUP_LABEL_CHARS {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Backup label must not exceed {MAX_BACKUP_LABEL_CHARS} characters"
        )));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(BedrockError::InvalidPathOrTraversal(
            "Backup label must not contain control characters".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

fn estimate_dir_bytes(dir: &Path) -> Result<u64> {
    let mut total: u64 = 0;
    let mut seen: usize = 0;
    let mut stack = vec![dir.to_path_buf()];

    while let Some(current) = stack.pop() {
        let entries = match std::fs::read_dir(to_windows_long_path(&current)) {
            Ok(entries) => entries,
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            Err(err) => return Err(map_data_io_error(&current, err)),
        };

        for entry_result in entries {
            seen = seen.saturating_add(1);
            if seen > MAX_ESTIMATE_ENTRIES {
                return Ok(total);
            }
            let entry = entry_result.map_err(|err| map_data_io_error(&current, err))?;
            let path = current.join(entry.file_name());
            let meta = std::fs::symlink_metadata(to_windows_long_path(&path))
                .map_err(|err| map_data_io_error(&path, err))?;
            if is_reparse_point_or_symlink(&meta) {
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }

    Ok(total)
}

fn format_auto_backup_label(target_name: &str) -> String {
    let sanitized: String = target_name
        .chars()
        .filter(|ch| !ch.is_control())
        .collect();
    let combined = format!("{AUTO_BACKUP_LABEL_PREFIX}{}", sanitized.trim());
    combined.chars().take(MAX_BACKUP_LABEL_CHARS).collect()
}

fn relative_zip_path(root: &Path, entry: &Path) -> Result<String> {
    let relative = entry.strip_prefix(root).map_err(|_| {
        BedrockError::InvalidPathOrTraversal(format!(
            "Entry '{}' escaped backup source root '{}'",
            entry.display(),
            root.display()
        ))
    })?;
    let mut parts = Vec::new();
    for component in relative.components() {
        match component {
            Component::Normal(part) => {
                let text = part.to_str().ok_or_else(|| {
                    BedrockError::InvalidPathOrTraversal(format!(
                        "Backup entry '{}' contains non-UTF-8 characters",
                        entry.display()
                    ))
                })?;
                parts.push(text);
            }
            _ => {
                return Err(BedrockError::InvalidPathOrTraversal(format!(
                    "Backup entry '{}' contains unexpected path component",
                    entry.display()
                )));
            }
        }
    }
    Ok(parts.join("/"))
}

fn clamp_buffer_bytes(value: u32) -> usize {
    (value as usize).clamp(MIN_DOWNLOAD_BUFFER_BYTES as usize, MAX_DOWNLOAD_BUFFER_BYTES as usize)
}

fn zip_write_error(path: &Path, err: zip::result::ZipError) -> BedrockError {
    match err {
        zip::result::ZipError::Io(io_err) => map_data_io_error(path, io_err),
        other => BedrockError::InvalidPathOrTraversal(format!(
            "Failed to write backup archive '{}': {other}",
            path.display()
        )),
    }
}

fn map_rename_io_error(path: &Path, err: std::io::Error) -> BedrockError {
    if is_io_locked_or_access_denied(&err) {
        BedrockError::IoLocked(format!("Path '{}' is locked: {err}", path.display()))
    } else if err.kind() == ErrorKind::StorageFull || err.raw_os_error() == Some(112) {
        BedrockError::InsufficientDiskSpace(format!(
            "Insufficient disk space at '{}': {err}",
            path.display()
        ))
    } else {
        BedrockError::InvalidPathOrTraversal(format!(
            "I/O failure at '{}': {err}",
            path.display()
        ))
    }
}

fn map_data_io_error(path: &Path, err: std::io::Error) -> BedrockError {
    if is_io_locked_or_access_denied(&err) {
        BedrockError::IoLocked(format!("Path '{}' is locked: {err}", path.display()))
    } else if err.kind() == ErrorKind::StorageFull || err.raw_os_error() == Some(112) {
        BedrockError::InsufficientDiskSpace(format!(
            "Insufficient disk space at '{}': {err}",
            path.display()
        ))
    } else {
        BedrockError::InvalidPathOrTraversal(format!(
            "I/O failure at '{}': {err}",
            path.display()
        ))
    }
}
