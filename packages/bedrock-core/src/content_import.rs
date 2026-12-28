use crate::BedrockState;
use crate::downloader::{CleanupDirGuard, ensure_safe_dir_inside, validate_zip_entry_name};
use crate::error::{BedrockError, Result, is_io_locked_or_access_denied};
use crate::installations::{fetch_installation, is_reparse_point_or_symlink};
use crate::models::{
    BedrockContentKind, BedrockImportResult, BedrockImportedItem, BedrockPackageFormat,
    MAX_DOWNLOAD_BUFFER_BYTES, MIN_DOWNLOAD_BUFFER_BYTES,
};
use crate::mojang_data::{
    default_gdk_com_mojang_dir_for_channel, default_uwp_com_mojang_dir_for_channel,
    discover_profile_gdk_user_dirs, ensure_com_mojang_ancestors_not_reparse,
    ensure_not_reparse_if_exists, gdk_user_com_mojang_dirs_for_channel,
    get_active_synced_installation_id_for_channel_and_format, installation_com_mojang_dir,
    installation_gdk_user_com_mojang_dir, pick_preferred_gdk_user_dir, resolve_installation_target,
};
use crate::paths::{BedrockPaths, slugify_directory_name, to_windows_long_path};
use crate::system::{find_free_disk_bytes_opt, is_bedrock_running_async};
use std::collections::HashSet;
use std::fs::File;
use std::io::{BufReader, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use uuid::Uuid;
use zip::ZipArchive;

const MAX_COMPRESSED_ARCHIVE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_UNCOMPRESSED_IMPORT_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_IMPORT_ENTRIES: usize = 100_000;
const MAX_ADDON_NESTED_ARCHIVES: usize = 32;
const IMPORT_SPACE_HEADROOM_BYTES: u64 = 64 * 1024 * 1024;
const MAX_MANIFEST_BYTES: usize = 1024 * 1024;
const MAX_LEVELNAME_BYTES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ImportExtension {
    World,
    Pack,
    Addon,
    Template,
}

impl ImportExtension {
    fn from_path(path: &Path) -> Result<Self> {
        let ext = path
            .extension()
            .and_then(|value| value.to_str())
            .map(|value| value.to_ascii_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "mcworld" => Ok(Self::World),
            "mcpack" => Ok(Self::Pack),
            "mcaddon" => Ok(Self::Addon),
            "mctemplate" => Ok(Self::Template),
            _ => Err(BedrockError::InvalidPathOrTraversal(
                "Unsupported Bedrock content file. Select a .mcworld, .mcpack, .mcaddon, or .mctemplate file."
                    .to_string(),
            )),
        }
    }
}

struct ImportBudget {
    extracted_bytes: u64,
    extracted_entries: usize,
}

impl ImportBudget {
    fn new() -> Self {
        Self {
            extracted_bytes: 0,
            extracted_entries: 0,
        }
    }

    fn record_entry(&mut self) -> Result<()> {
        self.extracted_entries = self.extracted_entries.saturating_add(1);
        if self.extracted_entries > MAX_IMPORT_ENTRIES {
            return Err(BedrockError::InvalidPathOrTraversal(format!(
                "Content archive contains too many entries (max {MAX_IMPORT_ENTRIES})"
            )));
        }
        Ok(())
    }

    fn record_bytes(&mut self, chunk: u64) -> Result<()> {
        self.extracted_bytes = self.extracted_bytes.saturating_add(chunk);
        if self.extracted_bytes > MAX_UNCOMPRESSED_IMPORT_BYTES {
            return Err(BedrockError::InsufficientDiskSpace(format!(
                "Content import exceeds maximum allowed uncompressed size of {MAX_UNCOMPRESSED_IMPORT_BYTES} bytes"
            )));
        }
        Ok(())
    }
}

struct RollbackCommittedDirs {
    dirs: Vec<PathBuf>,
    armed: bool,
}

impl RollbackCommittedDirs {
    fn new() -> Self {
        Self {
            dirs: Vec::new(),
            armed: true,
        }
    }

    fn push(&mut self, path: PathBuf) {
        self.dirs.push(path);
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for RollbackCommittedDirs {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        for path in self.dirs.iter().rev() {
            let long_path = to_windows_long_path(path);
            if let Ok(meta) = std::fs::symlink_metadata(&long_path)
                && !is_reparse_point_or_symlink(&meta)
                && meta.is_dir()
                && let Err(err) = std::fs::remove_dir_all(&long_path)
            {
                tracing::warn!(
                    "Failed to roll back imported content directory '{}': {err}",
                    path.display()
                );
            }
        }
    }
}

struct ExtractedUnit {
    dir: PathBuf,
    file_count: u64,
    total_bytes: u64,
}

pub async fn import_content(
    state: &BedrockState,
    installation_id: &str,
    file_path: &str,
) -> Result<BedrockImportResult> {
    let _guard = state.launch_lock.try_lock().map_err(|_| {
        BedrockError::IoLocked(
            "Another Bedrock launch, backup, restore, or import operation is already in progress"
                .to_string(),
        )
    })?;

    if state.task_manager.has_active_tasks() {
        return Err(BedrockError::IoLocked(
            "Wait for active Bedrock download or file operations to finish before importing content"
                .to_string(),
        ));
    }

    if is_bedrock_running_async().await {
        return Err(BedrockError::GameAlreadyRunning(
            "Close Minecraft Bedrock Edition before importing worlds or packs".to_string(),
        ));
    }

    let trimmed_file = file_path.trim();
    if trimmed_file.is_empty() {
        return Err(BedrockError::InvalidPathOrTraversal(
            "Content file path cannot be empty".to_string(),
        ));
    }
    let source_path = PathBuf::from(trimmed_file);
    let extension = ImportExtension::from_path(&source_path)?;

    let (db, paths) = {
        let storage = state.storage_read().await?;
        (storage.db.clone(), storage.paths.clone())
    };
    let pool = db.pool();
    let settings = crate::settings::get_settings(pool).await?;
    let mut conn = pool.acquire().await?;
    let inst = fetch_installation(&mut conn, installation_id.trim()).await?;
    drop(conn);

    let (channel, format) = resolve_installation_target(pool, &inst).await;
    let active_id =
        get_active_synced_installation_id_for_channel_and_format(pool, channel, format).await?;
    let is_active = active_id.as_deref() == Some(inst.id.as_str());

    let (pack_com_mojang_dir, world_com_mojang_dir) =
        resolve_import_targets(&paths, &inst.directory_name, channel, format, is_active, extension)?;
    drop(db);
    let buffer_bytes = (settings.download_buffer_bytes as usize)
        .clamp(MIN_DOWNLOAD_BUFFER_BYTES as usize, MAX_DOWNLOAD_BUFFER_BYTES as usize);
    let inst_id = inst.id;

    let imported = tokio::task::spawn_blocking(move || {
        import_content_with_targets(
            &source_path,
            &pack_com_mojang_dir,
            world_com_mojang_dir.as_deref(),
            buffer_bytes,
        )
    })
    .await
    .map_err(|err| BedrockError::WinRtError(format!("Content import worker failed: {err}")))??;

    Ok(BedrockImportResult {
        installation_id: inst_id,
        imported,
    })
}

fn resolve_import_targets(
    paths: &BedrockPaths,
    directory_name: &str,
    channel: crate::models::BedrockChannel,
    format: BedrockPackageFormat,
    is_active: bool,
    extension: ImportExtension,
) -> Result<(PathBuf, Option<PathBuf>)> {
    let pack_dir = if is_active {
        match format {
            BedrockPackageFormat::UwpAppx => default_uwp_com_mojang_dir_for_channel(channel)?,
            BedrockPackageFormat::GdkMsixvc => default_gdk_com_mojang_dir_for_channel(channel)?,
        }
    } else {
        installation_com_mojang_dir(paths, directory_name)?
    };

    let world_dir = match format {
        BedrockPackageFormat::UwpAppx => Some(pack_dir.clone()),
        BedrockPackageFormat::GdkMsixvc => {
            if is_active {
                let live_users = gdk_user_com_mojang_dirs_for_channel(channel)?;
                pick_preferred_gdk_user_dir(&live_users).map(|(_, dir)| dir)
            } else {
                let profile_users = discover_profile_gdk_user_dirs(paths, directory_name)?;
                if let Some((_, dir)) = pick_preferred_gdk_user_dir(&profile_users) {
                    Some(dir)
                } else {
                    let live_users = gdk_user_com_mojang_dirs_for_channel(channel)?;
                    if let Some((uid, _)) = pick_preferred_gdk_user_dir(&live_users) {
                        Some(installation_gdk_user_com_mojang_dir(
                            paths,
                            directory_name,
                            &uid,
                        )?)
                    } else {
                        None
                    }
                }
            }
        }
    };

    if extension == ImportExtension::World && world_dir.is_none() {
        return Err(BedrockError::DataDirMissing(
            "Launch Minecraft Bedrock GDK once and sign in so your account Worlds folder exists before importing a .mcworld."
                .to_string(),
        ));
    }

    Ok((pack_dir, world_dir))
}

pub fn import_content_with_targets(
    source_path: &Path,
    pack_com_mojang_dir: &Path,
    world_com_mojang_dir: Option<&Path>,
    buffer_bytes: usize,
) -> Result<Vec<BedrockImportedItem>> {
    let extension = ImportExtension::from_path(source_path)?;
    let long_source = to_windows_long_path(source_path);
    let source_meta =
        std::fs::symlink_metadata(&long_source).map_err(|err| map_import_io_error(source_path, err))?;
    if is_reparse_point_or_symlink(&source_meta) || !source_meta.is_file() {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Content file '{}' must be a regular file",
            source_path.display()
        )));
    }
    if source_meta.len() > MAX_COMPRESSED_ARCHIVE_BYTES {
        return Err(BedrockError::InsufficientDiskSpace(format!(
            "Content file '{}' exceeds maximum allowed size of {MAX_COMPRESSED_ARCHIVE_BYTES} bytes",
            source_path.display()
        )));
    }

    ensure_com_mojang_ancestors_not_reparse(pack_com_mojang_dir)?;
    if let Some(world_dir) = world_com_mojang_dir {
        ensure_com_mojang_ancestors_not_reparse(world_dir)?;
    }

    let fallback_stem = source_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("imported-content")
        .to_string();

    let clamped_buffer = buffer_bytes
        .clamp(MIN_DOWNLOAD_BUFFER_BYTES as usize, MAX_DOWNLOAD_BUFFER_BYTES as usize);

    let archive_meta_declared = inspect_archive_declared_bytes(source_path)?;

    let mut budget = ImportBudget::new();
    let mut committed = RollbackCommittedDirs::new();
    let mut imported_items = Vec::new();

    match extension {
        ImportExtension::World => {
            let world_root = world_com_mojang_dir.ok_or_else(|| {
                BedrockError::DataDirMissing(
                    "Launch Minecraft Bedrock GDK once and sign in so your account Worlds folder exists before importing a .mcworld."
                        .to_string(),
                )
            })?;
            ensure_volume_free_space(world_root, archive_meta_declared, source_path)?;
            let category_dir = world_root.join("minecraftWorlds");
            let item = install_archive_as_kind(
                source_path,
                &category_dir,
                BedrockContentKind::World,
                &fallback_stem,
                clamped_buffer,
                &mut budget,
                &mut committed,
            )?;
            imported_items.push(item);
        }
        ImportExtension::Template => {
            ensure_volume_free_space(pack_com_mojang_dir, archive_meta_declared, source_path)?;
            let category_dir = pack_com_mojang_dir.join("world_templates");
            let item = install_archive_as_kind(
                source_path,
                &category_dir,
                BedrockContentKind::WorldTemplate,
                &fallback_stem,
                clamped_buffer,
                &mut budget,
                &mut committed,
            )?;
            imported_items.push(item);
        }
        ImportExtension::Pack => {
            ensure_volume_free_space(pack_com_mojang_dir, archive_meta_declared, source_path)?;
            let item = install_pack_archive(
                source_path,
                pack_com_mojang_dir,
                &fallback_stem,
                clamped_buffer,
                &mut budget,
                &mut committed,
            )?;
            imported_items.push(item);
        }
        ImportExtension::Addon => {
            let temp_base = std::env::temp_dir();
            ensure_volume_free_space(&temp_base, archive_meta_declared, source_path)?;
            let temp_root = temp_base.join(format!("cookielauncher-addon-{}", Uuid::new_v4()));
            let long_temp = to_windows_long_path(&temp_root);
            std::fs::create_dir_all(&long_temp)
                .map_err(|err| map_import_io_error(&temp_root, err))?;
            let temp_guard = CleanupDirGuard::new(temp_root.clone());

            extract_zip_to_staging(source_path, &temp_root, clamped_buffer, &mut budget)?;

            let mut nested_archives = Vec::new();
            let mut pack_dirs = Vec::new();
            discover_addon_units(&temp_root, &mut nested_archives, &mut pack_dirs)?;

            if nested_archives.len() > MAX_ADDON_NESTED_ARCHIVES {
                return Err(BedrockError::InvalidPathOrTraversal(format!(
                    "Addon archive contains too many nested packs (max {MAX_ADDON_NESTED_ARCHIVES})"
                )));
            }

            if nested_archives.is_empty() && pack_dirs.is_empty() {
                return Err(BedrockError::InvalidPathOrTraversal(
                    "No valid resource, behavior, skin, or template packs were found inside the .mcaddon archive."
                        .to_string(),
                ));
            }

            for nested_path in nested_archives {
                let nested_ext = ImportExtension::from_path(&nested_path)?;
                let nested_declared = inspect_archive_declared_bytes(&nested_path)?;
                let nested_stem = nested_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("addon-pack")
                    .to_string();
                let item = match nested_ext {
                    ImportExtension::World => {
                        let world_root = world_com_mojang_dir.ok_or_else(|| {
                            BedrockError::DataDirMissing(
                                "Launch Minecraft Bedrock GDK once and sign in so your account Worlds folder exists before importing a world inside an addon."
                                    .to_string(),
                            )
                        })?;
                        ensure_volume_free_space(world_root, nested_declared, &nested_path)?;
                        install_archive_as_kind(
                            &nested_path,
                            &world_root.join("minecraftWorlds"),
                            BedrockContentKind::World,
                            &nested_stem,
                            clamped_buffer,
                            &mut budget,
                            &mut committed,
                        )?
                    }
                    ImportExtension::Template => {
                        ensure_volume_free_space(
                            pack_com_mojang_dir,
                            nested_declared,
                            &nested_path,
                        )?;
                        install_archive_as_kind(
                            &nested_path,
                            &pack_com_mojang_dir.join("world_templates"),
                            BedrockContentKind::WorldTemplate,
                            &nested_stem,
                            clamped_buffer,
                            &mut budget,
                            &mut committed,
                        )?
                    }
                    ImportExtension::Pack => {
                        ensure_volume_free_space(
                            pack_com_mojang_dir,
                            nested_declared,
                            &nested_path,
                        )?;
                        install_pack_archive(
                            &nested_path,
                            pack_com_mojang_dir,
                            &nested_stem,
                            clamped_buffer,
                            &mut budget,
                            &mut committed,
                        )?
                    }
                    ImportExtension::Addon => {
                        return Err(BedrockError::InvalidPathOrTraversal(
                            "Nested .mcaddon archives inside another .mcaddon are not supported."
                                .to_string(),
                        ));
                    }
                };
                imported_items.push(item);
            }

            for dir_path in pack_dirs {
                let kind = classify_pack_dir(&dir_path)?;
                let unit_bytes = estimate_unit_dir_bytes(&dir_path)?;
                let dir_fallback = dir_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&fallback_stem)
                    .to_string();
                let display_name = read_manifest_display_name(&dir_path)
                    .unwrap_or_else(|| dir_fallback.clone());
                let category_dir = category_dir_for_kind(pack_com_mojang_dir, kind);
                ensure_volume_free_space(&category_dir, unit_bytes, &dir_path)?;
                ensure_dir_ready_for_import(&category_dir)?;
                let staging_dir = category_dir.join(format!(".staging-{}", Uuid::new_v4()));
                let mut staging_guard = CleanupDirGuard::new(staging_dir.clone());
                let (file_count, total_bytes) =
                    copy_unit_dir(&dir_path, &staging_dir, clamped_buffer)?;
                let dest_dir = allocate_unique_dest_dir(&category_dir, &display_name)?;
                std::fs::rename(
                    to_windows_long_path(&staging_dir),
                    to_windows_long_path(&dest_dir),
                )
                .map_err(|err| map_import_io_error(&dest_dir, err))?;
                staging_guard.disarm();
                committed.push(dest_dir.clone());
                imported_items.push(BedrockImportedItem {
                    kind,
                    name: display_name,
                    destination_path: dest_dir.to_string_lossy().into_owned(),
                    file_count,
                    total_bytes,
                });
            }

            drop(temp_guard);
        }
    }

    committed.disarm();
    Ok(imported_items)
}

fn install_pack_archive(
    archive_path: &Path,
    pack_com_mojang_dir: &Path,
    fallback_name: &str,
    buffer_bytes: usize,
    budget: &mut ImportBudget,
    committed: &mut RollbackCommittedDirs,
) -> Result<BedrockImportedItem> {
    ensure_dir_ready_for_import(pack_com_mojang_dir)?;
    let extract_root = pack_com_mojang_dir.join(format!(".staging-{}", Uuid::new_v4()));
    let mut extract_guard = CleanupDirGuard::new(extract_root.clone());
    let unit = extract_zip_to_staging(archive_path, &extract_root, buffer_bytes, budget)?;
    let payload_dir = resolve_single_wrapper_dir(&unit.dir, &["manifest.json"])?;
    let kind = classify_pack_dir(&payload_dir)?;
    let display_name =
        read_manifest_display_name(&payload_dir).unwrap_or_else(|| fallback_name.to_string());
    let category_dir = category_dir_for_kind(pack_com_mojang_dir, kind);
    ensure_dir_ready_for_import(&category_dir)?;
    let dest_dir = allocate_unique_dest_dir(&category_dir, &display_name)?;
    std::fs::rename(
        to_windows_long_path(&payload_dir),
        to_windows_long_path(&dest_dir),
    )
    .map_err(|err| map_import_io_error(&dest_dir, err))?;
    if payload_dir == extract_root {
        extract_guard.disarm();
    }
    committed.push(dest_dir.clone());
    Ok(BedrockImportedItem {
        kind,
        name: display_name,
        destination_path: dest_dir.to_string_lossy().into_owned(),
        file_count: unit.file_count,
        total_bytes: unit.total_bytes,
    })
}

fn install_archive_as_kind(
    archive_path: &Path,
    category_dir: &Path,
    kind: BedrockContentKind,
    fallback_name: &str,
    buffer_bytes: usize,
    budget: &mut ImportBudget,
    committed: &mut RollbackCommittedDirs,
) -> Result<BedrockImportedItem> {
    ensure_dir_ready_for_import(category_dir)?;
    let extract_root = category_dir.join(format!(".staging-{}", Uuid::new_v4()));
    let mut extract_guard = CleanupDirGuard::new(extract_root.clone());
    let unit = extract_zip_to_staging(archive_path, &extract_root, buffer_bytes, budget)?;

    let marker_files: &[&str] = match kind {
        BedrockContentKind::World => &["level.dat"],
        BedrockContentKind::WorldTemplate => &["manifest.json", "level.dat"],
        _ => &["manifest.json"],
    };
    let payload_dir = resolve_single_wrapper_dir(&unit.dir, marker_files)?;
    if kind == BedrockContentKind::World && !payload_dir.join("level.dat").is_file() {
        return Err(BedrockError::InvalidPathOrTraversal(
            "Invalid .mcworld archive: missing level.dat".to_string(),
        ));
    }
    if kind == BedrockContentKind::WorldTemplate && !payload_dir.join("manifest.json").is_file() {
        return Err(BedrockError::InvalidPathOrTraversal(
            "Invalid .mctemplate archive: missing manifest.json".to_string(),
        ));
    }

    let display_name = match kind {
        BedrockContentKind::World => read_world_display_name(&payload_dir)
            .unwrap_or_else(|| fallback_name.to_string()),
        _ => read_manifest_display_name(&payload_dir)
            .unwrap_or_else(|| fallback_name.to_string()),
    };
    let dest_dir = allocate_unique_dest_dir(category_dir, &display_name)?;
    std::fs::rename(
        to_windows_long_path(&payload_dir),
        to_windows_long_path(&dest_dir),
    )
    .map_err(|err| map_import_io_error(&dest_dir, err))?;
    if payload_dir == extract_root {
        extract_guard.disarm();
    }
    committed.push(dest_dir.clone());
    Ok(BedrockImportedItem {
        kind,
        name: display_name,
        destination_path: dest_dir.to_string_lossy().into_owned(),
        file_count: unit.file_count,
        total_bytes: unit.total_bytes,
    })
}

fn category_dir_for_kind(com_mojang_dir: &Path, kind: BedrockContentKind) -> PathBuf {
    match kind {
        BedrockContentKind::World => com_mojang_dir.join("minecraftWorlds"),
        BedrockContentKind::ResourcePack => com_mojang_dir.join("resource_packs"),
        BedrockContentKind::BehaviorPack => com_mojang_dir.join("behavior_packs"),
        BedrockContentKind::SkinPack => com_mojang_dir.join("skin_packs"),
        BedrockContentKind::WorldTemplate => com_mojang_dir.join("world_templates"),
    }
}

fn allocate_unique_dest_dir(category_dir: &Path, display_name: &str) -> Result<PathBuf> {
    let base_slug = slugify_directory_name(display_name);
    let candidate = category_dir.join(&base_slug);
    if std::fs::symlink_metadata(to_windows_long_path(&candidate)).is_err() {
        return Ok(candidate);
    }
    for _ in 0..16 {
        let short_id = Uuid::new_v4().simple().to_string();
        let trimmed_base: String = base_slug.chars().take(46).collect();
        let unique_name = format!("{}-{}" , trimmed_base.trim_matches(['-', '_']), &short_id[..8]);
        let next = category_dir.join(unique_name);
        if std::fs::symlink_metadata(to_windows_long_path(&next)).is_err() {
            return Ok(next);
        }
    }
    Err(BedrockError::AlreadyExists(format!(
        "Unable to allocate unique folder name for '{display_name}' inside '{}'",
        category_dir.display()
    )))
}

fn ensure_volume_free_space(
    target_path: &Path,
    required_payload_bytes: u64,
    context_path: &Path,
) -> Result<()> {
    let parent_for_space = target_path
        .ancestors()
        .find(|ancestor| std::fs::metadata(to_windows_long_path(ancestor)).is_ok())
        .unwrap_or(target_path);
    let free_bytes = find_free_disk_bytes_opt(parent_for_space);
    let required = required_payload_bytes.saturating_add(IMPORT_SPACE_HEADROOM_BYTES);
    if let Some(free) = free_bytes
        && free < required
    {
        return Err(BedrockError::InsufficientDiskSpace(format!(
            "Need at least {required} bytes free to import '{}', found {free}",
            context_path.display()
        )));
    }
    Ok(())
}

fn estimate_unit_dir_bytes(dir: &Path) -> Result<u64> {
    let mut total: u64 = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current_dir) = stack.pop() {
        let entries = std::fs::read_dir(to_windows_long_path(&current_dir))
            .map_err(|err| map_import_io_error(&current_dir, err))?;
        for item in entries {
            let entry = item.map_err(|err| map_import_io_error(&current_dir, err))?;
            let entry_path = current_dir.join(entry.file_name());
            let meta = std::fs::symlink_metadata(to_windows_long_path(&entry_path))
                .map_err(|err| map_import_io_error(&entry_path, err))?;
            if is_reparse_point_or_symlink(&meta) {
                return Err(BedrockError::ZipSlipDetected(format!(
                    "Refusing to traverse symlink or reparse point '{}'",
                    entry_path.display()
                )));
            }
            if meta.is_dir() {
                stack.push(entry_path);
            } else if meta.is_file() {
                total = total.saturating_add(meta.len());
                if total > MAX_UNCOMPRESSED_IMPORT_BYTES {
                    return Err(BedrockError::InsufficientDiskSpace(format!(
                        "Content import exceeds maximum allowed uncompressed size of {MAX_UNCOMPRESSED_IMPORT_BYTES} bytes"
                    )));
                }
            }
        }
    }
    Ok(total)
}

fn inspect_archive_declared_bytes(archive_path: &Path) -> Result<u64> {
    let file =
        File::open(to_windows_long_path(archive_path)).map_err(|err| map_import_io_error(archive_path, err))?;
    let mut archive = ZipArchive::new(BufReader::with_capacity(256 * 1024, file)).map_err(|err| {
        BedrockError::InvalidPathOrTraversal(format!(
            "Failed to open content archive '{}': {err}",
            archive_path.display()
        ))
    })?;
    if archive.len() > MAX_IMPORT_ENTRIES {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Content archive contains too many entries ({}, max {MAX_IMPORT_ENTRIES})",
            archive.len()
        )));
    }
    let mut declared: u64 = 0;
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index).map_err(|err| {
            BedrockError::InvalidPathOrTraversal(format!(
                "Failed to inspect archive entry {index}: {err}"
            ))
        })?;
        declared = declared.saturating_add(entry.size());
        if declared > MAX_UNCOMPRESSED_IMPORT_BYTES {
            return Err(BedrockError::InsufficientDiskSpace(format!(
                "Content archive exceeds maximum allowed uncompressed size of {MAX_UNCOMPRESSED_IMPORT_BYTES} bytes"
            )));
        }
    }
    Ok(declared)
}

fn extract_zip_to_staging(
    archive_path: &Path,
    staging_dir: &Path,
    buffer_bytes: usize,
    budget: &mut ImportBudget,
) -> Result<ExtractedUnit> {
    let long_staging = to_windows_long_path(staging_dir);
    std::fs::create_dir_all(&long_staging).map_err(|err| map_import_io_error(staging_dir, err))?;
    let canonical_staging =
        std::fs::canonicalize(&long_staging).map_err(|err| map_import_io_error(staging_dir, err))?;

    let archive_file =
        File::open(to_windows_long_path(archive_path)).map_err(|err| map_import_io_error(archive_path, err))?;
    let mut archive =
        ZipArchive::new(BufReader::with_capacity(256 * 1024, archive_file)).map_err(|err| {
            BedrockError::InvalidPathOrTraversal(format!(
                "Failed to open content archive '{}': {err}",
                archive_path.display()
            ))
        })?;

    let mut buffer = vec![0_u8; buffer_bytes];
    let mut verified_dirs: HashSet<PathBuf> = HashSet::new();
    let mut file_count: u64 = 0;
    let mut total_bytes: u64 = 0;

    for index in 0..archive.len() {
        budget.record_entry()?;
        let mut entry = archive.by_index(index).map_err(|err| {
            BedrockError::InvalidPathOrTraversal(format!(
                "Failed to read archive entry {index}: {err}"
            ))
        })?;
        let raw_name = entry
            .name()
            .map_err(|err| {
                BedrockError::ZipSlipDetected(format!(
                    "Archive entry {index} has invalid filename encoding: {err}"
                ))
            })?
            .into_owned();

        validate_zip_entry_name(&raw_name)?;
        if entry.is_symlink() {
            return Err(BedrockError::ZipSlipDetected(format!(
                "Archive entry '{raw_name}' is a symbolic link"
            )));
        }

        let relative = entry.enclosed_name().ok_or_else(|| {
            BedrockError::ZipSlipDetected(format!(
                "Archive entry '{raw_name}' attempts to escape destination root"
            ))
        })?;
        if relative.as_os_str().is_empty() {
            continue;
        }

        let out_path = staging_dir.join(&relative);
        if !out_path.starts_with(staging_dir) {
            return Err(BedrockError::ZipSlipDetected(format!(
                "Archive entry '{raw_name}' escaped staging directory"
            )));
        }

        if entry.is_dir() || raw_name.ends_with('/') || raw_name.ends_with('\\') {
            if !verified_dirs.contains(&out_path) {
                ensure_safe_dir_inside(staging_dir, &canonical_staging, &out_path, &raw_name)?;
                verified_dirs.insert(out_path);
            }
            continue;
        }

        let parent = out_path.parent().ok_or_else(|| {
            BedrockError::ZipSlipDetected(format!(
                "Archive entry '{raw_name}' has no parent directory"
            ))
        })?;
        if !verified_dirs.contains(parent) {
            ensure_safe_dir_inside(staging_dir, &canonical_staging, parent, &raw_name)?;
            verified_dirs.insert(parent.to_path_buf());
        }

        let long_out = to_windows_long_path(&out_path);
        if let Ok(existing_meta) = std::fs::symlink_metadata(&long_out)
            && is_reparse_point_or_symlink(&existing_meta)
        {
            return Err(BedrockError::ZipSlipDetected(format!(
                "Target path for '{raw_name}' is a symlink or reparse point"
            )));
        }

        let mut out_file = File::create(&long_out).map_err(|err| map_import_io_error(&out_path, err))?;
        loop {
            let read_len = entry.read(&mut buffer).map_err(|err| {
                BedrockError::InvalidPathOrTraversal(format!(
                    "Failed while extracting '{raw_name}': {err}"
                ))
            })?;
            if read_len == 0 {
                break;
            }
            let chunk = read_len as u64;
            budget.record_bytes(chunk)?;
            total_bytes = total_bytes.saturating_add(chunk);
            out_file
                .write_all(&buffer[..read_len])
                .map_err(|err| map_import_io_error(&out_path, err))?;
        }
        out_file
            .flush()
            .map_err(|err| map_import_io_error(&out_path, err))?;
        file_count = file_count.saturating_add(1);
    }

    Ok(ExtractedUnit {
        dir: staging_dir.to_path_buf(),
        file_count,
        total_bytes,
    })
}

fn resolve_single_wrapper_dir(root: &Path, markers: &[&str]) -> Result<PathBuf> {
    if markers.iter().any(|marker| root.join(marker).is_file()) {
        return Ok(root.to_path_buf());
    }
    let mut subdirs = Vec::new();
    let mut has_files = false;
    let entries =
        std::fs::read_dir(to_windows_long_path(root)).map_err(|err| map_import_io_error(root, err))?;
    for item in entries {
        let entry = item.map_err(|err| map_import_io_error(root, err))?;
        let name = entry.file_name();
        if name.to_string_lossy().eq_ignore_ascii_case("__MACOSX") {
            continue;
        }
        let path = root.join(name);
        let meta = std::fs::symlink_metadata(to_windows_long_path(&path))
            .map_err(|err| map_import_io_error(&path, err))?;
        if is_reparse_point_or_symlink(&meta) {
            return Err(BedrockError::ZipSlipDetected(format!(
                "Refusing to traverse symlink or reparse point '{}'",
                path.display()
            )));
        }
        if meta.is_dir() {
            subdirs.push(path);
        } else if meta.is_file() {
            has_files = true;
        }
    }
    if !has_files && subdirs.len() == 1 {
        return Ok(subdirs.remove(0));
    }
    Ok(root.to_path_buf())
}

fn discover_addon_units(
    root: &Path,
    nested_archives: &mut Vec<PathBuf>,
    pack_dirs: &mut Vec<PathBuf>,
) -> Result<()> {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if dir.join("manifest.json").is_file() {
            pack_dirs.push(dir);
            continue;
        }
        let entries =
            std::fs::read_dir(to_windows_long_path(&dir)).map_err(|err| map_import_io_error(&dir, err))?;
        let mut children = Vec::new();
        for item in entries {
            let entry = item.map_err(|err| map_import_io_error(&dir, err))?;
            children.push(entry.file_name());
        }
        children.sort();
        for name in children {
            if name.to_string_lossy().eq_ignore_ascii_case("__MACOSX") {
                continue;
            }
            let path = dir.join(name);
            let meta = std::fs::symlink_metadata(to_windows_long_path(&path))
                .map_err(|err| map_import_io_error(&path, err))?;
            if is_reparse_point_or_symlink(&meta) {
                return Err(BedrockError::ZipSlipDetected(format!(
                    "Refusing to traverse symlink or reparse point '{}'",
                    path.display()
                )));
            }
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file()
                && path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| {
                        matches!(
                            e.to_ascii_lowercase().as_str(),
                            "mcpack" | "mcworld" | "mctemplate" | "mcaddon"
                        )
                    })
            {
                nested_archives.push(path);
            }
        }
    }
    nested_archives.sort();
    pack_dirs.sort();
    Ok(())
}

fn read_manifest_json(pack_dir: &Path) -> Result<serde_json::Value> {
    let manifest_path = pack_dir.join("manifest.json");
    let long_manifest = to_windows_long_path(&manifest_path);
    let meta = std::fs::symlink_metadata(&long_manifest).map_err(|_| {
        BedrockError::InvalidPathOrTraversal(format!(
            "Invalid pack '{}': missing manifest.json",
            pack_dir.display()
        ))
    })?;
    if is_reparse_point_or_symlink(&meta) || !meta.is_file() {
        return Err(BedrockError::InvalidPathOrTraversal(
            "Pack manifest.json must be a regular file".to_string(),
        ));
    }
    if meta.len() > MAX_MANIFEST_BYTES as u64 {
        return Err(BedrockError::InvalidPathOrTraversal(
            "Pack manifest.json exceeds maximum allowed size".to_string(),
        ));
    }
    let raw =
        std::fs::read(&long_manifest).map_err(|err| map_import_io_error(&manifest_path, err))?;
    let trimmed = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&raw);
    serde_json::from_slice(trimmed).map_err(|err| {
        BedrockError::InvalidPathOrTraversal(format!("Failed to parse manifest.json: {err}"))
    })
}

fn classify_pack_dir(pack_dir: &Path) -> Result<BedrockContentKind> {
    let manifest = read_manifest_json(pack_dir)?;
    let modules = manifest
        .get("modules")
        .and_then(|value| value.as_array())
        .ok_or_else(|| {
            BedrockError::InvalidPathOrTraversal(
                "Invalid pack manifest.json: missing 'modules' array".to_string(),
            )
        })?;
    for module in modules {
        let Some(module_type) = module.get("type").and_then(|value| value.as_str()) else {
            continue;
        };
        match module_type.to_ascii_lowercase().as_str() {
            "resources" => return Ok(BedrockContentKind::ResourcePack),
            "data" | "script" | "javascript" => return Ok(BedrockContentKind::BehaviorPack),
            "skin_pack" => return Ok(BedrockContentKind::SkinPack),
            "world_template" => return Ok(BedrockContentKind::WorldTemplate),
            _ => {}
        }
    }
    Err(BedrockError::InvalidPathOrTraversal(
        "Unsupported pack manifest.json module type. Expected resources, data, script, skin_pack, or world_template."
            .to_string(),
    ))
}

fn strip_minecraft_formatting(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '§' {
            let _ = chars.next();
            continue;
        }
        if !ch.is_control() {
            out.push(ch);
        }
    }
    out.trim().to_string()
}

fn read_manifest_display_name(pack_dir: &Path) -> Option<String> {
    let manifest = read_manifest_json(pack_dir).ok()?;
    let raw = manifest
        .get("header")
        .and_then(|header| header.get("name"))
        .and_then(|name| name.as_str())?;
    let cleaned = strip_minecraft_formatting(raw);
    (!cleaned.is_empty() && !cleaned.eq_ignore_ascii_case("pack.name")).then_some(cleaned)
}

fn read_world_display_name(world_dir: &Path) -> Option<String> {
    let levelname_path = world_dir.join("levelname.txt");
    let long_path = to_windows_long_path(&levelname_path);
    let meta = std::fs::symlink_metadata(&long_path).ok()?;
    if is_reparse_point_or_symlink(&meta) || !meta.is_file() || meta.len() > MAX_LEVELNAME_BYTES as u64
    {
        return None;
    }
    let raw = std::fs::read(&long_path).ok()?;
    let text = String::from_utf8_lossy(raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&raw));
    let cleaned = strip_minecraft_formatting(&text);
    (!cleaned.is_empty()).then_some(cleaned)
}

fn copy_unit_dir(src: &Path, dst: &Path, buffer_bytes: usize) -> Result<(u64, u64)> {
    ensure_dir_ready_for_import(dst)?;
    let mut buffer = vec![0_u8; buffer_bytes];
    let mut stack = vec![src.to_path_buf()];
    let mut file_count: u64 = 0;
    let mut total_bytes: u64 = 0;

    while let Some(current_dir) = stack.pop() {
        let rel_dir = current_dir.strip_prefix(src).map_err(|_| {
            BedrockError::InvalidPathOrTraversal(format!(
                "Pack directory '{}' escaped staging root",
                current_dir.display()
            ))
        })?;
        let target_dir = if rel_dir.as_os_str().is_empty() {
            dst.to_path_buf()
        } else {
            dst.join(rel_dir)
        };
        ensure_dir_ready_for_import(&target_dir)?;

        let entries = std::fs::read_dir(to_windows_long_path(&current_dir))
            .map_err(|err| map_import_io_error(&current_dir, err))?;
        for item in entries {
            let entry = item.map_err(|err| map_import_io_error(&current_dir, err))?;
            let entry_path = current_dir.join(entry.file_name());
            let long_entry = to_windows_long_path(&entry_path);
            let meta = std::fs::symlink_metadata(&long_entry)
                .map_err(|err| map_import_io_error(&entry_path, err))?;
            if is_reparse_point_or_symlink(&meta) {
                return Err(BedrockError::ZipSlipDetected(format!(
                    "Refusing to copy symlink or reparse point '{}'",
                    entry_path.display()
                )));
            }
            if meta.is_dir() {
                stack.push(entry_path);
            } else if meta.is_file() {
                let rel_file = entry_path.strip_prefix(src).map_err(|_| {
                    BedrockError::InvalidPathOrTraversal(format!(
                        "Pack file '{}' escaped staging root",
                        entry_path.display()
                    ))
                })?;
                let out_path = dst.join(rel_file);
                let mut reader =
                    File::open(&long_entry).map_err(|err| map_import_io_error(&entry_path, err))?;
                let mut writer = File::create(to_windows_long_path(&out_path))
                    .map_err(|err| map_import_io_error(&out_path, err))?;
                loop {
                    let read_len = reader
                        .read(&mut buffer)
                        .map_err(|err| map_import_io_error(&entry_path, err))?;
                    if read_len == 0 {
                        break;
                    }
                    writer
                        .write_all(&buffer[..read_len])
                        .map_err(|err| map_import_io_error(&out_path, err))?;
                    total_bytes = total_bytes.saturating_add(read_len as u64);
                }
                writer
                    .flush()
                    .map_err(|err| map_import_io_error(&out_path, err))?;
                file_count = file_count.saturating_add(1);
            }
        }
    }

    Ok((file_count, total_bytes))
}

fn ensure_dir_ready_for_import(dir: &Path) -> Result<()> {
    ensure_not_reparse_if_exists(dir)?;
    std::fs::create_dir_all(to_windows_long_path(dir))
        .map_err(|err| map_import_io_error(dir, err))?;
    ensure_not_reparse_if_exists(dir)
}

fn map_import_io_error(path: &Path, err: std::io::Error) -> BedrockError {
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
    use tempfile::TempDir;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    type TestResult = std::result::Result<(), Box<dyn std::error::Error>>;

    fn build_zip(path: &Path, entries: &[(&str, &[u8])]) -> TestResult {
        let file = File::create(path)?;
        let mut writer = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for (name, content) in entries {
            writer.start_file(*name, opts)?;
            writer.write_all(content)?;
        }
        writer.finish()?;
        Ok(())
    }

    #[test]
    fn import_mcworld_flat_and_wrapped_and_gdk_missing_user_guard() -> TestResult {
        let tmp = TempDir::new()?;
        let pack_mojang = tmp.path().join("shared").join("com.mojang");
        let world_mojang = tmp.path().join("user").join("com.mojang");

        let flat_world = tmp.path().join("my-survival.mcworld");
        build_zip(
            &flat_world,
            &[
                ("level.dat", b"level-data"),
                ("levelname.txt", b"\xC2\xA7aCool World"),
                ("db/000001.ldb", b"chunk-bytes"),
            ],
        )?;
        let imported = import_content_with_targets(
            &flat_world,
            &pack_mojang,
            Some(&world_mojang),
            65536,
        )?;
        assert_eq!(imported.len(), 1);
        assert_eq!(imported[0].kind, BedrockContentKind::World);
        assert_eq!(imported[0].name, "Cool World");
        assert!(Path::new(&imported[0].destination_path).join("level.dat").is_file());

        let wrapped_world = tmp.path().join("wrapped.mcworld");
        build_zip(
            &wrapped_world,
            &[
                ("WrapperFolder/level.dat", b"wrapped-level"),
                ("WrapperFolder/levelname.txt", b"Wrapped Map"),
            ],
        )?;
        let wrapped_imported = import_content_with_targets(
            &wrapped_world,
            &pack_mojang,
            Some(&world_mojang),
            65536,
        )?;
        assert_eq!(wrapped_imported.len(), 1);
        assert_eq!(wrapped_imported[0].name, "Wrapped Map");
        assert!(
            Path::new(&wrapped_imported[0].destination_path)
                .join("level.dat")
                .is_file()
        );

        let missing_user_err = import_content_with_targets(&flat_world, &pack_mojang, None, 65536);
        assert!(matches!(
            missing_user_err,
            Err(BedrockError::DataDirMissing(_))
        ));
        Ok(())
    }

    #[test]
    fn import_mcpack_classifies_all_types_with_bom_and_unique_names() -> TestResult {
        let tmp = TempDir::new()?;
        let pack_mojang = tmp.path().join("com.mojang");

        let cases = [
            (
                "rp.mcpack",
                "\u{feff}{\"header\":{\"name\":\"§bHD Pack\"},\"modules\":[{\"type\":\"resources\"}]}",
                BedrockContentKind::ResourcePack,
                "resource_packs",
                "HD Pack",
            ),
            (
                "bp.mcpack",
                "{\"header\":{\"name\":\"Script Pack\"},\"modules\":[{\"type\":\"script\"}]}",
                BedrockContentKind::BehaviorPack,
                "behavior_packs",
                "Script Pack",
            ),
            (
                "skin.mcpack",
                "{\"header\":{\"name\":\"Skin Set\"},\"modules\":[{\"type\":\"skin_pack\"}]}",
                BedrockContentKind::SkinPack,
                "skin_packs",
                "Skin Set",
            ),
            (
                "tpl.mctemplate",
                "{\"header\":{\"name\":\"Skyblock Template\"},\"modules\":[{\"type\":\"world_template\"}]}",
                BedrockContentKind::WorldTemplate,
                "world_templates",
                "Skyblock Template",
            ),
        ];

        for (file_name, manifest, expected_kind, expected_folder, expected_name) in cases {
            let archive = tmp.path().join(file_name);
            build_zip(&archive, &[("manifest.json", manifest.as_bytes())])?;
            let items = import_content_with_targets(&archive, &pack_mojang, None, 65536)?;
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].kind, expected_kind);
            assert_eq!(items[0].name, expected_name);
            let dest = PathBuf::from(&items[0].destination_path);
            assert_eq!(dest.parent(), Some(pack_mojang.join(expected_folder).as_path()));
            assert!(dest.join("manifest.json").is_file());
        }

        let dup_archive = tmp.path().join("rp.mcpack");
        let second = import_content_with_targets(&dup_archive, &pack_mojang, None, 65536)?;
        assert_eq!(
            std::fs::read_dir(pack_mojang.join("resource_packs"))?.count(),
            2
        );
        assert!(PathBuf::from(&second[0].destination_path).is_dir());
        Ok(())
    }

    #[test]
    fn import_mcaddon_handles_nested_and_sibling_packs_and_rolls_back_on_error() -> TestResult {
        let tmp = TempDir::new()?;
        let pack_mojang = tmp.path().join("com.mojang");

        let rp_bytes_path = tmp.path().join("nested_rp.mcpack");
        build_zip(
            &rp_bytes_path,
            &[(
                "manifest.json",
                br#"{"header":{"name":"Nested RP"},"modules":[{"type":"resources"}]}"#,
            )],
        )?;
        let bp_bytes_path = tmp.path().join("nested_bp.mcpack");
        build_zip(
            &bp_bytes_path,
            &[(
                "manifest.json",
                br#"{"header":{"name":"Nested BP"},"modules":[{"type":"data"}]}"#,
            )],
        )?;
        let rp_bytes = std::fs::read(&rp_bytes_path)?;
        let bp_bytes = std::fs::read(&bp_bytes_path)?;

        let nested_addon = tmp.path().join("combo.mcaddon");
        build_zip(
            &nested_addon,
            &[("rp.mcpack", &rp_bytes), ("bp.mcpack", &bp_bytes)],
        )?;
        let items = import_content_with_targets(&nested_addon, &pack_mojang, None, 65536)?;
        assert_eq!(items.len(), 2);
        assert!(items.iter().any(|i| i.kind == BedrockContentKind::ResourcePack));
        assert!(items.iter().any(|i| i.kind == BedrockContentKind::BehaviorPack));

        let sibling_mojang = tmp.path().join("sibling").join("com.mojang");
        let sibling_addon = tmp.path().join("sibling.mcaddon");
        build_zip(
            &sibling_addon,
            &[
                (
                    "MyRP/manifest.json",
                    br#"{"header":{"name":"Sibling RP"},"modules":[{"type":"resources"}]}"#,
                ),
                (
                    "MyBP/manifest.json",
                    br#"{"header":{"name":"Sibling BP"},"modules":[{"type":"data"}]}"#,
                ),
            ],
        )?;
        let sibling_items =
            import_content_with_targets(&sibling_addon, &sibling_mojang, None, 65536)?;
        assert_eq!(sibling_items.len(), 2);

        let bad_bp_path = tmp.path().join("bad_bp.mcpack");
        build_zip(&bad_bp_path, &[("../escape.txt", b"evil")])?;
        let bad_bp_bytes = std::fs::read(&bad_bp_path)?;
        let rollback_mojang = tmp.path().join("rollback").join("com.mojang");
        let failing_addon = tmp.path().join("failing.mcaddon");
        build_zip(
            &failing_addon,
            &[("01-good.mcpack", &rp_bytes), ("02-bad.mcpack", &bad_bp_bytes)],
        )?;
        let err = import_content_with_targets(&failing_addon, &rollback_mojang, None, 65536);
        assert!(matches!(err, Err(BedrockError::ZipSlipDetected(_))));
        let rp_dir = rollback_mojang.join("resource_packs");
        if rp_dir.exists() {
            assert_eq!(std::fs::read_dir(&rp_dir)?.count(), 0);
        }
        assert!(!tmp.path().join("escape.txt").exists());
        Ok(())
    }

    #[test]
    fn import_rejects_zip_slip_and_symlink_entries() -> TestResult {
        let tmp = TempDir::new()?;
        let pack_mojang = tmp.path().join("com.mojang");

        let slip_archive = tmp.path().join("slip.mcpack");
        build_zip(&slip_archive, &[("../pwned.txt", b"evil")])?;
        let err = import_content_with_targets(&slip_archive, &pack_mojang, None, 65536);
        assert!(matches!(err, Err(BedrockError::ZipSlipDetected(_))));
        assert!(!tmp.path().join("pwned.txt").exists());

        let symlink_archive = tmp.path().join("symlink.mcpack");
        {
            let file = File::create(&symlink_archive)?;
            let mut writer = ZipWriter::new(file);
            writer.add_symlink("link", "target", SimpleFileOptions::default())?;
            writer.finish()?;
        }
        let symlink_err = import_content_with_targets(&symlink_archive, &pack_mojang, None, 65536);
        assert!(matches!(symlink_err, Err(BedrockError::ZipSlipDetected(_))));
        Ok(())
    }

    #[test]
    fn import_addon_edge_cases_missing_world_limit_and_symlink_ancestor() -> TestResult {
        let tmp = TempDir::new()?;
        let pack_mojang = tmp.path().join("com.mojang");

        let world_zip = tmp.path().join("inner.mcworld");
        build_zip(&world_zip, &[("level.dat", b"data")])?;
        let world_bytes = std::fs::read(&world_zip)?;
        let addon_with_world = tmp.path().join("world_addon.mcaddon");
        build_zip(&addon_with_world, &[("map.mcworld", &world_bytes)])?;
        let missing_world_err =
            import_content_with_targets(&addon_with_world, &pack_mojang, None, 65536);
        assert!(matches!(
            missing_world_err,
            Err(BedrockError::DataDirMissing(_))
        ));

        let rp_zip = tmp.path().join("tiny_rp.mcpack");
        build_zip(
            &rp_zip,
            &[(
                "manifest.json",
                br#"{"header":{"name":"Tiny"},"modules":[{"type":"resources"}]}"#,
            )],
        )?;
        let rp_bytes = std::fs::read(&rp_zip)?;
        let many_addon = tmp.path().join("too_many.mcaddon");
        {
            let file = File::create(&many_addon)?;
            let mut writer = ZipWriter::new(file);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            for idx in 0..33 {
                writer.start_file(format!("pack-{idx:02}.mcpack"), opts)?;
                writer.write_all(&rp_bytes)?;
            }
            writer.finish()?;
        }
        let limit_err = import_content_with_targets(&many_addon, &pack_mojang, None, 65536);
        assert!(matches!(
            limit_err,
            Err(BedrockError::InvalidPathOrTraversal(_))
        ));

        let real_target = tmp.path().join("real-shared");
        std::fs::create_dir_all(&real_target)?;
        let shared_link = tmp.path().join("Users").join("Shared");
        std::fs::create_dir_all(tmp.path().join("Users"))?;
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_dir(&real_target, &shared_link).is_ok();
        #[cfg(not(windows))]
        let linked = std::os::unix::fs::symlink(&real_target, &shared_link).is_ok();
        if linked {
            let link_mojang = shared_link.join("games").join("com.mojang");
            let sym_err = import_content_with_targets(&rp_zip, &link_mojang, None, 65536);
            assert!(matches!(
                sym_err,
                Err(BedrockError::InvalidPathOrTraversal(_))
            ));
        }

        Ok(())
    }
}
