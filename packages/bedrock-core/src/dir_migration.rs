use crate::BedrockState;
use crate::downloader::{BedrockProgressSink, CleanupDirGuard};
use crate::error::{BedrockError, Result, is_io_locked_or_access_denied};
use crate::installations::is_reparse_point_or_symlink;
use crate::models::{
    BedrockDirectoryKind, BedrockDirectoryMigrationPlan, BedrockDirectoryMigrationProgressEvent,
    BedrockDirectoryMigrationResult, BedrockMigrationStage, BedrockSettings,
    MAX_DOWNLOAD_BUFFER_BYTES, MIN_DOWNLOAD_BUFFER_BYTES,
};
use crate::paths::{BedrockPaths, to_windows_long_path, validate_custom_dir_path};
use crate::system::{find_free_disk_bytes, is_bedrock_running};
use crate::versions::normalize_path_for_compare;
use chrono::Utc;
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

const TEMP_ENTRY_PREFIXES: &[&str] = &[
    ".extracting-",
    ".replacing-",
    ".deleting-",
    ".staging-",
    ".restoring-",
    ".rollback-",
    ".migrating-",
];
const MIGRATION_SPACE_HEADROOM_BYTES: u64 = 64 * 1024 * 1024;
const PROGRESS_THROTTLE: Duration = Duration::from_millis(100);
const COPY_START_PCT: u8 = 0;
const COPY_END_PCT: u8 = 65;
const VERIFY_START_PCT: u8 = 65;
const VERIFY_END_PCT: u8 = 90;
const UPDATING_DB_PCT: u8 = 93;
const CLEANING_UP_PCT: u8 = 96;
const COMPLETED_PCT: u8 = 100;

struct ResolvedMigrationDirs {
    default_dir: PathBuf,
    source_dir: PathBuf,
    target_dir: PathBuf,
    is_reset_to_default: bool,
    same_directory: bool,
}

struct ScanSummary {
    top_level_entries: Vec<OsString>,
    file_count: u64,
    total_bytes: u64,
}

struct CopiedFileRecord {
    rel_path: PathBuf,
    size: u64,
    sha256: [u8; 32],
}

struct CopyPhaseOutput {
    records: Vec<CopiedFileRecord>,
    total_bytes: u64,
}

struct CreatedTargetGuard {
    path: Option<PathBuf>,
}

impl CreatedTargetGuard {
    fn new(path: PathBuf, created: bool) -> Self {
        Self {
            path: created.then_some(path),
        }
    }

    fn disarm(&mut self) {
        self.path = None;
    }
}

impl Drop for CreatedTargetGuard {
    fn drop(&mut self) {
        if let Some(ref path) = self.path {
            let _ = std::fs::remove_dir(to_windows_long_path(path));
        }
    }
}

#[derive(Default)]
struct ReregisteredPackages {
    #[cfg(windows)]
    entries: Vec<(PathBuf, PathBuf)>,
}

impl ReregisteredPackages {
    fn rollback_best_effort(&self) {
        #[cfg(windows)]
        {
            for (old_loc, _new_loc) in self.entries.iter().rev() {
                if let Err(err) = crate::uwp_backend::UwpAppxBackend::register_loose_package(old_loc)
                {
                    tracing::warn!(
                        "Failed to restore UWP package registration at '{}': {err}",
                        old_loc.display()
                    );
                }
            }
        }
    }
}

pub async fn preview_directory_migration(
    state: &BedrockState,
    kind: BedrockDirectoryKind,
    destination_dir: Option<String>,
) -> Result<BedrockDirectoryMigrationPlan> {
    let settings = state.get_settings().await?;
    let dirs = resolve_and_validate_dirs(&state.paths, &settings, kind, destination_dir)?;
    let has_active_tasks = state.task_manager.has_active_tasks();

    tokio::task::spawn_blocking(move || build_migration_plan(kind, &dirs, has_active_tasks))
        .await
        .map_err(|err| BedrockError::WinRtError(format!("Directory scan worker failed: {err}")))?
}

pub async fn migrate_directory(
    state: &BedrockState,
    kind: BedrockDirectoryKind,
    destination_dir: Option<String>,
    sink: Arc<dyn BedrockProgressSink>,
) -> Result<BedrockDirectoryMigrationResult> {
    let _guard = state.launch_lock.try_lock().map_err(|_| {
        BedrockError::IoLocked(
            "Another Bedrock launch, backup, restore, or directory operation is already in progress"
                .to_string(),
        )
    })?;

    if state.task_manager.has_active_tasks() {
        return Err(BedrockError::IoLocked(
            "Wait for active Bedrock download or file operations to finish before migrating directories"
                .to_string(),
        ));
    }

    if is_bedrock_running() {
        return Err(BedrockError::GameAlreadyRunning(
            "Close Minecraft Bedrock Edition before migrating directories".to_string(),
        ));
    }

    let settings = state.get_settings().await?;
    let dirs = resolve_and_validate_dirs(&state.paths, &settings, kind, destination_dir)?;
    let old_dir_str = dirs.source_dir.to_string_lossy().into_owned();
    let new_dir_str = dirs.target_dir.to_string_lossy().into_owned();

    if dirs.same_directory {
        return Ok(BedrockDirectoryMigrationResult {
            kind,
            old_dir: old_dir_str,
            new_dir: new_dir_str,
            moved_files: 0,
            moved_bytes: 0,
            settings,
            cleanup_warning: None,
        });
    }

    emit_progress(
        sink.as_ref(),
        kind,
        BedrockMigrationStage::Scanning,
        0,
        0,
        0,
        0,
        0,
        None,
    );

    let source_for_scan = dirs.source_dir.clone();
    let target_for_scan = dirs.target_dir.clone();
    let (scan, free_disk_bytes) = tokio::task::spawn_blocking(move || -> Result<_> {
        ensure_dir_not_reparse(&source_for_scan)?;
        ensure_dir_not_reparse(&target_for_scan)?;
        reject_nested_paths(&source_for_scan, &target_for_scan)?;
        let summary = scan_source_directory(&source_for_scan)?;
        check_destination_conflicts(&target_for_scan, &summary.top_level_entries)?;
        let free = find_free_disk_bytes(&target_for_scan);
        Ok((summary, free))
    })
    .await
    .map_err(|err| BedrockError::WinRtError(format!("Directory scan worker failed: {err}")))??;

    if !has_sufficient_disk_space(scan.total_bytes, free_disk_bytes) {
        let required = scan.total_bytes.saturating_add(MIGRATION_SPACE_HEADROOM_BYTES);
        return Err(BedrockError::InsufficientDiskSpace(format!(
            "Need at least {required} bytes free at '{}', found {free_disk_bytes}",
            dirs.target_dir.display()
        )));
    }

    let buffer_bytes = (settings.download_buffer_bytes as usize)
        .clamp(MIN_DOWNLOAD_BUFFER_BYTES as usize, MAX_DOWNLOAD_BUFFER_BYTES as usize);

    let copy_source = dirs.source_dir.clone();
    let copy_target = dirs.target_dir.clone();
    let top_level_entries = scan.top_level_entries;
    let copy_entries = top_level_entries.clone();
    let total_files = scan.file_count;
    let total_bytes = scan.total_bytes;
    let stage_sink = Arc::clone(&sink);

    let (created_target_dir, moved_files, moved_bytes) =
        tokio::task::spawn_blocking(move || -> Result<(bool, u64, u64)> {
            let created_target_dir = ensure_target_directory_exists(&copy_target)?;
            let mut created_guard = CreatedTargetGuard::new(copy_target.clone(), created_target_dir);

            if !copy_entries.is_empty() {
                let staging_dir = copy_target.join(format!(".migrating-{}", Uuid::new_v4()));
                let long_staging = to_windows_long_path(&staging_dir);
                std::fs::create_dir_all(&long_staging)
                    .map_err(|err| map_migration_io_error(&staging_dir, err))?;
                let mut staging_guard = CleanupDirGuard::new(staging_dir.clone());

                let copy_output = copy_entries_with_sha256(
                    &copy_source,
                    &staging_dir,
                    &copy_entries,
                    total_files,
                    total_bytes,
                    buffer_bytes,
                    kind,
                    stage_sink.as_ref(),
                )?;

                verify_copied_entries_sha256(
                    &staging_dir,
                    &copy_output.records,
                    copy_output.total_bytes,
                    buffer_bytes,
                    kind,
                    stage_sink.as_ref(),
                )?;

                promote_staged_entries(&staging_dir, &copy_target, &copy_entries)?;
                let _ = std::fs::remove_dir(&long_staging);
                staging_guard.disarm();
                created_guard.disarm();
                Ok((
                    created_target_dir,
                    copy_output.records.len() as u64,
                    copy_output.total_bytes,
                ))
            } else {
                created_guard.disarm();
                Ok((created_target_dir, 0, 0))
            }
        })
        .await
        .map_err(|err| BedrockError::WinRtError(format!("Directory copy worker failed: {err}")))??;

    let mut reregistered = ReregisteredPackages::default();
    if kind == BedrockDirectoryKind::Versions && moved_files > 0 {
        let src_uwp = dirs.source_dir.clone();
        let dst_uwp = dirs.target_dir.clone();
        let uwp_result = tokio::task::spawn_blocking(move || {
            reregister_dev_mode_packages(&src_uwp, &dst_uwp)
        })
        .await
        .map_err(|err| BedrockError::WinRtError(format!("UWP re-registration worker failed: {err}")));

        match uwp_result {
            Ok(Ok(tracked)) => {
                reregistered = tracked;
            }
            Ok(Err(err)) | Err(err) => {
                let target_rb = dirs.target_dir.clone();
                let entries_rb = top_level_entries.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    remove_promoted_entries(&target_rb, &entries_rb, created_target_dir);
                })
                .await;
                return Err(err);
            }
        }
    }

    emit_progress(
        sink.as_ref(),
        kind,
        BedrockMigrationStage::UpdatingDb,
        moved_files,
        moved_files,
        moved_bytes,
        moved_bytes,
        UPDATING_DB_PCT,
        None,
    );

    let db_result = commit_migration_db(
        state.db.pool(),
        kind,
        &dirs.source_dir,
        &dirs.target_dir,
        dirs.is_reset_to_default,
    )
    .await;

    if let Err(err) = db_result {
        let target_rb = dirs.target_dir.clone();
        let entries_rb = top_level_entries.clone();
        let _ = tokio::task::spawn_blocking(move || {
            reregistered.rollback_best_effort();
            remove_promoted_entries(&target_rb, &entries_rb, created_target_dir);
        })
        .await;
        return Err(err);
    }

    emit_progress(
        sink.as_ref(),
        kind,
        BedrockMigrationStage::CleaningUp,
        moved_files,
        moved_files,
        moved_bytes,
        moved_bytes,
        CLEANING_UP_PCT,
        None,
    );

    let cleanup_source = dirs.source_dir.clone();
    let cleanup_default = dirs.default_dir.clone();
    let cleanup_entries = top_level_entries;
    let cleanup_warning = tokio::task::spawn_blocking(move || {
        cleanup_old_source(&cleanup_source, &cleanup_default, &cleanup_entries)
    })
    .await
    .map_err(|err| format!("Cleanup worker failed: {err}"))
    .unwrap_or_else(Some);

    let updated_settings = state.get_settings().await?;

    emit_progress(
        sink.as_ref(),
        kind,
        BedrockMigrationStage::Completed,
        moved_files,
        moved_files,
        moved_bytes,
        moved_bytes,
        COMPLETED_PCT,
        None,
    );

    Ok(BedrockDirectoryMigrationResult {
        kind,
        old_dir: old_dir_str,
        new_dir: new_dir_str,
        moved_files,
        moved_bytes,
        settings: updated_settings,
        cleanup_warning,
    })
}

fn dir_label(kind: BedrockDirectoryKind) -> &'static str {
    match kind {
        BedrockDirectoryKind::Versions => "Custom versions directory",
        BedrockDirectoryKind::Backups => "Custom backups directory",
    }
}

fn resolve_and_validate_dirs(
    paths: &BedrockPaths,
    settings: &BedrockSettings,
    kind: BedrockDirectoryKind,
    destination_dir: Option<String>,
) -> Result<ResolvedMigrationDirs> {
    let default_dir = match kind {
        BedrockDirectoryKind::Versions => paths.versions_dir(),
        BedrockDirectoryKind::Backups => paths.com_mojang_backups_dir(),
    };
    let source_dir = match kind {
        BedrockDirectoryKind::Versions => crate::downloader::resolve_versions_root(paths, settings)?,
        BedrockDirectoryKind::Backups => crate::mojang_data::resolve_backups_root(paths, settings)?,
    };
    let trimmed_dest = destination_dir.and_then(|raw| {
        let trimmed = raw.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    });

    let (target_dir, is_reset_to_default) = match trimmed_dest {
        Some(dest) => {
            validate_custom_dir_path(&dest, dir_label(kind))?;
            let candidate = PathBuf::from(&dest);
            let matches_default =
                normalize_for_exact_compare(&candidate) == normalize_for_exact_compare(&default_dir);
            (candidate, matches_default)
        }
        None => (default_dir.clone(), true),
    };

    let same_directory =
        normalize_for_exact_compare(&source_dir) == normalize_for_exact_compare(&target_dir);

    if !same_directory {
        reject_nested_paths(&source_dir, &target_dir)?;
    }

    Ok(ResolvedMigrationDirs {
        default_dir,
        source_dir,
        target_dir,
        is_reset_to_default,
        same_directory,
    })
}

fn build_migration_plan(
    kind: BedrockDirectoryKind,
    dirs: &ResolvedMigrationDirs,
    has_active_tasks: bool,
) -> Result<BedrockDirectoryMigrationPlan> {
    ensure_dir_not_reparse(&dirs.source_dir)?;
    ensure_dir_not_reparse(&dirs.target_dir)?;
    if !dirs.same_directory {
        reject_nested_paths(&dirs.source_dir, &dirs.target_dir)?;
    }

    let scan = scan_source_directory(&dirs.source_dir)?;
    if !dirs.same_directory {
        check_destination_conflicts(&dirs.target_dir, &scan.top_level_entries)?;
    }
    let free_disk_bytes = find_free_disk_bytes(&dirs.target_dir);
    let has_sufficient_space =
        dirs.same_directory || has_sufficient_disk_space(scan.total_bytes, free_disk_bytes);

    Ok(BedrockDirectoryMigrationPlan {
        kind,
        source_dir: dirs.source_dir.to_string_lossy().into_owned(),
        target_dir: dirs.target_dir.to_string_lossy().into_owned(),
        is_reset_to_default: dirs.is_reset_to_default,
        same_directory: dirs.same_directory,
        file_count: scan.file_count,
        total_bytes: scan.total_bytes,
        free_disk_bytes,
        has_sufficient_space,
        bedrock_running: is_bedrock_running(),
        has_active_tasks,
    })
}

fn has_sufficient_disk_space(total_bytes: u64, free_disk_bytes: u64) -> bool {
    total_bytes == 0
        || free_disk_bytes == 0
        || free_disk_bytes >= total_bytes.saturating_add(MIGRATION_SPACE_HEADROOM_BYTES)
}

fn is_temp_entry_name(name: &str) -> bool {
    TEMP_ENTRY_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix))
        || name.to_ascii_lowercase().ends_with(".zip.part")
}

fn ensure_dir_not_reparse(path: &Path) -> Result<()> {
    match std::fs::symlink_metadata(to_windows_long_path(path)) {
        Ok(meta) => {
            if is_reparse_point_or_symlink(&meta) {
                return Err(BedrockError::InvalidPathOrTraversal(format!(
                    "Refusing to migrate symlink or reparse point '{}'",
                    path.display()
                )));
            }
            if !meta.is_dir() {
                return Err(BedrockError::InvalidPathOrTraversal(format!(
                    "Path '{}' is not a directory",
                    path.display()
                )));
            }
            Ok(())
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(map_migration_io_error(path, err)),
    }
}

fn strip_windows_extended_prefix(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(unc) = raw.strip_prefix("\\\\?\\UNC\\") {
        PathBuf::from(format!("\\\\{unc}"))
    } else if let Some(stripped) = raw.strip_prefix("\\\\?\\") {
        PathBuf::from(stripped)
    } else {
        path.to_path_buf()
    }
}

fn normalize_for_exact_compare(path: &Path) -> String {
    let cleaned: PathBuf = strip_windows_extended_prefix(path)
        .components()
        .filter(|comp| !matches!(comp, Component::CurDir))
        .collect();
    normalize_path_for_compare(&cleaned)
}

fn components_equal(left: Component<'_>, right: Component<'_>) -> bool {
    let a = left.as_os_str().to_string_lossy();
    let b = right.as_os_str().to_string_lossy();
    #[cfg(windows)]
    {
        a.to_lowercase() == b.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

fn strip_path_prefix(path: &Path, base: &Path) -> Option<PathBuf> {
    let stripped_path = strip_windows_extended_prefix(path);
    let stripped_base = strip_windows_extended_prefix(base);

    let path_comps: Vec<Component<'_>> = stripped_path
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect();
    let base_comps: Vec<Component<'_>> = stripped_base
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect();

    if base_comps.is_empty() || path_comps.len() < base_comps.len() {
        return None;
    }

    for (pc, bc) in path_comps.iter().zip(base_comps.iter()) {
        if !components_equal(*pc, *bc) {
            return None;
        }
    }

    let rel: PathBuf = path_comps[base_comps.len()..]
        .iter()
        .map(|component| component.as_os_str())
        .collect();
    Some(rel)
}

fn is_same_or_descendant(candidate: &Path, base: &Path) -> bool {
    strip_path_prefix(candidate, base).is_some()
}

fn resolve_canonical_with_missing_tail(path: &Path) -> Option<PathBuf> {
    let mut missing_tail = Vec::new();
    let mut cursor = path;
    loop {
        if let Ok(canon) = std::fs::canonicalize(to_windows_long_path(cursor)) {
            let mut resolved = strip_windows_extended_prefix(&canon);
            for segment in missing_tail.iter().rev() {
                resolved.push(segment);
            }
            return Some(resolved);
        }
        let name = cursor.file_name()?;
        missing_tail.push(name.to_os_string());
        cursor = cursor.parent()?;
    }
}

fn reject_nested_paths(source_dir: &Path, target_dir: &Path) -> Result<()> {
    if is_same_or_descendant(target_dir, source_dir)
        || is_same_or_descendant(source_dir, target_dir)
    {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Source directory '{}' and destination directory '{}' cannot be nested inside each other",
            source_dir.display(),
            target_dir.display()
        )));
    }

    if let (Some(canon_source), Some(canon_target)) = (
        resolve_canonical_with_missing_tail(source_dir),
        resolve_canonical_with_missing_tail(target_dir),
    ) && (is_same_or_descendant(&canon_target, &canon_source)
        || is_same_or_descendant(&canon_source, &canon_target))
    {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Source directory '{}' and destination directory '{}' resolve to nested locations",
            source_dir.display(),
            target_dir.display()
        )));
    }

    Ok(())
}

fn rebase_path_prefix(existing_raw: &str, source_dir: &Path, target_dir: &Path) -> Option<String> {
    let rel = strip_path_prefix(Path::new(existing_raw), source_dir)?;
    let rebased = if rel.as_os_str().is_empty() {
        target_dir.to_path_buf()
    } else {
        target_dir.join(rel)
    };
    Some(rebased.to_string_lossy().into_owned())
}

fn scan_source_directory(source_dir: &Path) -> Result<ScanSummary> {
    let long_source = to_windows_long_path(source_dir);
    let root_meta = match std::fs::symlink_metadata(&long_source) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return Ok(ScanSummary {
                top_level_entries: Vec::new(),
                file_count: 0,
                total_bytes: 0,
            });
        }
        Err(err) => return Err(map_migration_io_error(source_dir, err)),
    };

    if is_reparse_point_or_symlink(&root_meta) || !root_meta.is_dir() {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Source '{}' must be a regular directory",
            source_dir.display()
        )));
    }

    let mut top_level_entries = Vec::new();
    let mut file_count: u64 = 0;
    let mut total_bytes: u64 = 0;
    let mut stack = Vec::new();

    let read_root =
        std::fs::read_dir(&long_source).map_err(|err| map_migration_io_error(source_dir, err))?;
    for item in read_root {
        let entry = item.map_err(|err| map_migration_io_error(source_dir, err))?;
        let name_os = entry.file_name();
        let name = name_os.to_string_lossy();
        if is_temp_entry_name(&name) {
            continue;
        }
        let entry_path = source_dir.join(&name_os);
        let entry_meta = std::fs::symlink_metadata(to_windows_long_path(&entry_path))
            .map_err(|err| map_migration_io_error(&entry_path, err))?;
        if is_reparse_point_or_symlink(&entry_meta) {
            return Err(BedrockError::InvalidPathOrTraversal(format!(
                "Refusing to migrate symlink or reparse point '{}'",
                entry_path.display()
            )));
        }

        top_level_entries.push(name_os);
        if entry_meta.is_dir() {
            stack.push(entry_path);
        } else if entry_meta.is_file() {
            file_count = file_count.saturating_add(1);
            total_bytes = total_bytes.saturating_add(entry_meta.len());
        }
    }

    while let Some(current_dir) = stack.pop() {
        let read_dir = std::fs::read_dir(to_windows_long_path(&current_dir))
            .map_err(|err| map_migration_io_error(&current_dir, err))?;
        for item in read_dir {
            let entry = item.map_err(|err| map_migration_io_error(&current_dir, err))?;
            let entry_path = current_dir.join(entry.file_name());
            let entry_meta = std::fs::symlink_metadata(to_windows_long_path(&entry_path))
                .map_err(|err| map_migration_io_error(&entry_path, err))?;
            if is_reparse_point_or_symlink(&entry_meta) {
                return Err(BedrockError::InvalidPathOrTraversal(format!(
                    "Refusing to migrate symlink or reparse point '{}'",
                    entry_path.display()
                )));
            }
            if entry_meta.is_dir() {
                stack.push(entry_path);
            } else if entry_meta.is_file() {
                file_count = file_count.saturating_add(1);
                total_bytes = total_bytes.saturating_add(entry_meta.len());
            }
        }
    }

    Ok(ScanSummary {
        top_level_entries,
        file_count,
        total_bytes,
    })
}

fn check_destination_conflicts(
    target_dir: &Path,
    top_level_entries: &[OsString],
) -> Result<()> {
    if top_level_entries.is_empty() {
        return Ok(());
    }
    let long_target = to_windows_long_path(target_dir);
    let read_target = match std::fs::read_dir(&long_target) {
        Ok(entries) => entries,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(map_migration_io_error(target_dir, err)),
    };

    let mut existing_names = HashSet::new();
    for item in read_target {
        let entry = item.map_err(|err| map_migration_io_error(target_dir, err))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        #[cfg(windows)]
        {
            existing_names.insert(name.to_lowercase());
        }
        #[cfg(not(windows))]
        {
            existing_names.insert(name);
        }
    }

    for entry_name in top_level_entries {
        let raw_name = entry_name.to_string_lossy();
        let key = {
            #[cfg(windows)]
            {
                raw_name.to_lowercase()
            }
            #[cfg(not(windows))]
            {
                raw_name.to_string()
            }
        };
        if existing_names.contains(&key) {
            return Err(BedrockError::AlreadyExists(format!(
                "Destination directory '{}' already contains '{raw_name}'",
                target_dir.display()
            )));
        }
    }

    Ok(())
}

fn ensure_target_directory_exists(target_dir: &Path) -> Result<bool> {
    let long_target = to_windows_long_path(target_dir);
    let existed = match std::fs::symlink_metadata(&long_target) {
        Ok(meta) => {
            if is_reparse_point_or_symlink(&meta) || !meta.is_dir() {
                return Err(BedrockError::InvalidPathOrTraversal(format!(
                    "Destination '{}' must be a regular directory",
                    target_dir.display()
                )));
            }
            true
        }
        Err(err) if err.kind() == ErrorKind::NotFound => false,
        Err(err) => return Err(map_migration_io_error(target_dir, err)),
    };

    if !existed {
        std::fs::create_dir_all(&long_target)
            .map_err(|err| map_migration_io_error(target_dir, err))?;
        ensure_dir_not_reparse(target_dir)?;
    }

    Ok(!existed)
}

fn copy_entries_with_sha256(
    source_dir: &Path,
    staging_dir: &Path,
    top_level_entries: &[OsString],
    total_files: u64,
    total_bytes: u64,
    buffer_bytes: usize,
    kind: BedrockDirectoryKind,
    sink: &dyn BedrockProgressSink,
) -> Result<CopyPhaseOutput> {
    let mut buffer = vec![0_u8; buffer_bytes];
    let mut records = Vec::new();
    let mut processed_files: u64 = 0;
    let mut copied_bytes: u64 = 0;
    let mut last_emit = Instant::now();

    emit_progress(
        sink,
        kind,
        BedrockMigrationStage::Copying,
        0,
        total_files,
        0,
        total_bytes,
        COPY_START_PCT,
        None,
    );

    let mut stack = Vec::new();
    for entry_name in top_level_entries {
        let src_entry = source_dir.join(entry_name);
        let src_meta = std::fs::symlink_metadata(to_windows_long_path(&src_entry))
            .map_err(|err| map_migration_io_error(&src_entry, err))?;
        if is_reparse_point_or_symlink(&src_meta) {
            return Err(BedrockError::InvalidPathOrTraversal(format!(
                "Refusing to copy symlink or reparse point '{}'",
                src_entry.display()
            )));
        }

        let rel_path = PathBuf::from(entry_name);
        if src_meta.is_dir() {
            let dst_dir = staging_dir.join(&rel_path);
            std::fs::create_dir_all(to_windows_long_path(&dst_dir))
                .map_err(|err| map_migration_io_error(&dst_dir, err))?;
            stack.push(src_entry);
        } else if src_meta.is_file() {
            let dst_file = staging_dir.join(&rel_path);
            let record = copy_single_file_sha256(
                &src_entry,
                &dst_file,
                &rel_path,
                &mut buffer,
                &mut copied_bytes,
                processed_files,
                total_files,
                total_bytes,
                &mut last_emit,
                kind,
                sink,
            )?;
            processed_files = processed_files.saturating_add(1);
            records.push(record);
        }
    }

    while let Some(current_dir) = stack.pop() {
        let read_dir = std::fs::read_dir(to_windows_long_path(&current_dir))
            .map_err(|err| map_migration_io_error(&current_dir, err))?;
        for item in read_dir {
            let entry = item.map_err(|err| map_migration_io_error(&current_dir, err))?;
            let src_entry = current_dir.join(entry.file_name());
            let src_meta = std::fs::symlink_metadata(to_windows_long_path(&src_entry))
                .map_err(|err| map_migration_io_error(&src_entry, err))?;
            if is_reparse_point_or_symlink(&src_meta) {
                return Err(BedrockError::InvalidPathOrTraversal(format!(
                    "Refusing to copy symlink or reparse point '{}'",
                    src_entry.display()
                )));
            }

            let rel_path = src_entry
                .strip_prefix(source_dir)
                .map_err(|_| {
                    BedrockError::InvalidPathOrTraversal(format!(
                        "Entry '{}' escaped source root '{}'",
                        src_entry.display(),
                        source_dir.display()
                    ))
                })?
                .to_path_buf();

            if src_meta.is_dir() {
                let dst_dir = staging_dir.join(&rel_path);
                std::fs::create_dir_all(to_windows_long_path(&dst_dir))
                    .map_err(|err| map_migration_io_error(&dst_dir, err))?;
                stack.push(src_entry);
            } else if src_meta.is_file() {
                let dst_file = staging_dir.join(&rel_path);
                let record = copy_single_file_sha256(
                    &src_entry,
                    &dst_file,
                    &rel_path,
                    &mut buffer,
                    &mut copied_bytes,
                    processed_files,
                    total_files,
                    total_bytes,
                    &mut last_emit,
                    kind,
                    sink,
                )?;
                processed_files = processed_files.saturating_add(1);
                records.push(record);
            }
        }
    }

    emit_progress(
        sink,
        kind,
        BedrockMigrationStage::Copying,
        processed_files,
        processed_files,
        copied_bytes,
        copied_bytes,
        COPY_END_PCT,
        None,
    );

    Ok(CopyPhaseOutput {
        records,
        total_bytes: copied_bytes,
    })
}

fn copy_single_file_sha256(
    src_file: &Path,
    dst_file: &Path,
    rel_path: &Path,
    buffer: &mut [u8],
    copied_bytes: &mut u64,
    processed_files: u64,
    total_files: u64,
    total_bytes: u64,
    last_emit: &mut Instant,
    kind: BedrockDirectoryKind,
    sink: &dyn BedrockProgressSink,
) -> Result<CopiedFileRecord> {
    if let Some(parent) = dst_file.parent() {
        std::fs::create_dir_all(to_windows_long_path(parent))
            .map_err(|err| map_migration_io_error(parent, err))?;
    }

    let mut reader =
        File::open(to_windows_long_path(src_file)).map_err(|err| map_migration_io_error(src_file, err))?;
    let mut writer = File::create(to_windows_long_path(dst_file))
        .map_err(|err| map_migration_io_error(dst_file, err))?;
    let mut hasher = Sha256::new();
    let mut file_size: u64 = 0;
    let display_name = rel_path.to_string_lossy().into_owned();

    loop {
        let read_len = reader
            .read(buffer)
            .map_err(|err| map_migration_io_error(src_file, err))?;
        if read_len == 0 {
            break;
        }
        hasher.update(&buffer[..read_len]);
        writer
            .write_all(&buffer[..read_len])
            .map_err(|err| map_migration_io_error(dst_file, err))?;
        let chunk = read_len as u64;
        file_size = file_size.saturating_add(chunk);
        *copied_bytes = copied_bytes.saturating_add(chunk);

        if last_emit.elapsed() >= PROGRESS_THROTTLE {
            let pct = scale_percent(COPY_START_PCT, COPY_END_PCT, *copied_bytes, total_bytes);
            emit_progress(
                sink,
                kind,
                BedrockMigrationStage::Copying,
                processed_files,
                total_files,
                *copied_bytes,
                total_bytes,
                pct,
                Some(display_name.clone()),
            );
            *last_emit = Instant::now();
        }
    }

    writer
        .flush()
        .map_err(|err| map_migration_io_error(dst_file, err))?;
    writer
        .sync_data()
        .map_err(|err| map_migration_io_error(dst_file, err))?;

    let sha256: [u8; 32] = hasher.finalize().into();
    Ok(CopiedFileRecord {
        rel_path: rel_path.to_path_buf(),
        size: file_size,
        sha256,
    })
}

fn verify_copied_entries_sha256(
    staging_dir: &Path,
    records: &[CopiedFileRecord],
    total_bytes: u64,
    buffer_bytes: usize,
    kind: BedrockDirectoryKind,
    sink: &dyn BedrockProgressSink,
) -> Result<()> {
    let mut buffer = vec![0_u8; buffer_bytes];
    let total_files = records.len() as u64;
    let mut verified_bytes: u64 = 0;
    let mut last_emit = Instant::now();

    emit_progress(
        sink,
        kind,
        BedrockMigrationStage::Verifying,
        0,
        total_files,
        0,
        total_bytes,
        VERIFY_START_PCT,
        None,
    );

    for (index, record) in records.iter().enumerate() {
        let staged_file = staging_dir.join(&record.rel_path);
        let long_staged = to_windows_long_path(&staged_file);
        let meta = std::fs::symlink_metadata(&long_staged)
            .map_err(|err| map_migration_io_error(&staged_file, err))?;
        if is_reparse_point_or_symlink(&meta) || !meta.is_file() {
            return Err(BedrockError::InvalidPathOrTraversal(format!(
                "Staged migration file '{}' is not a regular file",
                staged_file.display()
            )));
        }
        if meta.len() != record.size {
            return Err(BedrockError::InvalidPathOrTraversal(format!(
                "Verification size mismatch for '{}': expected {} bytes, got {}",
                record.rel_path.display(),
                record.size,
                meta.len()
            )));
        }

        let mut reader =
            File::open(&long_staged).map_err(|err| map_migration_io_error(&staged_file, err))?;
        let mut hasher = Sha256::new();
        let mut read_total: u64 = 0;
        let display_name = record.rel_path.to_string_lossy().into_owned();

        loop {
            let read_len = reader
                .read(&mut buffer)
                .map_err(|err| map_migration_io_error(&staged_file, err))?;
            if read_len == 0 {
                break;
            }
            hasher.update(&buffer[..read_len]);
            let chunk = read_len as u64;
            read_total = read_total.saturating_add(chunk);
            verified_bytes = verified_bytes.saturating_add(chunk);

            if last_emit.elapsed() >= PROGRESS_THROTTLE {
                let pct =
                    scale_percent(VERIFY_START_PCT, VERIFY_END_PCT, verified_bytes, total_bytes);
                emit_progress(
                    sink,
                    kind,
                    BedrockMigrationStage::Verifying,
                    index as u64,
                    total_files,
                    verified_bytes,
                    total_bytes,
                    pct,
                    Some(display_name.clone()),
                );
                last_emit = Instant::now();
            }
        }

        if read_total != record.size {
            return Err(BedrockError::InvalidPathOrTraversal(format!(
                "Verification byte count mismatch for '{}': expected {}, read {read_total}",
                record.rel_path.display(),
                record.size
            )));
        }

        let actual: [u8; 32] = hasher.finalize().into();
        if actual != record.sha256 {
            return Err(BedrockError::InvalidPathOrTraversal(format!(
                "SHA-256 verification failed for '{}'",
                record.rel_path.display()
            )));
        }
    }

    emit_progress(
        sink,
        kind,
        BedrockMigrationStage::Verifying,
        total_files,
        total_files,
        verified_bytes,
        total_bytes,
        VERIFY_END_PCT,
        None,
    );

    Ok(())
}

fn promote_staged_entries(
    staging_dir: &Path,
    target_dir: &Path,
    top_level_entries: &[OsString],
) -> Result<()> {
    let mut promoted: Vec<&OsString> = Vec::with_capacity(top_level_entries.len());
    for entry_name in top_level_entries {
        let staged_entry = staging_dir.join(entry_name);
        let final_entry = target_dir.join(entry_name);
        if let Err(err) = std::fs::rename(
            to_windows_long_path(&staged_entry),
            to_windows_long_path(&final_entry),
        ) {
            for moved_name in promoted.iter().rev() {
                let from = target_dir.join(moved_name);
                let to = staging_dir.join(moved_name);
                if let Err(rollback_err) =
                    std::fs::rename(to_windows_long_path(&from), to_windows_long_path(&to))
                {
                    tracing::warn!(
                        "Failed to roll back promoted migration entry '{}' to '{}': {rollback_err}",
                        from.display(),
                        to.display()
                    );
                }
            }
            return Err(map_migration_io_error(&final_entry, err));
        }
        promoted.push(entry_name);
    }
    Ok(())
}

fn remove_promoted_entries(
    target_dir: &Path,
    top_level_entries: &[OsString],
    created_target_dir: bool,
) {
    for entry_name in top_level_entries {
        let entry_path = target_dir.join(entry_name);
        let long_path = to_windows_long_path(&entry_path);
        let Ok(meta) = std::fs::symlink_metadata(&long_path) else {
            continue;
        };
        if is_reparse_point_or_symlink(&meta) {
            tracing::warn!(
                "Skipping rollback removal of symlink or reparse point '{}'",
                entry_path.display()
            );
            continue;
        }
        let result = if meta.is_dir() {
            std::fs::remove_dir_all(&long_path)
        } else if meta.is_file() {
            std::fs::remove_file(&long_path)
        } else {
            continue;
        };
        if let Err(err) = result {
            tracing::warn!(
                "Failed to roll back migrated entry '{}': {err}",
                entry_path.display()
            );
        }
    }
    if created_target_dir {
        let _ = std::fs::remove_dir(to_windows_long_path(target_dir));
    }
}

fn reregister_dev_mode_packages(
    source_dir: &Path,
    target_dir: &Path,
) -> Result<ReregisteredPackages> {
    #[cfg(windows)]
    {
        use crate::system::{MINECRAFT_PREVIEW_PFN, MINECRAFT_RELEASE_PFN};
        use crate::uwp_backend::UwpAppxBackend;

        let mut tracked = ReregisteredPackages::default();
        for family in [MINECRAFT_RELEASE_PFN, MINECRAFT_PREVIEW_PFN] {
            let packages = UwpAppxBackend::query_installed_packages_for_family(family)?;
            for pkg in packages {
                if !pkg.is_development_mode {
                    continue;
                }
                let Some(ref loc_str) = pkg.installed_location else {
                    continue;
                };
                let old_loc = PathBuf::from(loc_str);
                let Some(rel) = strip_path_prefix(&old_loc, source_dir) else {
                    continue;
                };
                let new_loc = if rel.as_os_str().is_empty() {
                    target_dir.to_path_buf()
                } else {
                    target_dir.join(rel)
                };
                if !new_loc.join("AppxManifest.xml").is_file() {
                    continue;
                }
                if let Err(err) = UwpAppxBackend::register_loose_package(&new_loc) {
                    tracked.rollback_best_effort();
                    return Err(err);
                }
                tracked.entries.push((old_loc, new_loc));
            }
        }
        Ok(tracked)
    }

    #[cfg(not(windows))]
    {
        let _ = (source_dir, target_dir);
        Ok(ReregisteredPackages::default())
    }
}

async fn commit_migration_db(
    pool: &SqlitePool,
    kind: BedrockDirectoryKind,
    source_dir: &Path,
    target_dir: &Path,
    is_reset_to_default: bool,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    let mut tx = pool.begin().await?;

    match kind {
        BedrockDirectoryKind::Versions => {
            let rows = sqlx::query(
                "SELECT uuid, install_dir FROM bedrock_versions WHERE install_dir IS NOT NULL",
            )
            .fetch_all(&mut *tx)
            .await?;

            for row in rows {
                let uuid: String = row.try_get("uuid")?;
                let install_dir: String = row.try_get("install_dir")?;
                if let Some(updated_dir) = rebase_path_prefix(&install_dir, source_dir, target_dir)
                    && updated_dir != install_dir
                {
                    sqlx::query(
                        "UPDATE bedrock_versions SET install_dir = ?, updated_at = ? WHERE uuid = ?",
                    )
                    .bind(&updated_dir)
                    .bind(&now)
                    .bind(&uuid)
                    .execute(&mut *tx)
                    .await?;
                }
            }
        }
        BedrockDirectoryKind::Backups => {
            let rows = sqlx::query("SELECT id, archive_path FROM bedrock_backups")
                .fetch_all(&mut *tx)
                .await?;

            for row in rows {
                let id: String = row.try_get("id")?;
                let archive_path: String = row.try_get("archive_path")?;
                if let Some(updated_path) =
                    rebase_path_prefix(&archive_path, source_dir, target_dir)
                    && updated_path != archive_path
                {
                    sqlx::query("UPDATE bedrock_backups SET archive_path = ? WHERE id = ?")
                        .bind(&updated_path)
                        .bind(&id)
                        .execute(&mut *tx)
                        .await?;
                }
            }
        }
    }

    let setting_key = match kind {
        BedrockDirectoryKind::Versions => "custom_versions_dir",
        BedrockDirectoryKind::Backups => "custom_backups_dir",
    };
    let setting_value: Option<String> = (!is_reset_to_default)
        .then(|| target_dir.to_string_lossy().into_owned());
    let encoded = serde_json::to_string(&setting_value).map_err(|err| {
        BedrockError::DbError(format!("Failed to encode setting '{setting_key}': {err}"))
    })?;

    sqlx::query(
        "INSERT INTO bedrock_settings (key, value, updated_at)
         VALUES (?, ?, ?)
         ON CONFLICT(key) DO UPDATE SET
            value = excluded.value,
            updated_at = excluded.updated_at",
    )
    .bind(setting_key)
    .bind(encoded)
    .bind(&now)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(())
}

fn cleanup_old_source(
    source_dir: &Path,
    default_dir: &Path,
    top_level_entries: &[OsString],
) -> Option<String> {
    let mut warnings = Vec::new();

    for entry_name in top_level_entries {
        let old_entry = source_dir.join(entry_name);
        let long_old = to_windows_long_path(&old_entry);
        let meta = match std::fs::symlink_metadata(&long_old) {
            Ok(meta) => meta,
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            Err(err) => {
                warnings.push(format!(
                    "Failed to inspect old entry '{}': {err}",
                    old_entry.display()
                ));
                continue;
            }
        };
        if is_reparse_point_or_symlink(&meta) {
            warnings.push(format!(
                "Skipped symlink or reparse point '{}'",
                old_entry.display()
            ));
            continue;
        }
        let remove_result = if meta.is_dir() {
            std::fs::remove_dir_all(&long_old)
        } else if meta.is_file() {
            std::fs::remove_file(&long_old)
        } else {
            continue;
        };
        if let Err(err) = remove_result {
            warnings.push(format!(
                "Failed to remove old entry '{}': {err}",
                old_entry.display()
            ));
        }
    }

    if normalize_for_exact_compare(source_dir) != normalize_for_exact_compare(default_dir) {
        let long_source = to_windows_long_path(source_dir);
        if let Ok(meta) = std::fs::symlink_metadata(&long_source)
            && !is_reparse_point_or_symlink(&meta)
            && meta.is_dir()
        {
            match std::fs::read_dir(&long_source) {
                Ok(mut entries) => {
                    if entries.next().is_none()
                        && let Err(err) = std::fs::remove_dir(&long_source)
                    {
                        warnings.push(format!(
                            "Failed to remove empty old directory '{}': {err}",
                            source_dir.display()
                        ));
                    }
                }
                Err(err) => {
                    warnings.push(format!(
                        "Failed to inspect old directory '{}': {err}",
                        source_dir.display()
                    ));
                }
            }
        }
    }

    (!warnings.is_empty()).then(|| warnings.join("; "))
}

fn scale_percent(start: u8, end: u8, done: u64, total: u64) -> u8 {
    if total == 0 {
        return end;
    }
    let span = u64::from(end.saturating_sub(start));
    let scaled = ((done.min(total) as u128 * span as u128) / total as u128) as u8;
    start.saturating_add(scaled).min(end)
}

fn emit_progress(
    sink: &dyn BedrockProgressSink,
    kind: BedrockDirectoryKind,
    stage: BedrockMigrationStage,
    processed_files: u64,
    total_files: u64,
    copied_bytes: u64,
    total_bytes: u64,
    percent: u8,
    current_file: Option<String>,
) {
    sink.on_migration_progress(BedrockDirectoryMigrationProgressEvent {
        kind,
        stage,
        processed_files,
        total_files,
        copied_bytes,
        total_bytes,
        percent,
        current_file,
    });
}

fn map_migration_io_error(path: &Path, err: std::io::Error) -> BedrockError {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        BedrockChannel, BedrockDownloadProgressEvent, BedrockExtractProgressEvent,
        BedrockPackageFormat, BedrockTaskFinishedEvent,
    };
    use crate::{mojang_data, versions};
    use std::sync::Mutex;
    use tempfile::TempDir;

    type TestResult = std::result::Result<(), Box<dyn std::error::Error>>;

    struct RecordingMigrationSink {
        events: Mutex<Vec<BedrockDirectoryMigrationProgressEvent>>,
    }

    impl RecordingMigrationSink {
        fn new() -> Self {
            Self {
                events: Mutex::new(Vec::new()),
            }
        }
    }

    impl BedrockProgressSink for RecordingMigrationSink {
        fn on_download_progress(&self, _event: BedrockDownloadProgressEvent) {}
        fn on_extract_progress(&self, _event: BedrockExtractProgressEvent) {}
        fn on_migration_progress(&self, event: BedrockDirectoryMigrationProgressEvent) {
            if let Ok(mut guard) = self.events.lock() {
                guard.push(event);
            }
        }
        fn on_task_finished(&self, _event: BedrockTaskFinishedEvent) {}
    }

    #[tokio::test]
    async fn versions_migration_verifies_rewrites_db_and_cleans_source() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;

        let uuid = "11111111-2222-3333-4444-555555555555";
        versions::upsert_version_entries(
            state.db.pool(),
            &[versions::ParsedVersionEntry {
                uuid: uuid.to_string(),
                version_name: "1.21.51.1".to_string(),
                update_id: uuid.to_string(),
                revision_number: 1,
                channel: BedrockChannel::Release,
                package_format: BedrockPackageFormat::UwpAppx,
            }],
        )
        .await?;

        let old_version_dir = state.paths.versions_dir().join(uuid);
        let nested_dir = old_version_dir.join("data");
        std::fs::create_dir_all(&nested_dir)?;
        std::fs::write(old_version_dir.join("AppxManifest.xml"), b"<Package/>")?;
        std::fs::write(nested_dir.join("payload.bin"), b"bedrock-payload-bytes")?;
        std::fs::create_dir_all(state.paths.versions_dir().join(".migrating-stale"))?;

        sqlx::query(
            "UPDATE bedrock_versions SET status = 'installed', install_dir = ? WHERE uuid = ?",
        )
        .bind(old_version_dir.to_string_lossy().as_ref())
        .bind(uuid)
        .execute(state.db.pool())
        .await?;

        let target_root = tmp.path().join("moved-versions");
        let plan = state
            .preview_directory_migration(
                BedrockDirectoryKind::Versions,
                Some(target_root.to_string_lossy().into_owned()),
            )
            .await?;
        assert!(!plan.same_directory);
        assert!(!plan.is_reset_to_default);
        assert_eq!(plan.file_count, 2);
        assert_eq!(
            plan.total_bytes,
            (b"<Package/>".len() + b"bedrock-payload-bytes".len()) as u64
        );

        let sink = Arc::new(RecordingMigrationSink::new());
        let result = state
            .migrate_directory(
                BedrockDirectoryKind::Versions,
                Some(target_root.to_string_lossy().into_owned()),
                Arc::clone(&sink) as Arc<dyn BedrockProgressSink>,
            )
            .await?;

        assert_eq!(result.moved_files, 2);
        assert_eq!(result.moved_bytes, plan.total_bytes);
        assert_eq!(
            result.settings.custom_versions_dir.as_deref(),
            Some(target_root.to_string_lossy().as_ref())
        );
        assert!(result.cleanup_warning.is_none());

        let new_version_dir = target_root.join(uuid);
        assert_eq!(
            std::fs::read(new_version_dir.join("AppxManifest.xml"))?,
            b"<Package/>"
        );
        assert_eq!(
            std::fs::read(new_version_dir.join("data").join("payload.bin"))?,
            b"bedrock-payload-bytes"
        );
        assert!(!old_version_dir.exists());
        assert!(!target_root.join(".migrating-stale").exists());
        assert!(state.paths.versions_dir().is_dir());

        let updated_version = versions::fetch_version(state.db.pool(), uuid).await?;
        assert_eq!(
            updated_version.install_dir.as_deref(),
            Some(new_version_dir.to_string_lossy().as_ref())
        );

        let stages: Vec<BedrockMigrationStage> = sink
            .events
            .lock()
            .map_err(|_| "mutex poisoned")?
            .iter()
            .map(|e| e.stage)
            .collect();
        assert!(stages.contains(&BedrockMigrationStage::Scanning));
        assert!(stages.contains(&BedrockMigrationStage::Copying));
        assert!(stages.contains(&BedrockMigrationStage::Verifying));
        assert!(stages.contains(&BedrockMigrationStage::UpdatingDb));
        assert!(stages.contains(&BedrockMigrationStage::CleaningUp));
        assert_eq!(stages.last().copied(), Some(BedrockMigrationStage::Completed));

        state.db.close().await;
        Ok(())
    }

    #[tokio::test]
    async fn backups_migration_rewrites_db_restores_and_resets_to_default() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;
        let live_dir = tmp.path().join("live").join("com.mojang");
        std::fs::create_dir_all(live_dir.join("minecraftWorlds").join("w1"))?;
        std::fs::write(
            live_dir.join("minecraftWorlds").join("w1").join("level.dat"),
            b"world-v1",
        )?;
        std::fs::write(state.paths.com_mojang_backups_dir().join("stale.zip.part"), b"part")?;

        let settings = state.get_settings().await?;
        let backup = mojang_data::create_com_mojang_backup_with_live_dir(
            state.db.pool(),
            &state.paths,
            &settings,
            None,
            "Before Move".to_string(),
            &live_dir,
        )
        .await?;
        let old_archive = PathBuf::from(&backup.archive_path);
        let archive_name = old_archive.file_name().ok_or("missing archive filename")?.to_owned();

        let custom_backups = tmp.path().join("custom-backups");
        let sink = Arc::new(RecordingMigrationSink::new());
        let moved = state
            .migrate_directory(
                BedrockDirectoryKind::Backups,
                Some(custom_backups.to_string_lossy().into_owned()),
                Arc::clone(&sink) as Arc<dyn BedrockProgressSink>,
            )
            .await?;

        let expected_new_archive = custom_backups.join(&archive_name);
        assert_eq!(moved.moved_files, 1);
        assert_eq!(
            moved.settings.custom_backups_dir.as_deref(),
            Some(custom_backups.to_string_lossy().as_ref())
        );
        assert!(!old_archive.exists());
        assert!(!custom_backups.join("stale.zip.part").exists());
        assert!(expected_new_archive.is_file());

        let listed = state.list_backups(None).await?;
        assert_eq!(
            PathBuf::from(&listed[0].archive_path),
            expected_new_archive
        );

        std::fs::write(
            live_dir.join("minecraftWorlds").join("w1").join("level.dat"),
            b"corrupted",
        )?;
        mojang_data::restore_com_mojang_backup_with_live_dir(
            state.db.pool(),
            &state.paths,
            &moved.settings,
            &backup.id,
            &live_dir,
        )
        .await?;
        assert_eq!(
            std::fs::read(live_dir.join("minecraftWorlds").join("w1").join("level.dat"))?,
            b"world-v1"
        );

        let reset = state
            .migrate_directory(
                BedrockDirectoryKind::Backups,
                None,
                sink as Arc<dyn BedrockProgressSink>,
            )
            .await?;
        assert_eq!(reset.moved_files, 1);
        assert!(reset.settings.custom_backups_dir.is_none());
        assert!(!custom_backups.exists());
        assert!(old_archive.is_file());

        let after_reset = state.list_backups(None).await?;
        assert_eq!(PathBuf::from(&after_reset[0].archive_path), old_archive);

        state.db.close().await;
        Ok(())
    }

    #[tokio::test]
    async fn migration_guards_nested_conflict_and_same_directory() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;

        let same_plan = state
            .preview_directory_migration(BedrockDirectoryKind::Versions, None)
            .await?;
        assert!(same_plan.same_directory);
        assert!(same_plan.is_reset_to_default);

        let nested_inside = state.paths.versions_dir().join("nested");
        let nested_err = state
            .preview_directory_migration(
                BedrockDirectoryKind::Versions,
                Some(nested_inside.to_string_lossy().into_owned()),
            )
            .await;
        assert!(matches!(
            nested_err,
            Err(BedrockError::InvalidPathOrTraversal(_))
        ));

        let parent_dir = state.paths.root().to_path_buf();
        let parent_err = state
            .preview_directory_migration(
                BedrockDirectoryKind::Versions,
                Some(parent_dir.to_string_lossy().into_owned()),
            )
            .await;
        assert!(matches!(
            parent_err,
            Err(BedrockError::InvalidPathOrTraversal(_))
        ));

        let source_file = state.paths.com_mojang_backups_dir().join("dup.zip");
        std::fs::write(&source_file, b"source-bytes")?;

        let target_dir = tmp.path().join("conflict-backups");
        std::fs::create_dir_all(&target_dir)?;
        let existing_target = target_dir.join("dup.zip");
        std::fs::write(&existing_target, b"target-bytes")?;

        let preview_conflict_err = state
            .preview_directory_migration(
                BedrockDirectoryKind::Backups,
                Some(target_dir.to_string_lossy().into_owned()),
            )
            .await;
        assert!(matches!(
            preview_conflict_err,
            Err(BedrockError::AlreadyExists(_))
        ));

        let sink = Arc::new(RecordingMigrationSink::new());
        let conflict_err = state
            .migrate_directory(
                BedrockDirectoryKind::Backups,
                Some(target_dir.to_string_lossy().into_owned()),
                sink,
            )
            .await;
        assert!(matches!(conflict_err, Err(BedrockError::AlreadyExists(_))));
        assert_eq!(std::fs::read(&source_file)?, b"source-bytes");
        assert_eq!(std::fs::read(&existing_target)?, b"target-bytes");

        state.db.close().await;
        Ok(())
    }
}
