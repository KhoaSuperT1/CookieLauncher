use crate::db::BedrockDb;
use crate::downloader::{BedrockProgressSink, CleanupDirGuard};
use crate::error::{BedrockError, Result, is_io_locked_or_access_denied};
use crate::installations::is_reparse_point_or_symlink;
use crate::models::{
    BedrockDirectoryKind, BedrockDirectoryMigrationPlan, BedrockDirectoryMigrationProgressEvent,
    BedrockDirectoryMigrationResult, BedrockMigrationStage, BedrockSettings,
    MAX_DOWNLOAD_BUFFER_BYTES, MIN_DOWNLOAD_BUFFER_BYTES,
};
use crate::paths::{
    BedrockPaths, to_windows_long_path, validate_custom_dir_path, write_custom_root_config,
};
use crate::system::{find_free_disk_bytes_opt, is_bedrock_running, is_bedrock_running_async};
use crate::versions::normalize_path_for_compare;
use crate::{BedrockState, BedrockStorage};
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
const MIGRATION_PROMOTE_MARKER_FILE: &str = ".cookielauncher-migration-in-progress.json";
const ROOT_DB_WAL_FILE: &str = "bedrock.db-wal";
const ROOT_DB_SHM_FILE: &str = "bedrock.db-shm";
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

#[derive(serde::Serialize, serde::Deserialize)]
struct MigrationPromoteMarker {
    kind: BedrockDirectoryKind,
    source_dir: String,
    entries: Vec<String>,
}

#[derive(Default)]
struct ReregisteredPackages {
    #[cfg(windows)]
    entries: Vec<(String, PathBuf, PathBuf)>,
    #[cfg(windows)]
    unregistered_old_locs: Vec<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RollbackOutcome {
    FullyRolledBack,
    FilesAtSourceUwpFailed,
    FilesAtTarget,
}

impl ReregisteredPackages {
    fn rollback_best_effort(&self) -> bool {
        #[cfg(windows)]
        {
            let mut all_ok = true;
            for (full_name, old_loc, _new_loc) in self.entries.iter().rev() {
                let _ = crate::uwp_backend::UwpAppxBackend::remove_package_preserving_data(
                    full_name,
                );
                if let Err(err) = crate::uwp_backend::UwpAppxBackend::register_loose_package(old_loc)
                {
                    all_ok = false;
                    tracing::warn!(
                        "Failed to restore UWP package registration at '{}': {err}",
                        old_loc.display()
                    );
                }
            }
            for old_loc in self.unregistered_old_locs.iter().rev() {
                if let Err(err) = crate::uwp_backend::UwpAppxBackend::register_loose_package(old_loc)
                {
                    all_ok = false;
                    tracing::warn!(
                        "Failed to restore UWP package registration at '{}': {err}",
                        old_loc.display()
                    );
                }
            }
            all_ok
        }
        #[cfg(not(windows))]
        {
            true
        }
    }

    fn rollback_with_files(
        &self,
        source_dir: &Path,
        target_dir: &Path,
        top_level_entries: &[OsString],
        created_target_dir: bool,
        moved_via_same_volume_rename: bool,
    ) -> RollbackOutcome {
        if moved_via_same_volume_rename {
            #[cfg(windows)]
            {
                for (full_name, _old_loc, _new_loc) in self.entries.iter().rev() {
                    let _ = crate::uwp_backend::UwpAppxBackend::remove_package_preserving_data(
                        full_name,
                    );
                }
            }
            let renamed_all =
                rename_entries_back(target_dir, source_dir, top_level_entries, created_target_dir);
            if !renamed_all {
                #[cfg(windows)]
                {
                    for (_full_name, _old_loc, new_loc) in self.entries.iter().rev() {
                        if let Err(err) =
                            crate::uwp_backend::UwpAppxBackend::register_loose_package(new_loc)
                        {
                            tracing::warn!(
                                "Failed to re-register UWP package at '{}' after rename rollback failure: {err}",
                                new_loc.display()
                            );
                        }
                    }
                }
                return RollbackOutcome::FilesAtTarget;
            }
            #[cfg(windows)]
            {
                let mut all_ok = true;
                for old_loc in self.unregistered_old_locs.iter().rev() {
                    if let Err(err) =
                        crate::uwp_backend::UwpAppxBackend::register_loose_package(old_loc)
                    {
                        all_ok = false;
                        tracing::warn!(
                            "Failed to restore UWP package registration at '{}': {err}",
                            old_loc.display()
                        );
                    }
                }
                for (_full_name, old_loc, _new_loc) in self.entries.iter().rev() {
                    if let Err(err) =
                        crate::uwp_backend::UwpAppxBackend::register_loose_package(old_loc)
                    {
                        all_ok = false;
                        tracing::warn!(
                            "Failed to restore UWP package registration at '{}': {err}",
                            old_loc.display()
                        );
                    }
                }
                if all_ok {
                    RollbackOutcome::FullyRolledBack
                } else {
                    RollbackOutcome::FilesAtSourceUwpFailed
                }
            }
            #[cfg(not(windows))]
            {
                RollbackOutcome::FullyRolledBack
            }
        } else if self.rollback_best_effort() {
            remove_promoted_entries(target_dir, top_level_entries, created_target_dir);
            RollbackOutcome::FullyRolledBack
        } else {
            RollbackOutcome::FilesAtTarget
        }
    }
}

struct RootDbPathSnapshot {
    versions: Vec<(String, String)>,
    backups: Vec<(String, String)>,
}

pub async fn preview_directory_migration(
    state: &BedrockState,
    kind: BedrockDirectoryKind,
    destination_dir: Option<String>,
) -> Result<BedrockDirectoryMigrationPlan> {
    let (paths, db) = {
        let storage = state.storage_read().await?;
        (storage.paths.clone(), storage.db.clone())
    };
    let settings = crate::settings::get_settings(db.pool()).await?;
    let dirs = resolve_and_validate_dirs(
        &paths,
        &settings,
        &state.default_root,
        state.root_config_path.as_deref(),
        kind,
        destination_dir,
    )?;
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
    if kind == BedrockDirectoryKind::Root {
        return migrate_root_directory(state, destination_dir, sink).await;
    }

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

    if is_bedrock_running_async().await {
        return Err(BedrockError::GameAlreadyRunning(
            "Close Minecraft Bedrock Edition before migrating directories".to_string(),
        ));
    }

    let (paths, db) = {
        let storage = state.storage_read().await?;
        (storage.paths.clone(), storage.db.clone())
    };
    let settings = crate::settings::get_settings(db.pool()).await?;
    let dirs = resolve_and_validate_dirs(
        &paths,
        &settings,
        &state.default_root,
        state.root_config_path.as_deref(),
        kind,
        destination_dir,
    )?;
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
    let (scan, free_disk_bytes, is_same_vol) = tokio::task::spawn_blocking(move || -> Result<_> {
        ensure_dir_not_reparse(&source_for_scan)?;
        ensure_dir_not_reparse(&target_for_scan)?;
        reject_nested_paths(&source_for_scan, &target_for_scan)?;
        recover_interrupted_promote_if_matching(&target_for_scan, kind, &source_for_scan)?;
        let summary = scan_source_directory_for_kind(&source_for_scan, kind)?;
        check_destination_conflicts(&target_for_scan, &summary.top_level_entries)?;
        let same_vol = same_volume(&source_for_scan, &target_for_scan);
        let free = find_free_disk_bytes_opt(&target_for_scan);
        Ok((summary, free, same_vol))
    })
    .await
    .map_err(|err| BedrockError::WinRtError(format!("Directory scan worker failed: {err}")))??;

    let skip_space_check = is_same_vol && scan.file_count > 0;
    if !skip_space_check && !has_sufficient_disk_space(scan.total_bytes, free_disk_bytes) {
        let required = scan.total_bytes.saturating_add(MIGRATION_SPACE_HEADROOM_BYTES);
        let found = free_disk_bytes.unwrap_or(0);
        return Err(BedrockError::InsufficientDiskSpace(format!(
            "Need at least {required} bytes free at '{}', found {found}",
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

    let (created_target_dir, moved_files, moved_bytes, moved_via_same_volume_rename) =
        tokio::task::spawn_blocking(move || -> Result<(bool, u64, u64, bool)> {
            move_entries_with_verification(
                &copy_source,
                &copy_target,
                &copy_entries,
                total_files,
                total_bytes,
                buffer_bytes,
                is_same_vol,
                free_disk_bytes,
                kind,
                stage_sink.as_ref(),
            )
        })
        .await
        .map_err(|err| BedrockError::WinRtError(format!("Directory copy worker failed: {err}")))??;

    let mut reregistered = ReregisteredPackages::default();
    if kind == BedrockDirectoryKind::Versions && moved_files > 0 {
        let src_uwp = dirs.source_dir.clone();
        let dst_uwp = dirs.target_dir.clone();
        let source_rb = dirs.source_dir.clone();
        let target_rb = dirs.target_dir.clone();
        let entries_rb = top_level_entries.clone();
        let uwp_result = tokio::task::spawn_blocking(move || {
            match reregister_dev_mode_packages(&src_uwp, &dst_uwp) {
                Ok(tracked) => Ok(tracked),
                Err((err, tracked)) => {
                    let rollback_ok = tracked.rollback_with_files(
                        &source_rb,
                        &target_rb,
                        &entries_rb,
                        created_target_dir,
                        moved_via_same_volume_rename,
                    );
                    Err((err, rollback_ok))
                }
            }
        })
        .await;

        match uwp_result {
            Ok(Ok(tracked)) => {
                reregistered = tracked;
            }
            Ok(Err((err, outcome))) => {
                return match outcome {
                    RollbackOutcome::FullyRolledBack => Err(err),
                    RollbackOutcome::FilesAtSourceUwpFailed => Err(BedrockError::WinRtError(format!(
                        "{err}. Files were restored to '{}' but restoring Windows UWP package registration failed.",
                        dirs.source_dir.display()
                    ))),
                    RollbackOutcome::FilesAtTarget => Err(BedrockError::WinRtError(format!(
                        "{err}. Migrated files were preserved at '{}' to avoid breaking Windows UWP package registration.",
                        dirs.target_dir.display()
                    ))),
                };
            }
            Err(join_err) => {
                return Err(BedrockError::WinRtError(format!(
                    "UWP re-registration worker failed: {join_err}"
                )));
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
        db.pool(),
        kind,
        &dirs.source_dir,
        &dirs.target_dir,
        dirs.is_reset_to_default,
    )
    .await;

    if let Err(err) = db_result {
        let source_rb = dirs.source_dir.clone();
        let target_rb = dirs.target_dir.clone();
        let entries_rb = top_level_entries.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            reregistered.rollback_with_files(
                &source_rb,
                &target_rb,
                &entries_rb,
                created_target_dir,
                moved_via_same_volume_rename,
            )
        })
        .await
        .unwrap_or(RollbackOutcome::FilesAtTarget);
        return match outcome {
            RollbackOutcome::FullyRolledBack => Err(err),
            RollbackOutcome::FilesAtSourceUwpFailed => Err(BedrockError::WinRtError(format!(
                "{err}. Files were restored to '{}' but restoring Windows UWP package registration failed.",
                dirs.source_dir.display()
            ))),
            RollbackOutcome::FilesAtTarget => Err(BedrockError::WinRtError(format!(
                "{err}. Migrated files were preserved at '{}' to avoid breaking Windows UWP package registration.",
                dirs.target_dir.display()
            ))),
        };
    }

    if !moved_via_same_volume_rename {
        let marker_target = dirs.target_dir.clone();
        let _ = tokio::task::spawn_blocking(move || remove_promote_marker(&marker_target)).await;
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
        cleanup_old_source(
            &cleanup_source,
            &cleanup_default,
            &cleanup_entries,
            moved_via_same_volume_rename,
            false,
        )
    })
    .await
    .map_err(|err| format!("Cleanup worker failed: {err}"))
    .unwrap_or_else(Some);

    let updated_settings = crate::settings::get_settings(db.pool()).await?;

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

async fn restore_old_storage(
    storage_guard: &mut Option<BedrockStorage>,
    old_paths: &BedrockPaths,
) {
    if storage_guard.is_none() {
        match BedrockDb::open(old_paths).await {
            Ok(db) => {
                *storage_guard = Some(BedrockStorage {
                    paths: old_paths.clone(),
                    db,
                });
            }
            Err(reopen_err) => {
                tracing::error!(
                    "Failed to reopen original Bedrock database at '{}': {reopen_err}",
                    old_paths.db_path().display()
                );
            }
        }
    }
}

fn move_entries_with_verification(
    copy_source: &Path,
    copy_target: &Path,
    copy_entries: &[OsString],
    total_files: u64,
    total_bytes: u64,
    buffer_bytes: usize,
    is_same_vol: bool,
    free_disk_bytes: Option<u64>,
    kind: BedrockDirectoryKind,
    stage_sink: &dyn BedrockProgressSink,
) -> Result<(bool, u64, u64, bool)> {
    let created_target_dir = ensure_target_directory_exists(copy_target)?;
    let mut created_guard = CreatedTargetGuard::new(copy_target.to_path_buf(), created_target_dir);

    if !copy_entries.is_empty() {
        if is_same_vol
            && total_files > 0
            && try_rename_entries_same_volume(copy_source, copy_target, copy_entries)?
        {
            emit_progress(
                stage_sink,
                kind,
                BedrockMigrationStage::Copying,
                total_files,
                total_files,
                total_bytes,
                total_bytes,
                COPY_END_PCT,
                None,
            );
            emit_progress(
                stage_sink,
                kind,
                BedrockMigrationStage::Verifying,
                total_files,
                total_files,
                total_bytes,
                total_bytes,
                VERIFY_END_PCT,
                None,
            );
            created_guard.disarm();
            return Ok((created_target_dir, total_files, total_bytes, true));
        }

        if !has_sufficient_disk_space(total_bytes, free_disk_bytes) {
            let required = total_bytes.saturating_add(MIGRATION_SPACE_HEADROOM_BYTES);
            let found = free_disk_bytes.unwrap_or(0);
            return Err(BedrockError::InsufficientDiskSpace(format!(
                "Need at least {required} bytes free at '{}', found {found}",
                copy_target.display()
            )));
        }

        let staging_dir = copy_target.join(format!(".migrating-{}", Uuid::new_v4()));
        let long_staging = to_windows_long_path(&staging_dir);
        std::fs::create_dir_all(&long_staging)
            .map_err(|err| map_migration_io_error(&staging_dir, err))?;
        let mut staging_guard = CleanupDirGuard::new(staging_dir.clone());

        let copy_output = copy_entries_with_sha256(
            copy_source,
            &staging_dir,
            copy_entries,
            total_files,
            total_bytes,
            buffer_bytes,
            kind,
            stage_sink,
        )?;

        verify_copied_entries_sha256(
            &staging_dir,
            &copy_output.records,
            copy_output.total_bytes,
            buffer_bytes,
            kind,
            stage_sink,
        )?;

        write_promote_marker(copy_target, kind, copy_source, copy_entries)?;
        if let Err((err, rolled_back_all)) =
            promote_staged_entries(&staging_dir, copy_target, copy_entries)
        {
            if rolled_back_all {
                remove_promote_marker(copy_target);
            }
            return Err(err);
        }
        let _ = std::fs::remove_dir(&long_staging);
        staging_guard.disarm();
        created_guard.disarm();
        Ok((
            created_target_dir,
            copy_output.records.len() as u64,
            copy_output.total_bytes,
            false,
        ))
    } else {
        created_guard.disarm();
        Ok((created_target_dir, 0, 0, false))
    }
}

async fn migrate_root_directory(
    state: &BedrockState,
    destination_dir: Option<String>,
    sink: Arc<dyn BedrockProgressSink>,
) -> Result<BedrockDirectoryMigrationResult> {
    let kind = BedrockDirectoryKind::Root;
    let _guard = state.launch_lock.try_lock().map_err(|_| {
        BedrockError::IoLocked(
            "Another Bedrock launch, backup, restore, or directory operation is already in progress"
                .to_string(),
        )
    })?;

    let mut storage_guard = state.storage.write().await;

    if state.task_manager.has_active_tasks() {
        return Err(BedrockError::IoLocked(
            "Wait for active Bedrock download or file operations to finish before migrating directories"
                .to_string(),
        ));
    }

    if is_bedrock_running_async().await {
        return Err(BedrockError::GameAlreadyRunning(
            "Close Minecraft Bedrock Edition before migrating directories".to_string(),
        ));
    }

    let (old_paths, old_settings, old_pool) = {
        let storage = storage_guard
            .as_ref()
            .ok_or_else(|| BedrockError::DbError("Bedrock storage is closed".to_string()))?;
        (
            storage.paths.clone(),
            crate::settings::get_settings(storage.db.pool()).await?,
            storage.db.pool().clone(),
        )
    };

    let dirs = resolve_and_validate_dirs(
        &old_paths,
        &old_settings,
        &state.default_root,
        state.root_config_path.as_deref(),
        kind,
        destination_dir,
    )?;
    let old_dir_str = dirs.source_dir.to_string_lossy().into_owned();
    let new_dir_str = dirs.target_dir.to_string_lossy().into_owned();

    if dirs.same_directory {
        return Ok(BedrockDirectoryMigrationResult {
            kind,
            old_dir: old_dir_str,
            new_dir: new_dir_str,
            moved_files: 0,
            moved_bytes: 0,
            settings: old_settings,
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

    let pre_source = dirs.source_dir.clone();
    let pre_target = dirs.target_dir.clone();
    let (pre_scan, pre_free_disk_bytes, pre_same_vol) =
        tokio::task::spawn_blocking(move || -> Result<_> {
            ensure_dir_not_reparse(&pre_source)?;
            ensure_dir_not_reparse(&pre_target)?;
            reject_nested_paths(&pre_source, &pre_target)?;
            recover_interrupted_promote_if_matching(&pre_target, kind, &pre_source)?;
            let summary = scan_source_directory_for_kind(&pre_source, kind)?;
            check_destination_conflicts(&pre_target, &summary.top_level_entries)?;
            let same_vol = same_volume(&pre_source, &pre_target);
            let free = find_free_disk_bytes_opt(&pre_target);
            Ok((summary, free, same_vol))
        })
        .await
        .map_err(|err| BedrockError::WinRtError(format!("Directory scan worker failed: {err}")))??;

    let pre_skip_space_check = pre_same_vol && pre_scan.file_count > 0;
    if !pre_skip_space_check && !has_sufficient_disk_space(pre_scan.total_bytes, pre_free_disk_bytes)
    {
        let required = pre_scan
            .total_bytes
            .saturating_add(MIGRATION_SPACE_HEADROOM_BYTES);
        let found = pre_free_disk_bytes.unwrap_or(0);
        return Err(BedrockError::InsufficientDiskSpace(format!(
            "Need at least {required} bytes free at '{}', found {found}",
            dirs.target_dir.display()
        )));
    }

    let checkpoint_row = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .fetch_one(&old_pool)
        .await?;
    let busy: i64 = checkpoint_row.try_get(0)?;
    drop(old_pool);
    if busy != 0 {
        return Err(BedrockError::IoLocked(
            "Database is busy and could not flush WAL before moving data root".to_string(),
        ));
    }

    if let Some(old_storage) = storage_guard.take() {
        old_storage.db.close().await;
    }

    let post_source = dirs.source_dir.clone();
    let post_target = dirs.target_dir.clone();
    let post_scan_result = tokio::task::spawn_blocking(move || -> Result<_> {
        ensure_root_wal_empty(&post_source)?;
        let summary = scan_source_directory_for_kind(&post_source, kind)?;
        check_destination_conflicts(&post_target, &summary.top_level_entries)?;
        let same_vol = same_volume(&post_source, &post_target);
        let free = find_free_disk_bytes_opt(&post_target);
        Ok((summary, free, same_vol))
    })
    .await
    .map_err(|err| BedrockError::WinRtError(format!("Directory scan worker failed: {err}")));

    let (scan, free_disk_bytes, is_same_vol) = match post_scan_result {
        Ok(Ok(values)) => values,
        Ok(Err(err)) | Err(err) => {
            restore_old_storage(&mut storage_guard, &old_paths).await;
            return Err(err);
        }
    };

    let skip_space_check = is_same_vol && scan.file_count > 0;
    if !skip_space_check && !has_sufficient_disk_space(scan.total_bytes, free_disk_bytes) {
        let required = scan.total_bytes.saturating_add(MIGRATION_SPACE_HEADROOM_BYTES);
        let found = free_disk_bytes.unwrap_or(0);
        restore_old_storage(&mut storage_guard, &old_paths).await;
        return Err(BedrockError::InsufficientDiskSpace(format!(
            "Need at least {required} bytes free at '{}', found {found}",
            dirs.target_dir.display()
        )));
    }

    let buffer_bytes = (old_settings.download_buffer_bytes as usize)
        .clamp(MIN_DOWNLOAD_BUFFER_BYTES as usize, MAX_DOWNLOAD_BUFFER_BYTES as usize);

    let copy_source = dirs.source_dir.clone();
    let copy_target = dirs.target_dir.clone();
    let top_level_entries = scan.top_level_entries;
    let copy_entries = top_level_entries.clone();
    let total_files = scan.file_count;
    let total_bytes = scan.total_bytes;
    let stage_sink = Arc::clone(&sink);

    let move_result = tokio::task::spawn_blocking(move || -> Result<(bool, u64, u64, bool)> {
        move_entries_with_verification(
            &copy_source,
            &copy_target,
            &copy_entries,
            total_files,
            total_bytes,
            buffer_bytes,
            is_same_vol,
            free_disk_bytes,
            kind,
            stage_sink.as_ref(),
        )
    })
    .await
    .map_err(|err| BedrockError::WinRtError(format!("Directory copy worker failed: {err}")));

    let (created_target_dir, moved_files, moved_bytes, moved_via_same_volume_rename) =
        match move_result {
            Ok(Ok(values)) => values,
            Ok(Err(err)) | Err(err) => {
                restore_old_storage(&mut storage_guard, &old_paths).await;
                return Err(err);
            }
        };

    let mut reregistered = ReregisteredPackages::default();
    if moved_files > 0 {
        let src_uwp = dirs.source_dir.clone();
        let dst_uwp = dirs.target_dir.clone();
        let source_rb = dirs.source_dir.clone();
        let target_rb = dirs.target_dir.clone();
        let entries_rb = top_level_entries.clone();
        let uwp_result = tokio::task::spawn_blocking(move || {
            match reregister_dev_mode_packages(&src_uwp, &dst_uwp) {
                Ok(tracked) => Ok(tracked),
                Err((err, tracked)) => {
                    let rollback_ok = tracked.rollback_with_files(
                        &source_rb,
                        &target_rb,
                        &entries_rb,
                        created_target_dir,
                        moved_via_same_volume_rename,
                    );
                    Err((err, rollback_ok))
                }
            }
        })
        .await;

        match uwp_result {
            Ok(Ok(tracked)) => {
                reregistered = tracked;
            }
            Ok(Err((err, outcome))) => {
                return match outcome {
                    RollbackOutcome::FullyRolledBack => {
                        restore_old_storage(&mut storage_guard, &old_paths).await;
                        Err(err)
                    }
                    RollbackOutcome::FilesAtSourceUwpFailed => {
                        restore_old_storage(&mut storage_guard, &old_paths).await;
                        Err(BedrockError::WinRtError(format!(
                            "{err}. Files were restored to '{}' but restoring Windows UWP package registration failed.",
                            dirs.source_dir.display()
                        )))
                    }
                    RollbackOutcome::FilesAtTarget => {
                        let fallback_paths = BedrockPaths::from_root(dirs.target_dir.clone());
                        restore_old_storage(&mut storage_guard, &fallback_paths).await;
                        Err(BedrockError::WinRtError(format!(
                            "{err}. Migrated files were preserved at '{}' to avoid breaking Windows UWP package registration. bedrock-root.json still points to '{}'.",
                            dirs.target_dir.display(),
                            dirs.source_dir.display()
                        )))
                    }
                };
            }
            Err(join_err) => {
                restore_old_storage(&mut storage_guard, &old_paths).await;
                return Err(BedrockError::WinRtError(format!(
                    "UWP re-registration worker failed: {join_err}"
                )));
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

    let new_paths = BedrockPaths::from_root(dirs.target_dir.clone());
    let new_db_result: Result<(BedrockDb, BedrockSettings, RootDbPathSnapshot)> = async {
        let db = BedrockDb::open(&new_paths).await?;
        let check_res: Result<(BedrockSettings, RootDbPathSnapshot)> = async {
            let check: String = sqlx::query_scalar("PRAGMA integrity_check(1)")
                .fetch_one(db.pool())
                .await?;
            if !check.eq_ignore_ascii_case("ok") {
                return Err(BedrockError::DbError(format!(
                    "SQLite integrity check failed after migration: {check}"
                )));
            }
            let snapshot = commit_root_migration_db(
                db.pool(),
                &old_settings,
                &new_paths,
                &dirs.source_dir,
                &dirs.target_dir,
            )
            .await?;
            let updated_settings = crate::settings::get_settings(db.pool()).await?;
            Ok((updated_settings, snapshot))
        }
        .await;
        match check_res {
            Ok((updated_settings, snapshot)) => Ok((db, updated_settings, snapshot)),
            Err(err) => {
                db.close().await;
                Err(err)
            }
        }
    }
    .await;

    let (new_db, updated_settings, db_snapshot) = match new_db_result {
        Ok(values) => values,
        Err(err) => {
            let source_rb = dirs.source_dir.clone();
            let target_rb = dirs.target_dir.clone();
            let entries_rb = top_level_entries.clone();
            let outcome = tokio::task::spawn_blocking(move || {
                reregistered.rollback_with_files(
                    &source_rb,
                    &target_rb,
                    &entries_rb,
                    created_target_dir,
                    moved_via_same_volume_rename,
                )
            })
            .await
            .unwrap_or(RollbackOutcome::FilesAtTarget);
            return match outcome {
                RollbackOutcome::FullyRolledBack => {
                    restore_old_storage(&mut storage_guard, &old_paths).await;
                    Err(err)
                }
                RollbackOutcome::FilesAtSourceUwpFailed => {
                    restore_old_storage(&mut storage_guard, &old_paths).await;
                    Err(BedrockError::WinRtError(format!(
                        "{err}. Files were restored to '{}' but restoring Windows UWP package registration failed.",
                        dirs.source_dir.display()
                    )))
                }
                RollbackOutcome::FilesAtTarget => {
                    restore_old_storage(&mut storage_guard, &new_paths).await;
                    Err(BedrockError::WinRtError(format!(
                        "{err}. Migrated files were preserved at '{}' to avoid breaking Windows UWP package registration. bedrock-root.json still points to '{}'.",
                        dirs.target_dir.display(),
                        dirs.source_dir.display()
                    )))
                }
            };
        }
    };

    if let Some(ref cfg_path) = state.root_config_path {
        let cfg_path_owned = cfg_path.clone();
        let custom_root = (!dirs.is_reset_to_default).then(|| dirs.target_dir.clone());
        let cfg_res = tokio::task::spawn_blocking(move || {
            write_custom_root_config(&cfg_path_owned, custom_root.as_deref())
        })
        .await
        .map_err(|err| BedrockError::WinRtError(format!("Root config writer failed: {err}")));

        if let Err(err) = match cfg_res {
            Ok(inner) => inner,
            Err(err) => Err(err),
        } {
            let mut db_rollback_ok = true;
            if moved_via_same_volume_rename {
                let rb_db = rollback_root_migration_db(
                    new_db.pool(),
                    &old_settings,
                    &db_snapshot,
                )
                .await;
                if let Err(rb_err) = rb_db {
                    db_rollback_ok = false;
                    tracing::error!("Failed to roll back database paths after root config error: {rb_err}");
                } else {
                    match sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
                        .fetch_one(new_db.pool())
                        .await
                    {
                        Ok(row) => match row.try_get::<i64, _>(0) {
                            Ok(0) => {}
                            Ok(_) => {
                                db_rollback_ok = false;
                                tracing::error!("Database WAL checkpoint remained busy during root config rollback");
                            }
                            Err(col_err) => {
                                db_rollback_ok = false;
                                tracing::error!("Failed to inspect WAL checkpoint result during root config rollback: {col_err}");
                            }
                        },
                        Err(cp_err) => {
                            db_rollback_ok = false;
                            tracing::error!("Failed to checkpoint database during root config rollback: {cp_err}");
                        }
                    }
                }
            }
            if !db_rollback_ok {
                *storage_guard = Some(BedrockStorage {
                    paths: new_paths,
                    db: new_db,
                });
                return Err(BedrockError::WinRtError(format!(
                    "{err}. Migrated files were preserved at '{}' because database rollback failed. bedrock-root.json still references '{}', so restarting will open the old path unless updated or restored manually.",
                    dirs.target_dir.display(),
                    dirs.source_dir.display()
                )));
            }
            new_db.close().await;
            let source_rb = dirs.source_dir.clone();
            let target_rb = dirs.target_dir.clone();
            let entries_rb = top_level_entries.clone();
            let outcome = tokio::task::spawn_blocking(move || {
                reregistered.rollback_with_files(
                    &source_rb,
                    &target_rb,
                    &entries_rb,
                    created_target_dir,
                    moved_via_same_volume_rename,
                )
            })
            .await
            .unwrap_or(RollbackOutcome::FilesAtTarget);
            return match outcome {
                RollbackOutcome::FullyRolledBack => {
                    restore_old_storage(&mut storage_guard, &old_paths).await;
                    Err(err)
                }
                RollbackOutcome::FilesAtSourceUwpFailed => {
                    restore_old_storage(&mut storage_guard, &old_paths).await;
                    Err(BedrockError::WinRtError(format!(
                        "{err}. Files were restored to '{}' but restoring Windows UWP package registration failed.",
                        dirs.source_dir.display()
                    )))
                }
                RollbackOutcome::FilesAtTarget => {
                    restore_old_storage(&mut storage_guard, &new_paths).await;
                    Err(BedrockError::WinRtError(format!(
                        "{err}. Migrated files were preserved at '{}' to avoid breaking Windows UWP package registration. bedrock-root.json still references '{}', so restarting will open the old path unless updated or restored manually.",
                        dirs.target_dir.display(),
                        dirs.source_dir.display()
                    )))
                }
            };
        }
    }

    *storage_guard = Some(BedrockStorage {
        paths: new_paths,
        db: new_db,
    });
    drop(storage_guard);

    if !moved_via_same_volume_rename {
        let marker_target = dirs.target_dir.clone();
        let _ = tokio::task::spawn_blocking(move || remove_promote_marker(&marker_target)).await;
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
        cleanup_old_source(
            &cleanup_source,
            &cleanup_default,
            &cleanup_entries,
            moved_via_same_volume_rename,
            true,
        )
    })
    .await
    .map_err(|err| format!("Cleanup worker failed: {err}"))
    .unwrap_or_else(Some);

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
        BedrockDirectoryKind::Root => "Custom data root directory",
        BedrockDirectoryKind::Versions => "Custom versions directory",
        BedrockDirectoryKind::Backups => "Custom backups directory",
    }
}

fn paths_equal_lex_or_canon(left: &Path, right: &Path) -> bool {
    if normalize_for_exact_compare(left) == normalize_for_exact_compare(right) {
        return true;
    }
    if let (Some(canon_left), Some(canon_right)) = (
        resolve_canonical_with_missing_tail(left),
        resolve_canonical_with_missing_tail(right),
    ) {
        return normalize_for_exact_compare(&canon_left)
            == normalize_for_exact_compare(&canon_right);
    }
    false
}

fn is_same_or_descendant_lex_or_canon(candidate: &Path, base: &Path) -> bool {
    if is_same_or_descendant(candidate, base) {
        return true;
    }
    if let (Some(canon_candidate), Some(canon_base)) = (
        resolve_canonical_with_missing_tail(candidate),
        resolve_canonical_with_missing_tail(base),
    ) {
        return is_same_or_descendant(&canon_candidate, &canon_base);
    }
    false
}

fn resolve_and_validate_dirs(
    paths: &BedrockPaths,
    settings: &BedrockSettings,
    default_root: &Path,
    root_config_path: Option<&Path>,
    kind: BedrockDirectoryKind,
    destination_dir: Option<String>,
) -> Result<ResolvedMigrationDirs> {
    let default_dir = match kind {
        BedrockDirectoryKind::Root => default_root.to_path_buf(),
        BedrockDirectoryKind::Versions => paths.versions_dir(),
        BedrockDirectoryKind::Backups => paths.com_mojang_backups_dir(),
    };
    let source_dir = match kind {
        BedrockDirectoryKind::Root => paths.root().to_path_buf(),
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
            if kind == BedrockDirectoryKind::Root {
                if candidate.parent().is_none() {
                    return Err(BedrockError::InvalidPathOrTraversal(
                        "Custom data root directory must be a subfolder rather than a drive root"
                            .to_string(),
                    ));
                }
                if let Some(cfg_parent) = root_config_path.and_then(Path::parent)
                    && paths_equal_lex_or_canon(cfg_parent, &candidate)
                {
                    return Err(BedrockError::InvalidPathOrTraversal(format!(
                        "Custom data root directory '{}' cannot be the launcher config directory",
                        candidate.display()
                    )));
                }
                if !matches_default && is_same_or_descendant_lex_or_canon(&default_dir, &candidate)
                {
                    return Err(BedrockError::InvalidPathOrTraversal(format!(
                        "Custom data root directory '{}' cannot be a parent of the default Bedrock directory",
                        candidate.display()
                    )));
                }
            }
            (candidate, matches_default)
        }
        None => (default_dir.clone(), true),
    };

    let same_directory =
        normalize_for_exact_compare(&source_dir) == normalize_for_exact_compare(&target_dir);

    if !same_directory {
        reject_nested_paths(&source_dir, &target_dir)?;
        if kind == BedrockDirectoryKind::Root {
            for custom_dir in [
                settings.custom_versions_dir.as_deref(),
                settings.custom_backups_dir.as_deref(),
            ]
            .into_iter()
            .flatten()
            {
                let ext = Path::new(custom_dir);
                let lex_inside = is_same_or_descendant(ext, &source_dir);
                let canon_inside = matches!(
                    (
                        resolve_canonical_with_missing_tail(ext),
                        resolve_canonical_with_missing_tail(&source_dir),
                    ),
                    (Some(canon_ext), Some(canon_source))
                        if is_same_or_descendant(&canon_ext, &canon_source)
                );
                if lex_inside != canon_inside {
                    return Err(BedrockError::InvalidPathOrTraversal(format!(
                        "Custom directory '{}' resolves differently through a symlink or junction relative to the Bedrock data root",
                        ext.display()
                    )));
                }
                if !lex_inside {
                    reject_nested_paths(ext, &target_dir)?;
                }
            }
        }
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

    let scan = scan_source_directory_for_kind(&dirs.source_dir, kind)?;
    if !dirs.same_directory {
        check_destination_conflicts(&dirs.target_dir, &scan.top_level_entries)?;
    }
    let free_disk_bytes = find_free_disk_bytes_opt(&dirs.target_dir);
    let is_same_vol = !dirs.same_directory && same_volume(&dirs.source_dir, &dirs.target_dir);
    let has_sufficient_space = dirs.same_directory
        || (is_same_vol && scan.file_count > 0)
        || has_sufficient_disk_space(scan.total_bytes, free_disk_bytes);

    Ok(BedrockDirectoryMigrationPlan {
        kind,
        source_dir: dirs.source_dir.to_string_lossy().into_owned(),
        target_dir: dirs.target_dir.to_string_lossy().into_owned(),
        is_reset_to_default: dirs.is_reset_to_default,
        same_directory: dirs.same_directory,
        file_count: scan.file_count,
        total_bytes: scan.total_bytes,
        free_disk_bytes: free_disk_bytes.unwrap_or(0),
        has_sufficient_space,
        bedrock_running: is_bedrock_running(),
        has_active_tasks,
    })
}

#[cfg(windows)]
fn nearest_existing_ancestor(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find(|ancestor| std::fs::metadata(to_windows_long_path(ancestor)).is_ok())
        .map(Path::to_path_buf)
}

#[cfg(windows)]
fn volume_path_name(path: &Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::GetVolumePathNameW;
    use windows_core::PCWSTR;

    let ancestor = nearest_existing_ancestor(path)?;
    let long_ancestor = to_windows_long_path(&ancestor);
    let wide_path: Vec<u16> = long_ancestor
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut buf = vec![0_u16; wide_path.len().max(260) + 1];
    unsafe { GetVolumePathNameW(PCWSTR::from_raw(wide_path.as_ptr()), &mut buf) }.ok()?;
    let nul = buf.iter().position(|&ch| ch == 0).unwrap_or(buf.len());
    if nul == 0 {
        return None;
    }
    let raw = String::from_utf16_lossy(&buf[..nul]);
    let stripped = raw
        .strip_prefix("\\\\?\\UNC\\")
        .map(|unc| format!("\\\\{unc}"))
        .or_else(|| raw.strip_prefix("\\\\?\\").map(str::to_string))
        .unwrap_or(raw);
    Some(stripped.to_lowercase())
}

#[cfg(windows)]
fn same_volume(source: &Path, target: &Path) -> bool {
    match (volume_path_name(source), volume_path_name(target)) {
        (Some(src_vol), Some(dst_vol)) => src_vol == dst_vol,
        _ => false,
    }
}

#[cfg(not(windows))]
fn same_volume(_source: &Path, _target: &Path) -> bool {
    false
}

fn try_rename_entries_same_volume(
    source_dir: &Path,
    target_dir: &Path,
    top_level_entries: &[OsString],
) -> Result<bool> {
    const ERROR_NOT_SAME_DEVICE: i32 = 17;

    let mut moved_entries: Vec<OsString> = Vec::with_capacity(top_level_entries.len());
    for entry_name in top_level_entries {
        let src_entry = source_dir.join(entry_name);
        let dst_entry = target_dir.join(entry_name);
        if let Err(err) = std::fs::rename(
            to_windows_long_path(&src_entry),
            to_windows_long_path(&dst_entry),
        ) {
            for moved in moved_entries.iter().rev() {
                let from = target_dir.join(moved);
                let to = source_dir.join(moved);
                if let Err(rollback_err) =
                    std::fs::rename(to_windows_long_path(&from), to_windows_long_path(&to))
                {
                    tracing::warn!(
                        "Failed to roll back same-volume renamed entry '{}' to '{}': {rollback_err}",
                        from.display(),
                        to.display()
                    );
                }
            }
            if err.raw_os_error() == Some(ERROR_NOT_SAME_DEVICE) {
                return Ok(false);
            }
            return Err(map_migration_io_error(&dst_entry, err));
        }
        moved_entries.push(entry_name.clone());
    }
    Ok(true)
}

fn rename_entries_back(
    target_dir: &Path,
    source_dir: &Path,
    top_level_entries: &[OsString],
    created_target_dir: bool,
) -> bool {
    let mut all_ok = true;
    for entry_name in top_level_entries.iter().rev() {
        let from = target_dir.join(entry_name);
        let to = source_dir.join(entry_name);
        let long_from = to_windows_long_path(&from);
        if std::fs::symlink_metadata(&long_from).is_err() {
            continue;
        }
        if let Err(err) = std::fs::rename(&long_from, to_windows_long_path(&to)) {
            all_ok = false;
            tracing::warn!(
                "Failed to roll back same-volume migrated entry '{}' to '{}': {err}",
                from.display(),
                to.display()
            );
        }
    }
    if all_ok && created_target_dir {
        let _ = std::fs::remove_dir(to_windows_long_path(target_dir));
    }
    all_ok
}

fn has_sufficient_disk_space(total_bytes: u64, free_disk_bytes: Option<u64>) -> bool {
    if total_bytes == 0 {
        return true;
    }
    match free_disk_bytes {
        None => true,
        Some(free) => free >= total_bytes.saturating_add(MIGRATION_SPACE_HEADROOM_BYTES),
    }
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

fn is_skipped_root_entry(source_dir: &Path, name: &str) -> bool {
    if name.eq_ignore_ascii_case(ROOT_DB_SHM_FILE) {
        return true;
    }
    if name.eq_ignore_ascii_case(ROOT_DB_WAL_FILE) {
        let wal_path = source_dir.join(name);
        if let Ok(meta) = std::fs::symlink_metadata(to_windows_long_path(&wal_path))
            && !is_reparse_point_or_symlink(&meta)
            && meta.is_file()
            && meta.len() == 0
        {
            return true;
        }
    }
    false
}

fn ensure_root_wal_empty(source_dir: &Path) -> Result<()> {
    let wal_path = source_dir.join(ROOT_DB_WAL_FILE);
    let long_wal = to_windows_long_path(&wal_path);
    match std::fs::symlink_metadata(&long_wal) {
        Ok(meta) => {
            if is_reparse_point_or_symlink(&meta) || !meta.is_file() {
                return Err(BedrockError::InvalidPathOrTraversal(format!(
                    "Database WAL path '{}' must be a regular file",
                    wal_path.display()
                )));
            }
            if meta.len() > 0 {
                return Err(BedrockError::IoLocked(
                    "Database WAL file is still non-empty after closing connections; close any external tools accessing bedrock.db".to_string(),
                ));
            }
            Ok(())
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(map_migration_io_error(&wal_path, err)),
    }
}

fn scan_source_directory_for_kind(
    source_dir: &Path,
    kind: BedrockDirectoryKind,
) -> Result<ScanSummary> {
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
        if is_temp_entry_name(&name)
            || (kind == BedrockDirectoryKind::Root && is_skipped_root_entry(source_dir, &name))
        {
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
                Some(rel_path.to_string_lossy().into_owned()),
            );
            *last_emit = Instant::now();
        }
    }

    writer
        .flush()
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
                    Some(record.rel_path.to_string_lossy().into_owned()),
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

fn is_safe_single_segment_name(name: &str) -> bool {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || name.eq_ignore_ascii_case(MIGRATION_PROMOTE_MARKER_FILE)
    {
        return false;
    }
    let mut components = Path::new(name).components();
    matches!(
        (components.next(), components.next()),
        (Some(Component::Normal(_)), None)
    )
}

fn write_promote_marker(
    target_dir: &Path,
    kind: BedrockDirectoryKind,
    source_dir: &Path,
    entries: &[OsString],
) -> Result<()> {
    let marker_path = target_dir.join(MIGRATION_PROMOTE_MARKER_FILE);
    let long_marker = to_windows_long_path(&marker_path);
    if let Ok(meta) = std::fs::symlink_metadata(&long_marker)
        && (is_reparse_point_or_symlink(&meta) || !meta.is_file())
    {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Migration marker '{}' is not a regular file",
            marker_path.display()
        )));
    }
    let entry_names: Vec<String> = entries
        .iter()
        .filter_map(|name| name.to_str().map(str::to_string))
        .filter(|name| is_safe_single_segment_name(name))
        .collect();
    let marker = MigrationPromoteMarker {
        kind,
        source_dir: source_dir.to_string_lossy().into_owned(),
        entries: entry_names,
    };
    let encoded = serde_json::to_vec(&marker).map_err(|err| {
        BedrockError::InvalidPathOrTraversal(format!(
            "Failed to serialize migration marker '{}': {err}",
            marker_path.display()
        ))
    })?;
    let mut file =
        File::create(&long_marker).map_err(|err| map_migration_io_error(&marker_path, err))?;
    file.write_all(&encoded)
        .map_err(|err| map_migration_io_error(&marker_path, err))?;
    file.sync_all()
        .map_err(|err| map_migration_io_error(&marker_path, err))?;
    Ok(())
}

fn remove_promote_marker(target_dir: &Path) {
    let marker_path = target_dir.join(MIGRATION_PROMOTE_MARKER_FILE);
    let long_marker = to_windows_long_path(&marker_path);
    match std::fs::symlink_metadata(&long_marker) {
        Ok(meta) => {
            if !is_reparse_point_or_symlink(&meta)
                && meta.is_file()
                && let Err(err) = std::fs::remove_file(&long_marker)
            {
                tracing::warn!(
                    "Failed to remove migration marker '{}': {err}",
                    marker_path.display()
                );
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => {
            tracing::warn!(
                "Failed to inspect migration marker '{}': {err}",
                marker_path.display()
            );
        }
    }
}

fn recover_interrupted_promote_if_matching(
    target_dir: &Path,
    kind: BedrockDirectoryKind,
    source_dir: &Path,
) -> Result<()> {
    let marker_path = target_dir.join(MIGRATION_PROMOTE_MARKER_FILE);
    let long_marker = to_windows_long_path(&marker_path);
    let meta = match std::fs::symlink_metadata(&long_marker) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(map_migration_io_error(&marker_path, err)),
    };
    if is_reparse_point_or_symlink(&meta) || !meta.is_file() {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Migration marker '{}' must be a regular file",
            marker_path.display()
        )));
    }
    let raw =
        std::fs::read(&long_marker).map_err(|err| map_migration_io_error(&marker_path, err))?;
    let marker: MigrationPromoteMarker = serde_json::from_slice(&raw).map_err(|err| {
        BedrockError::InvalidPathOrTraversal(format!(
            "Failed to parse migration marker '{}': {err}",
            marker_path.display()
        ))
    })?;
    if marker.kind != kind
        || normalize_for_exact_compare(Path::new(&marker.source_dir))
            != normalize_for_exact_compare(source_dir)
    {
        return Ok(());
    }
    for name in &marker.entries {
        if !is_safe_single_segment_name(name) {
            tracing::warn!(
                "Skipping unsafe entry name '{name}' in migration marker '{}'",
                marker_path.display()
            );
            continue;
        }
        let entry_path = target_dir.join(name);
        let long_entry = to_windows_long_path(&entry_path);
        let entry_meta = match std::fs::symlink_metadata(&long_entry) {
            Ok(meta) => meta,
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            Err(err) => return Err(map_migration_io_error(&entry_path, err)),
        };
        if is_reparse_point_or_symlink(&entry_meta) {
            tracing::warn!(
                "Skipping symlink or reparse point '{}' during interrupted migration recovery",
                entry_path.display()
            );
            continue;
        }
        let remove_result = if entry_meta.is_dir() {
            std::fs::remove_dir_all(&long_entry)
        } else if entry_meta.is_file() {
            std::fs::remove_file(&long_entry)
        } else {
            continue;
        };
        if let Err(err) = remove_result {
            return Err(map_migration_io_error(&entry_path, err));
        }
    }
    std::fs::remove_file(&long_marker).map_err(|err| map_migration_io_error(&marker_path, err))?;
    Ok(())
}

fn promote_staged_entries(
    staging_dir: &Path,
    target_dir: &Path,
    top_level_entries: &[OsString],
) -> std::result::Result<(), (BedrockError, bool)> {
    let mut promoted: Vec<&OsString> = Vec::with_capacity(top_level_entries.len());
    for entry_name in top_level_entries {
        let staged_entry = staging_dir.join(entry_name);
        let final_entry = target_dir.join(entry_name);
        if let Err(err) = std::fs::rename(
            to_windows_long_path(&staged_entry),
            to_windows_long_path(&final_entry),
        ) {
            let mut rolled_back_all = true;
            for moved_name in promoted.iter().rev() {
                let from = target_dir.join(moved_name);
                let to = staging_dir.join(moved_name);
                if let Err(rollback_err) =
                    std::fs::rename(to_windows_long_path(&from), to_windows_long_path(&to))
                {
                    rolled_back_all = false;
                    tracing::warn!(
                        "Failed to roll back promoted migration entry '{}' to '{}': {rollback_err}",
                        from.display(),
                        to.display()
                    );
                }
            }
            return Err((map_migration_io_error(&final_entry, err), rolled_back_all));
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
    let mut all_removed = true;
    for entry_name in top_level_entries {
        let entry_path = target_dir.join(entry_name);
        let long_path = to_windows_long_path(&entry_path);
        let meta = match std::fs::symlink_metadata(&long_path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            Err(err) => {
                all_removed = false;
                tracing::warn!(
                    "Failed to inspect migrated entry '{}' during rollback: {err}",
                    entry_path.display()
                );
                continue;
            }
        };
        if is_reparse_point_or_symlink(&meta) {
            all_removed = false;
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
            all_removed = false;
            continue;
        };
        if let Err(err) = result {
            all_removed = false;
            tracing::warn!(
                "Failed to roll back migrated entry '{}': {err}",
                entry_path.display()
            );
        }
    }
    if all_removed {
        remove_promote_marker(target_dir);
    }
    if created_target_dir {
        let _ = std::fs::remove_dir(to_windows_long_path(target_dir));
    }
}

fn reregister_dev_mode_packages(
    source_dir: &Path,
    target_dir: &Path,
) -> std::result::Result<ReregisteredPackages, (BedrockError, ReregisteredPackages)> {
    #[cfg(windows)]
    {
        use crate::system::{MINECRAFT_PREVIEW_PFN, MINECRAFT_RELEASE_PFN};
        use crate::uwp_backend::UwpAppxBackend;

        let mut tracked = ReregisteredPackages::default();
        for family in [MINECRAFT_RELEASE_PFN, MINECRAFT_PREVIEW_PFN] {
            let packages = match UwpAppxBackend::query_installed_packages_for_family(family) {
                Ok(packages) => packages,
                Err(err) => {
                    return Err((err, tracked));
                }
            };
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
                if let Err(err) = UwpAppxBackend::remove_package_preserving_data(&pkg.full_name) {
                    return Err((err, tracked));
                }
                if let Err(err) = UwpAppxBackend::register_loose_package(&new_loc) {
                    tracked.unregistered_old_locs.push(old_loc);
                    return Err((err, tracked));
                }
                tracked.entries.push((pkg.full_name, old_loc, new_loc));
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
        BedrockDirectoryKind::Root => {
            return Err(BedrockError::DbError(
                "Root migration must use commit_root_migration_db".to_string(),
            ));
        }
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
        BedrockDirectoryKind::Root => unreachable!(),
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

async fn rebase_version_and_backup_paths(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    source_dir: &Path,
    target_dir: &Path,
    now: &str,
) -> Result<RootDbPathSnapshot> {
    let mut versions = Vec::new();
    let version_rows =
        sqlx::query("SELECT uuid, install_dir FROM bedrock_versions WHERE install_dir IS NOT NULL")
            .fetch_all(&mut **tx)
            .await?;

    for row in version_rows {
        let uuid: String = row.try_get("uuid")?;
        let install_dir: String = row.try_get("install_dir")?;
        if let Some(updated_dir) = rebase_path_prefix(&install_dir, source_dir, target_dir)
            && updated_dir != install_dir
        {
            sqlx::query(
                "UPDATE bedrock_versions SET install_dir = ?, updated_at = ? WHERE uuid = ?",
            )
            .bind(&updated_dir)
            .bind(now)
            .bind(&uuid)
            .execute(&mut **tx)
            .await?;
            versions.push((uuid, install_dir));
        }
    }

    let mut backups = Vec::new();
    let backup_rows = sqlx::query("SELECT id, archive_path FROM bedrock_backups")
        .fetch_all(&mut **tx)
        .await?;

    for row in backup_rows {
        let id: String = row.try_get("id")?;
        let archive_path: String = row.try_get("archive_path")?;
        if let Some(updated_path) = rebase_path_prefix(&archive_path, source_dir, target_dir)
            && updated_path != archive_path
        {
            sqlx::query("UPDATE bedrock_backups SET archive_path = ? WHERE id = ?")
                .bind(&updated_path)
                .bind(&id)
                .execute(&mut **tx)
                .await?;
            backups.push((id, archive_path));
        }
    }

    Ok(RootDbPathSnapshot { versions, backups })
}

async fn upsert_optional_dir_setting(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    key: &str,
    value: &Option<String>,
    now: &str,
) -> Result<()> {
    let encoded = serde_json::to_string(value)
        .map_err(|err| BedrockError::DbError(format!("Failed to encode setting '{key}': {err}")))?;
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
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn commit_root_migration_db(
    pool: &SqlitePool,
    old_settings: &BedrockSettings,
    new_paths: &BedrockPaths,
    source_dir: &Path,
    target_dir: &Path,
) -> Result<RootDbPathSnapshot> {
    let now = Utc::now().to_rfc3339();
    let mut tx = pool.begin().await?;
    let snapshot = rebase_version_and_backup_paths(&mut tx, source_dir, target_dir, &now).await?;

    if let Some(ref custom_versions) = old_settings.custom_versions_dir
        && let Some(rebased) = rebase_path_prefix(custom_versions, source_dir, target_dir)
    {
        let next = (normalize_for_exact_compare(Path::new(&rebased))
            != normalize_for_exact_compare(&new_paths.versions_dir()))
        .then_some(rebased);
        upsert_optional_dir_setting(&mut tx, "custom_versions_dir", &next, &now).await?;
    }

    if let Some(ref custom_backups) = old_settings.custom_backups_dir
        && let Some(rebased) = rebase_path_prefix(custom_backups, source_dir, target_dir)
    {
        let next = (normalize_for_exact_compare(Path::new(&rebased))
            != normalize_for_exact_compare(&new_paths.com_mojang_backups_dir()))
        .then_some(rebased);
        upsert_optional_dir_setting(&mut tx, "custom_backups_dir", &next, &now).await?;
    }

    tx.commit().await?;
    Ok(snapshot)
}

async fn rollback_root_migration_db(
    pool: &SqlitePool,
    old_settings: &BedrockSettings,
    snapshot: &RootDbPathSnapshot,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    let mut tx = pool.begin().await?;
    for (uuid, original_dir) in &snapshot.versions {
        sqlx::query("UPDATE bedrock_versions SET install_dir = ?, updated_at = ? WHERE uuid = ?")
            .bind(original_dir)
            .bind(&now)
            .bind(uuid)
            .execute(&mut *tx)
            .await?;
    }
    for (id, original_path) in &snapshot.backups {
        sqlx::query("UPDATE bedrock_backups SET archive_path = ? WHERE id = ?")
            .bind(original_path)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    upsert_optional_dir_setting(
        &mut tx,
        "custom_versions_dir",
        &old_settings.custom_versions_dir,
        &now,
    )
    .await?;
    upsert_optional_dir_setting(
        &mut tx,
        "custom_backups_dir",
        &old_settings.custom_backups_dir,
        &now,
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

fn cleanup_old_source(
    source_dir: &Path,
    default_dir: &Path,
    top_level_entries: &[OsString],
    moved_via_same_volume_rename: bool,
    clean_sqlite_sidecars: bool,
) -> Option<String> {
    let mut warnings = Vec::new();

    if !moved_via_same_volume_rename {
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
    }

    if clean_sqlite_sidecars {
        for name in [ROOT_DB_SHM_FILE, ROOT_DB_WAL_FILE] {
            let sidecar = source_dir.join(name);
            let long_sidecar = to_windows_long_path(&sidecar);
            let Ok(meta) = std::fs::symlink_metadata(&long_sidecar) else {
                continue;
            };
            if is_reparse_point_or_symlink(&meta) || !meta.is_file() {
                continue;
            }
            if name == ROOT_DB_WAL_FILE && meta.len() > 0 {
                continue;
            }
            if let Err(err) = std::fs::remove_file(&long_sidecar) {
                warnings.push(format!(
                    "Failed to remove leftover SQLite file '{}': {err}",
                    sidecar.display()
                ));
            }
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
        let db = state.current_db().await?;
        let paths = state.current_paths().await?;

        let uuid = "11111111-2222-3333-4444-555555555555";
        versions::upsert_version_entries(
            db.pool(),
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

        let old_version_dir = paths.versions_dir().join(uuid);
        let nested_dir = old_version_dir.join("data");
        std::fs::create_dir_all(&nested_dir)?;
        std::fs::write(old_version_dir.join("AppxManifest.xml"), b"<Package/>")?;
        std::fs::write(nested_dir.join("payload.bin"), b"bedrock-payload-bytes")?;
        std::fs::create_dir_all(paths.versions_dir().join(".migrating-stale"))?;

        sqlx::query(
            "UPDATE bedrock_versions SET status = 'installed', install_dir = ? WHERE uuid = ?",
        )
        .bind(old_version_dir.to_string_lossy().as_ref())
        .bind(uuid)
        .execute(db.pool())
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
        assert!(paths.versions_dir().is_dir());

        let updated_version = versions::fetch_version(db.pool(), uuid).await?;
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

        drop(db);
        state.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn backups_migration_rewrites_db_restores_and_resets_to_default() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;
        let db = state.current_db().await?;
        let paths = state.current_paths().await?;
        let live_dir = tmp.path().join("live").join("com.mojang");
        std::fs::create_dir_all(live_dir.join("minecraftWorlds").join("w1"))?;
        std::fs::write(
            live_dir.join("minecraftWorlds").join("w1").join("level.dat"),
            b"world-v1",
        )?;
        std::fs::write(paths.com_mojang_backups_dir().join("stale.zip.part"), b"part")?;

        let settings = state.get_settings().await?;
        let backup = mojang_data::create_com_mojang_backup_with_live_dir(
            db.pool(),
            &paths,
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
            db.pool(),
            &paths,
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

        drop(db);
        state.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn migration_guards_nested_conflict_and_same_directory() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;
        let paths = state.current_paths().await?;

        let same_plan = state
            .preview_directory_migration(BedrockDirectoryKind::Versions, None)
            .await?;
        assert!(same_plan.same_directory);
        assert!(same_plan.is_reset_to_default);

        let nested_inside = paths.versions_dir().join("nested");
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

        let parent_dir = paths.root().to_path_buf();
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

        let source_file = paths.com_mojang_backups_dir().join("dup.zip");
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

        state.shutdown().await;
        Ok(())
    }

    #[test]
    fn has_sufficient_disk_space_rejects_zero_and_accepts_unknown() {
        assert!(!has_sufficient_disk_space(1024, Some(0)));
        assert!(has_sufficient_disk_space(1024, None));
        assert!(has_sufficient_disk_space(
            1024,
            Some(1024 + MIGRATION_SPACE_HEADROOM_BYTES)
        ));
        assert!(!has_sufficient_disk_space(
            1024,
            Some(1024 + MIGRATION_SPACE_HEADROOM_BYTES - 1)
        ));
        assert!(has_sufficient_disk_space(0, Some(0)));
    }

    #[tokio::test]
    async fn same_volume_migration_rolls_back_entries_on_db_error() -> TestResult {
        let tmp = TempDir::new()?;
        let state = BedrockState::init_with_root(tmp.path().join("bedrock")).await?;
        let db = state.current_db().await?;
        let paths = state.current_paths().await?;
        let source_dir = paths.com_mojang_backups_dir();
        let file_a = source_dir.join("a.zip");
        let file_b = source_dir.join("b.zip");
        std::fs::write(&file_a, b"alpha-data")?;
        std::fs::write(&file_b, b"beta-data")?;

        let target_dir = tmp.path().join("same-vol-target");
        #[cfg(windows)]
        assert!(same_volume(&source_dir, &target_dir));

        sqlx::query(
            "CREATE TRIGGER fail_settings_update
             BEFORE UPDATE ON bedrock_settings
             BEGIN SELECT RAISE(ABORT, 'injected db failure'); END;",
        )
        .execute(db.pool())
        .await?;
        sqlx::query(
            "CREATE TRIGGER fail_settings_insert
             BEFORE INSERT ON bedrock_settings
             BEGIN SELECT RAISE(ABORT, 'injected db failure'); END;",
        )
        .execute(db.pool())
        .await?;

        let sink = Arc::new(RecordingMigrationSink::new());
        let err = state
            .migrate_directory(
                BedrockDirectoryKind::Backups,
                Some(target_dir.to_string_lossy().into_owned()),
                sink,
            )
            .await;
        assert!(err.is_err());
        assert_eq!(std::fs::read(&file_a)?, b"alpha-data");
        assert_eq!(std::fs::read(&file_b)?, b"beta-data");
        assert!(!target_dir.exists());

        drop(db);
        state.shutdown().await;
        Ok(())
    }

    #[test]
    fn recover_interrupted_promote_cleans_matching_marker_only() -> TestResult {
        let tmp = TempDir::new()?;
        let source_dir = tmp.path().join("source");
        let target_dir = tmp.path().join("target");
        let outside_file = tmp.path().join("outside.txt");
        std::fs::create_dir_all(&source_dir)?;
        std::fs::create_dir_all(target_dir.join("partial-dir"))?;
        std::fs::write(target_dir.join("partial-dir").join("file.bin"), b"partial")?;
        std::fs::write(target_dir.join("partial.zip"), b"half")?;
        std::fs::write(target_dir.join("unrelated.txt"), b"keep")?;
        std::fs::write(&outside_file, b"untouched")?;

        let marker = MigrationPromoteMarker {
            kind: BedrockDirectoryKind::Backups,
            source_dir: source_dir.to_string_lossy().into_owned(),
            entries: vec![
                "partial-dir".to_string(),
                "partial.zip".to_string(),
                "../outside.txt".to_string(),
            ],
        };
        std::fs::write(
            target_dir.join(MIGRATION_PROMOTE_MARKER_FILE),
            serde_json::to_vec(&marker)?,
        )?;

        recover_interrupted_promote_if_matching(
            &target_dir,
            BedrockDirectoryKind::Backups,
            &source_dir,
        )?;

        assert!(!target_dir.join("partial-dir").exists());
        assert!(!target_dir.join("partial.zip").exists());
        assert!(!target_dir.join(MIGRATION_PROMOTE_MARKER_FILE).exists());
        assert_eq!(std::fs::read(target_dir.join("unrelated.txt"))?, b"keep");
        assert_eq!(std::fs::read(&outside_file)?, b"untouched");
        Ok(())
    }

    #[test]
    fn recover_interrupted_promote_preserves_target_on_mismatch() -> TestResult {
        let tmp = TempDir::new()?;
        let source_a = tmp.path().join("source-a");
        let source_b = tmp.path().join("source-b");
        let target_dir = tmp.path().join("target");
        std::fs::create_dir_all(&source_a)?;
        std::fs::create_dir_all(&source_b)?;
        std::fs::create_dir_all(&target_dir)?;
        std::fs::write(target_dir.join("dup.zip"), b"existing")?;

        let marker = MigrationPromoteMarker {
            kind: BedrockDirectoryKind::Backups,
            source_dir: source_a.to_string_lossy().into_owned(),
            entries: vec!["dup.zip".to_string()],
        };
        std::fs::write(
            target_dir.join(MIGRATION_PROMOTE_MARKER_FILE),
            serde_json::to_vec(&marker)?,
        )?;

        recover_interrupted_promote_if_matching(
            &target_dir,
            BedrockDirectoryKind::Backups,
            &source_b,
        )?;
        assert!(target_dir.join("dup.zip").exists());
        assert!(target_dir.join(MIGRATION_PROMOTE_MARKER_FILE).exists());
        assert!(matches!(
            check_destination_conflicts(&target_dir, &[OsString::from("dup.zip")]),
            Err(BedrockError::AlreadyExists(_))
        ));

        recover_interrupted_promote_if_matching(
            &target_dir,
            BedrockDirectoryKind::Versions,
            &source_a,
        )?;
        assert!(target_dir.join("dup.zip").exists());
        assert!(target_dir.join(MIGRATION_PROMOTE_MARKER_FILE).exists());
        assert!(matches!(
            check_destination_conflicts(&target_dir, &[OsString::from("dup.zip")]),
            Err(BedrockError::AlreadyExists(_))
        ));
        Ok(())
    }

    #[test]
    fn dev_mode_package_relocation_maps_only_children_of_source() {
        #[cfg(windows)]
        let (source_dir, target_dir, child_loc, sibling_loc, outside_loc) = (
            PathBuf::from(r"C:\Bedrock\Versions"),
            PathBuf::from(r"D:\Custom\Versions"),
            PathBuf::from(r"C:\Bedrock\Versions\11111111-2222-3333-4444-555555555555"),
            PathBuf::from(r"C:\Bedrock\VersionsBackup\11111111-2222-3333-4444-555555555555"),
            PathBuf::from(r"E:\Other\Package"),
        );
        #[cfg(not(windows))]
        let (source_dir, target_dir, child_loc, sibling_loc, outside_loc) = (
            PathBuf::from("/bedrock/versions"),
            PathBuf::from("/custom/versions"),
            PathBuf::from("/bedrock/versions/11111111-2222-3333-4444-555555555555"),
            PathBuf::from("/bedrock/versions-backup/11111111-2222-3333-4444-555555555555"),
            PathBuf::from("/other/package"),
        );

        let relocate = |loc: &Path| {
            strip_path_prefix(loc, &source_dir).map(|rel| {
                if rel.as_os_str().is_empty() {
                    target_dir.clone()
                } else {
                    target_dir.join(rel)
                }
            })
        };

        assert_eq!(relocate(&child_loc), Some(target_dir.join("11111111-2222-3333-4444-555555555555")));
        assert_eq!(relocate(&source_dir), Some(target_dir.clone()));
        assert_eq!(relocate(&sibling_loc), None);
        assert_eq!(relocate(&outside_loc), None);
    }

    #[tokio::test]
    async fn root_migration_persists_config_reopens_verifies_integrity_and_resets() -> TestResult {
        let tmp = TempDir::new()?;
        let default_root = tmp.path().join("appdata").join("CookieLauncher").join("bedrock");
        let config_path = tmp.path().join("appdata").join("CookieLauncher").join("bedrock-root.json");
        let state = BedrockState::init_with_root_and_config(
            default_root.clone(),
            config_path.clone(),
        )
        .await?;

        let db = state.current_db().await?;
        let paths = state.current_paths().await?;
        let uuid = "22222222-3333-4444-5555-666666666666";
        versions::upsert_version_entries(
            db.pool(),
            &[versions::ParsedVersionEntry {
                uuid: uuid.to_string(),
                version_name: "1.21.60.1".to_string(),
                update_id: uuid.to_string(),
                revision_number: 1,
                channel: BedrockChannel::Release,
                package_format: BedrockPackageFormat::UwpAppx,
            }],
        )
        .await?;

        let version_dir = paths.versions_dir().join(uuid);
        std::fs::create_dir_all(&version_dir)?;
        std::fs::write(version_dir.join("AppxManifest.xml"), b"<Package/>")?;
        sqlx::query(
            "UPDATE bedrock_versions SET status = 'installed', install_dir = ? WHERE uuid = ?",
        )
        .bind(version_dir.to_string_lossy().as_ref())
        .bind(uuid)
        .execute(db.pool())
        .await?;

        let inst_file = paths
            .installations_dir()
            .join("latest-release")
            .join("com.mojang")
            .join("minecraftWorlds")
            .join("world-1")
            .join("level.dat");
        std::fs::create_dir_all(inst_file.parent().ok_or("missing parent")?)?;
        std::fs::write(&inst_file, b"inst-world-bytes")?;

        let cached_pkg = paths.downloads_dir().join(format!("{uuid}.appx"));
        std::fs::write(&cached_pkg, b"cached-appx-data")?;

        let live_dir = tmp.path().join("live").join("com.mojang");
        std::fs::create_dir_all(live_dir.join("minecraftWorlds").join("w1"))?;
        std::fs::write(
            live_dir.join("minecraftWorlds").join("w1").join("level.dat"),
            b"backup-world-v1",
        )?;
        let settings = state.get_settings().await?;
        let backup = mojang_data::create_com_mojang_backup_with_live_dir(
            db.pool(),
            &paths,
            &settings,
            None,
            "Root Backup".to_string(),
            &live_dir,
        )
        .await?;
        let archive_name = PathBuf::from(&backup.archive_path)
            .file_name()
            .ok_or("missing archive name")?
            .to_owned();
        drop(db);

        let moved_root = tmp.path().join("moved-bedrock-root");
        let plan = state
            .preview_directory_migration(
                BedrockDirectoryKind::Root,
                Some(moved_root.to_string_lossy().into_owned()),
            )
            .await?;
        assert!(!plan.same_directory);
        assert!(!plan.is_reset_to_default);
        assert!(plan.file_count >= 5);

        let sink = Arc::new(RecordingMigrationSink::new());
        let result = state
            .migrate_directory(
                BedrockDirectoryKind::Root,
                Some(moved_root.to_string_lossy().into_owned()),
                Arc::clone(&sink) as Arc<dyn BedrockProgressSink>,
            )
            .await?;
        assert!(result.moved_files >= 5);
        assert!(result.cleanup_warning.is_none());

        let persisted = crate::paths::read_custom_root_config(&config_path)?;
        assert_eq!(
            persisted.as_deref().map(normalize_for_exact_compare),
            Some(normalize_for_exact_compare(&moved_root))
        );

        let active_paths = state.current_paths().await?;
        assert_eq!(
            normalize_for_exact_compare(active_paths.root()),
            normalize_for_exact_compare(&moved_root)
        );
        let status = state.get_system_status().await?;
        assert!(status.is_custom_data_root);
        assert_eq!(
            normalize_for_exact_compare(Path::new(&status.data_root_path)),
            normalize_for_exact_compare(&moved_root)
        );

        assert_eq!(
            std::fs::read(
                moved_root
                    .join("installations")
                    .join("latest-release")
                    .join("com.mojang")
                    .join("minecraftWorlds")
                    .join("world-1")
                    .join("level.dat")
            )?,
            b"inst-world-bytes"
        );
        assert_eq!(
            std::fs::read(moved_root.join("downloads").join(format!("{uuid}.appx")))?,
            b"cached-appx-data"
        );
        let expected_version_dir = moved_root.join("versions").join(uuid);
        let expected_archive = moved_root.join("backups").join("com-mojang").join(&archive_name);
        let active_db = state.current_db().await?;
        let migrated_version = versions::fetch_version(active_db.pool(), uuid).await?;
        assert_eq!(
            migrated_version.install_dir.as_deref().map(|p| normalize_for_exact_compare(Path::new(p))),
            Some(normalize_for_exact_compare(&expected_version_dir))
        );
        let backups = state.list_backups(None).await?;
        assert_eq!(
            normalize_for_exact_compare(Path::new(&backups[0].archive_path)),
            normalize_for_exact_compare(&expected_archive)
        );
        assert!(!default_root.join("bedrock.db").exists());
        assert!(!default_root.join("downloads").exists());
        assert!(!default_root.join("installations").exists());

        std::fs::write(
            live_dir.join("minecraftWorlds").join("w1").join("level.dat"),
            b"corrupted",
        )?;
        mojang_data::restore_com_mojang_backup_with_live_dir(
            active_db.pool(),
            &active_paths,
            &result.settings,
            &backup.id,
            &live_dir,
        )
        .await?;
        assert_eq!(
            std::fs::read(live_dir.join("minecraftWorlds").join("w1").join("level.dat"))?,
            b"backup-world-v1"
        );
        drop(active_db);
        state.shutdown().await;

        let reopened = BedrockState::init_with_root_and_config(
            default_root.clone(),
            config_path.clone(),
        )
        .await?;
        let reopened_paths = reopened.current_paths().await?;
        let reopened_db = reopened.current_db().await?;
        assert_eq!(
            normalize_for_exact_compare(reopened_paths.root()),
            normalize_for_exact_compare(&moved_root)
        );
        let integrity: String = sqlx::query_scalar("PRAGMA integrity_check(1)")
            .fetch_one(reopened_db.pool())
            .await?;
        assert!(integrity.eq_ignore_ascii_case("ok"));
        drop(reopened_db);

        let reset = reopened
            .migrate_directory(
                BedrockDirectoryKind::Root,
                None,
                sink as Arc<dyn BedrockProgressSink>,
            )
            .await?;
        assert!(reset.moved_files >= 5);
        assert!(crate::paths::read_custom_root_config(&config_path)?.is_none());
        assert!(!moved_root.exists());
        let reset_status = reopened.get_system_status().await?;
        assert!(!reset_status.is_custom_data_root);
        let reset_db = reopened.current_db().await?;
        let reset_version = versions::fetch_version(reset_db.pool(), uuid).await?;
        assert_eq!(
            reset_version.install_dir.as_deref().map(|p| normalize_for_exact_compare(Path::new(p))),
            Some(normalize_for_exact_compare(&default_root.join("versions").join(uuid)))
        );
        drop(reset_db);
        reopened.shutdown().await;

        let final_state = BedrockState::init_with_root_and_config(
            default_root.clone(),
            config_path,
        )
        .await?;
        assert_eq!(
            normalize_for_exact_compare(final_state.current_paths().await?.root()),
            normalize_for_exact_compare(&default_root)
        );
        final_state.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn root_migration_preserves_external_custom_dirs_and_rebases_internal_custom_dirs()
    -> TestResult {
        let tmp = TempDir::new()?;
        let default_root = tmp.path().join("default-bedrock");
        let config_path = tmp.path().join("cfg").join("bedrock-root.json");
        let external_versions = tmp.path().join("external-versions");
        let internal_backups = default_root.join("custom-backups-inside");
        std::fs::create_dir_all(&external_versions)?;
        std::fs::create_dir_all(&internal_backups)?;

        let state = BedrockState::init_with_root_and_config(
            default_root.clone(),
            config_path,
        )
        .await?;
        let db = state.current_db().await?;

        let ext_uuid = "33333333-4444-5555-6666-777777777777";
        versions::upsert_version_entries(
            db.pool(),
            &[versions::ParsedVersionEntry {
                uuid: ext_uuid.to_string(),
                version_name: "1.21.61.1".to_string(),
                update_id: ext_uuid.to_string(),
                revision_number: 1,
                channel: BedrockChannel::Release,
                package_format: BedrockPackageFormat::UwpAppx,
            }],
        )
        .await?;
        let ext_version_dir = external_versions.join(ext_uuid);
        std::fs::create_dir_all(&ext_version_dir)?;
        std::fs::write(ext_version_dir.join("AppxManifest.xml"), b"<Package/>")?;
        sqlx::query(
            "UPDATE bedrock_versions SET status = 'installed', install_dir = ? WHERE uuid = ?",
        )
        .bind(ext_version_dir.to_string_lossy().as_ref())
        .bind(ext_uuid)
        .execute(db.pool())
        .await?;

        let internal_archive = internal_backups.join("b1.zip");
        std::fs::write(&internal_archive, b"internal-backup")?;
        sqlx::query(
            "INSERT INTO bedrock_backups (id, installation_id, label, archive_path, size_bytes, created_at)
             VALUES (?, NULL, ?, ?, ?, ?)",
        )
        .bind("b1")
        .bind("Internal")
        .bind(internal_archive.to_string_lossy().as_ref())
        .bind(15_i64)
        .bind(Utc::now().to_rfc3339())
        .execute(db.pool())
        .await?;
        drop(db);

        state
            .update_settings(crate::models::BedrockSettingsPatch {
                custom_versions_dir: Some(Some(external_versions.to_string_lossy().into_owned())),
                custom_backups_dir: Some(Some(internal_backups.to_string_lossy().into_owned())),
                ..Default::default()
            })
            .await?;

        let moved_root = tmp.path().join("relocated-bedrock");
        let sink = Arc::new(RecordingMigrationSink::new());
        let moved = state
            .migrate_directory(
                BedrockDirectoryKind::Root,
                Some(moved_root.to_string_lossy().into_owned()),
                sink,
            )
            .await?;

        let expected_internal_backups = moved_root.join("custom-backups-inside");
        assert_eq!(
            moved.settings.custom_versions_dir.as_deref().map(|p| normalize_for_exact_compare(Path::new(p))),
            Some(normalize_for_exact_compare(&external_versions))
        );
        assert_eq!(
            moved.settings.custom_backups_dir.as_deref().map(|p| normalize_for_exact_compare(Path::new(p))),
            Some(normalize_for_exact_compare(&expected_internal_backups))
        );
        assert!(ext_version_dir.join("AppxManifest.xml").is_file());
        assert!(expected_internal_backups.join("b1.zip").is_file());

        let moved_db = state.current_db().await?;
        let ver = versions::fetch_version(moved_db.pool(), ext_uuid).await?;
        assert_eq!(
            ver.install_dir.as_deref().map(|p| normalize_for_exact_compare(Path::new(p))),
            Some(normalize_for_exact_compare(&ext_version_dir))
        );
        let backups = state.list_backups(None).await?;
        assert_eq!(
            normalize_for_exact_compare(Path::new(&backups[0].archive_path)),
            normalize_for_exact_compare(&expected_internal_backups.join("b1.zip"))
        );
        drop(moved_db);
        state.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn root_migration_guards_drive_root_nested_external_conflict_and_rollback() -> TestResult {
        let tmp = TempDir::new()?;
        let default_parent = tmp.path().join("appdata").join("CookieLauncher");
        let default_root = default_parent.join("bedrock");
        let config_path = default_parent.join("bedrock-root.json");
        let external_versions = tmp.path().join("external-versions");
        std::fs::create_dir_all(&external_versions)?;

        let state = BedrockState::init_with_root_and_config(
            default_root.clone(),
            config_path.clone(),
        )
        .await?;
        state
            .update_settings(crate::models::BedrockSettingsPatch {
                custom_versions_dir: Some(Some(external_versions.to_string_lossy().into_owned())),
                ..Default::default()
            })
            .await?;

        #[cfg(windows)]
        let drive_root = "C:\\".to_string();
        #[cfg(not(windows))]
        let drive_root = "/".to_string();
        let drive_err = state
            .preview_directory_migration(BedrockDirectoryKind::Root, Some(drive_root))
            .await;
        assert!(matches!(
            drive_err,
            Err(BedrockError::InvalidPathOrTraversal(_))
        ));

        let parent_err = state
            .preview_directory_migration(
                BedrockDirectoryKind::Root,
                Some(default_parent.to_string_lossy().into_owned()),
            )
            .await;
        assert!(matches!(
            parent_err,
            Err(BedrockError::InvalidPathOrTraversal(_))
        ));

        let nested_external_err = state
            .preview_directory_migration(
                BedrockDirectoryKind::Root,
                Some(external_versions.join("nested").to_string_lossy().into_owned()),
            )
            .await;
        assert!(matches!(
            nested_external_err,
            Err(BedrockError::InvalidPathOrTraversal(_))
        ));

        let conflict_target = tmp.path().join("conflict-root");
        std::fs::create_dir_all(&conflict_target)?;
        std::fs::write(conflict_target.join("bedrock.db"), b"existing-db")?;
        let sink = Arc::new(RecordingMigrationSink::new());
        let conflict_err = state
            .migrate_directory(
                BedrockDirectoryKind::Root,
                Some(conflict_target.to_string_lossy().into_owned()),
                Arc::clone(&sink) as Arc<dyn BedrockProgressSink>,
            )
            .await;
        assert!(matches!(conflict_err, Err(BedrockError::AlreadyExists(_))));
        assert_eq!(std::fs::read(conflict_target.join("bedrock.db"))?, b"existing-db");
        assert!(default_root.join("bedrock.db").is_file());

        let db = state.current_db().await?;
        let rollback_archive = default_root.join("custom-rb").join("keep.zip");
        std::fs::create_dir_all(rollback_archive.parent().ok_or("missing parent")?)?;
        std::fs::write(&rollback_archive, b"keep-me")?;
        sqlx::query(
            "INSERT INTO bedrock_backups (id, installation_id, label, archive_path, size_bytes, created_at)
             VALUES (?, NULL, ?, ?, ?, ?)",
        )
        .bind("rb1")
        .bind("Rollback")
        .bind(rollback_archive.to_string_lossy().as_ref())
        .bind(7_i64)
        .bind(Utc::now().to_rfc3339())
        .execute(db.pool())
        .await?;
        sqlx::query(
            "CREATE TRIGGER fail_rb_backups
             BEFORE UPDATE ON bedrock_backups
             BEGIN SELECT RAISE(ABORT, 'injected root migration failure'); END;",
        )
        .execute(db.pool())
        .await?;
        drop(db);

        let rollback_target = tmp.path().join("rollback-root");
        let rb_err = state
            .migrate_directory(
                BedrockDirectoryKind::Root,
                Some(rollback_target.to_string_lossy().into_owned()),
                sink,
            )
            .await;
        assert!(rb_err.is_err());
        assert!(!rollback_target.exists());
        assert!(default_root.join("bedrock.db").is_file());
        assert_eq!(std::fs::read(&rollback_archive)?, b"keep-me");
        assert!(crate::paths::read_custom_root_config(&config_path)?.is_none());
        let after_rb_db = state.current_db().await?;
        let integrity: String = sqlx::query_scalar("PRAGMA integrity_check(1)")
            .fetch_one(after_rb_db.pool())
            .await?;
        assert!(integrity.eq_ignore_ascii_case("ok"));
        drop(after_rb_db);
        state.shutdown().await;

        let corrupt_config = tmp.path().join("corrupt-root.json");
        std::fs::write(&corrupt_config, b"{not valid json")?;
        let corrupt_err = BedrockState::init_with_root_and_config(
            default_root,
            corrupt_config,
        )
        .await;
        assert!(matches!(corrupt_err, Err(BedrockError::DbError(_))));
        Ok(())
    }
}
