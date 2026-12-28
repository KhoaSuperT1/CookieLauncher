use crate::error::{BedrockError, Result, is_io_locked_or_access_denied};
use crate::installations::is_reparse_point_or_symlink;
use crate::models::{BedrockChannel, BedrockPackageFormat, BedrockVersionStatus};
use crate::paths::{BedrockPaths, to_windows_long_path};
use chrono::Utc;
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteConnection, SqliteJournalMode, SqlitePool,
    SqlitePoolOptions, SqliteSynchronous,
};
use sqlx::Connection;
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;

const TEMP_DIR_PREFIXES: &[&str] = &[
    ".extracting-",
    ".replacing-",
    ".deleting-",
    ".staging-",
    ".restoring-",
    ".revert-",
    ".migrating-",
];
const MIGRATING_DIR_PREFIXES: &[&str] = &[".migrating-"];
const LIVE_PARENT_TEMP_PREFIXES: &[&str] = &[".staging-", ".restoring-", ".revert-"];
const STAGING_ONLY_PREFIXES: &[&str] = &[".staging-"];
const ADDON_TEMP_PREFIXES: &[&str] = &["cookielauncher-addon-"];
const CONTENT_SUBDIRS: &[&str] = &[
    "minecraftWorlds",
    "resource_packs",
    "behavior_packs",
    "skin_packs",
    "world_templates",
];
const ROLLBACK_PREFIX: &str = ".rollback-";

pub const SCHEMA_VERSION: u32 = 3;
pub const LATEST_RELEASE_UUID: &str = "latest-release";
pub const LATEST_PREVIEW_UUID: &str = "latest-preview";
pub const LATEST_BETA_UUID: &str = "latest-beta";
pub const DEFAULT_INSTALLATION_DIR: &str = "latest-release";
const DEFAULT_INSTALLATION_NAME: &str = "Latest Release";
const DEFAULT_PREVIEW_NAME: &str = "Latest Preview";
const DEFAULT_BETA_NAME: &str = "Latest Beta";

const DDL_SCHEMA_MIGRATIONS: &str = "CREATE TABLE IF NOT EXISTS schema_migrations (
    version INTEGER PRIMARY KEY,
    applied_at TEXT NOT NULL
)";

const DDL_BEDROCK_SETTINGS: &str = "CREATE TABLE IF NOT EXISTS bedrock_settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at TEXT NOT NULL
)";

const DDL_BEDROCK_VERSIONS: &str = "CREATE TABLE IF NOT EXISTS bedrock_versions (
    uuid TEXT PRIMARY KEY,
    version_name TEXT NOT NULL,
    update_id TEXT NOT NULL,
    revision_number INTEGER NOT NULL DEFAULT 1,
    channel TEXT NOT NULL CHECK(channel IN ('release', 'beta', 'preview')),
    package_format TEXT NOT NULL CHECK(package_format IN ('uwp_appx', 'gdk_msixvc')),
    status TEXT NOT NULL CHECK(status IN ('remote', 'downloading', 'extracting', 'installed', 'failed')),
    install_dir TEXT,
    package_size_bytes INTEGER,
    installed_at TEXT,
    updated_at TEXT NOT NULL,
    package_full_name TEXT,
    gdk_urls_json TEXT,
    architecture TEXT NOT NULL DEFAULT 'x64'
)";

const DDL_BEDROCK_INSTALLATIONS: &str = "CREATE TABLE IF NOT EXISTS bedrock_installations (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    version_uuid TEXT NOT NULL,
    icon TEXT,
    directory_name TEXT NOT NULL UNIQUE,
    last_played_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    FOREIGN KEY(version_uuid) REFERENCES bedrock_versions(uuid)
)";

const DDL_BEDROCK_BACKUPS: &str = "CREATE TABLE IF NOT EXISTS bedrock_backups (
    id TEXT PRIMARY KEY,
    installation_id TEXT,
    label TEXT NOT NULL,
    archive_path TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    created_at TEXT NOT NULL
)";

#[derive(Debug, Clone)]
pub struct BedrockDb {
    pool: SqlitePool,
}

impl BedrockDb {
    pub async fn open(paths: &BedrockPaths) -> Result<Self> {
        paths.ensure_layout().await?;

        let db_path = paths.db_path();
        let db_existed = tokio::fs::try_exists(&db_path).await.map_err(|err| {
            BedrockError::DbError(format!(
                "Failed to inspect database path '{}': {err}",
                db_path.display()
            ))
        })?;

        let current_version = if db_existed {
            read_current_schema_version(&db_path).await?
        } else {
            0
        };

        if db_existed && current_version > i64::from(SCHEMA_VERSION) {
            return Err(BedrockError::DbError(format!(
                "Database schema version {current_version} is newer than supported version {SCHEMA_VERSION}"
            )));
        }

        if db_existed && current_version < i64::from(SCHEMA_VERSION) {
            backup_db_before_migration(paths, SCHEMA_VERSION).await?;
        }

        if db_existed && current_version > 0 && current_version < 3 {
            migrate_bedrock_versions_to_v3(&db_path, current_version).await?;
        }

        let options = SqliteConnectOptions::new()
            .filename(&db_path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .busy_timeout(Duration::from_secs(5))
            .statement_cache_capacity(32)
            .foreign_keys(true);

        let pool = SqlitePoolOptions::new()
            .min_connections(0)
            .max_connections(2)
            .idle_timeout(Duration::from_secs(30))
            .connect_with(options)
            .await?;

        apply_migrations_and_seed(&pool, paths, current_version).await?;
        let loaded_settings = crate::settings::get_settings(&pool).await.ok();
        let custom_versions_dir = loaded_settings
            .as_ref()
            .and_then(|s| s.custom_versions_dir.clone())
            .map(PathBuf::from);
        let custom_backups_dir = loaded_settings
            .and_then(|s| s.custom_backups_dir)
            .map(PathBuf::from);
        let live_com_mojang_parents = collect_live_com_mojang_parents();
        let sweep_paths = paths.clone();
        let addon_temp_root = std::env::temp_dir();
        if let Err(err) = tokio::task::spawn_blocking(move || {
            sweep_orphaned_temp_entries_with_roots(
                &sweep_paths,
                custom_versions_dir.as_deref(),
                custom_backups_dir.as_deref(),
                &live_com_mojang_parents,
                Some(&addon_temp_root),
            );
        })
        .await
        {
            tracing::warn!("Orphan temp sweep task failed: {err}");
        }
        crate::versions::reconcile_interrupted_versions(&pool).await?;

        Ok(Self { pool })
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub async fn close(&self) {
        self.pool.close().await;
    }
}

pub async fn backup_db_before_migration(
    paths: &BedrockPaths,
    target_version: u32,
) -> Result<Option<PathBuf>> {
    let db_path = paths.db_path();
    let exists = tokio::fs::try_exists(&db_path).await.map_err(|err| {
        BedrockError::DbError(format!(
            "Failed to inspect database file '{}': {err}",
            db_path.display()
        ))
    })?;

    if !exists {
        return Ok(None);
    }

    let backups_dir = paths.db_backups_dir();
    tokio::fs::create_dir_all(&backups_dir).await.map_err(|err| {
        if is_io_locked_or_access_denied(&err) {
            BedrockError::IoLocked(format!(
                "Backup directory '{}' is locked: {err}",
                backups_dir.display()
            ))
        } else {
            BedrockError::DbError(format!(
                "Failed to create database backup directory '{}': {err}",
                backups_dir.display()
            ))
        }
    })?;

    let timestamp = Utc::now().format("%Y%m%dT%H%M%S%.3fZ");
    let backup_path = backups_dir.join(format!("bedrock-before-v{target_version}-{timestamp}.db"));
    let backup_path_str = backup_path.to_str().ok_or_else(|| {
        BedrockError::InvalidPathOrTraversal(format!(
            "Backup path '{}' is not valid UTF-8",
            backup_path.display()
        ))
    })?;

    let options = SqliteConnectOptions::new()
        .filename(&db_path)
        .create_if_missing(false)
        .busy_timeout(Duration::from_secs(5));

    let mut conn = SqliteConnection::connect_with(&options)
        .await
        .map_err(|err| {
            BedrockError::DbError(format!(
                "Failed to open database '{}' for backup: {err}",
                db_path.display()
            ))
        })?;

    let vacuum_result = sqlx::query("VACUUM INTO ?")
        .bind(backup_path_str)
        .execute(&mut conn)
        .await;

    let close_result = conn.close().await;
    if let Err(err) = close_result {
        tracing::warn!("Failed to close backup SQLite connection: {err}");
    }

    vacuum_result.map_err(|err| {
        BedrockError::DbError(format!(
            "Failed to snapshot database to '{}': {err}",
            backup_path.display()
        ))
    })?;

    prune_db_migration_backups(&backups_dir, 3).await;

    Ok(Some(backup_path))
}

async fn prune_db_migration_backups(backups_dir: &Path, keep_count: usize) {
    let mut entries = match tokio::fs::read_dir(backups_dir).await {
        Ok(entries) => entries,
        Err(err) => {
            tracing::warn!(
                "Failed to read database backup directory '{}' for pruning: {err}",
                backups_dir.display()
            );
            return;
        }
    };

    let mut snapshots = Vec::new();
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name_os = entry.file_name();
        let name = name_os.to_string_lossy().into_owned();
        if !name.starts_with("bedrock-before-v") || !name.ends_with(".db") {
            continue;
        }
        let path = backups_dir.join(&name_os);
        let Ok(meta) = tokio::fs::symlink_metadata(&path).await else {
            continue;
        };
        if is_reparse_point_or_symlink(&meta) || !meta.is_file() {
            continue;
        }
        snapshots.push((meta.modified().ok(), name, path));
    }

    snapshots.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    for (_, _, path) in snapshots.into_iter().skip(keep_count) {
        if let Err(err) = tokio::fs::remove_file(&path).await {
            tracing::warn!(
                "Failed to prune old database migration snapshot '{}': {err}",
                path.display()
            );
        }
    }
}

async fn read_current_schema_version(db_path: &PathBuf) -> Result<i64> {
    let options = SqliteConnectOptions::new()
        .filename(db_path)
        .create_if_missing(false)
        .busy_timeout(Duration::from_secs(5));

    let mut conn = SqliteConnection::connect_with(&options).await?;

    let query_result: Result<i64> = async {
        let table_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'schema_migrations'",
        )
        .fetch_one(&mut conn)
        .await?;

        if table_count == 0 {
            return Ok(0);
        }

        let max_version: i64 =
            sqlx::query_scalar("SELECT COALESCE(MAX(version), 0) FROM schema_migrations")
                .fetch_one(&mut conn)
                .await?;

        Ok(max_version)
    }
    .await;

    let close_result = conn.close().await;
    if let Err(err) = close_result {
        tracing::warn!("Failed to close schema probe SQLite connection: {err}");
    }

    query_result
}

async fn migrate_bedrock_versions_to_v3(db_path: &Path, current_version: i64) -> Result<()> {
    let options = SqliteConnectOptions::new()
        .filename(db_path)
        .create_if_missing(false)
        .busy_timeout(Duration::from_secs(5));

    let mut conn = SqliteConnection::connect_with(&options).await.map_err(|err| {
        BedrockError::DbError(format!(
            "Failed to open database '{}' for v3 migration: {err}",
            db_path.display()
        ))
    })?;

    let migration_result: Result<()> = async {
        let now = Utc::now().to_rfc3339();
        sqlx::query("PRAGMA foreign_keys = OFF")
            .execute(&mut conn)
            .await?;

        let tx_result: Result<()> = async {
            sqlx::query("BEGIN").execute(&mut conn).await?;

            let table_exists: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'bedrock_versions'",
            )
            .fetch_one(&mut conn)
            .await?;

            if table_exists > 0 {
                let columns = sqlx::query("PRAGMA table_info(bedrock_versions)")
                    .fetch_all(&mut conn)
                    .await?;
                let existing: std::collections::HashSet<String> = columns
                    .iter()
                    .filter_map(|row| sqlx::Row::try_get::<String, _>(row, "name").ok())
                    .map(|name| name.to_ascii_lowercase())
                    .collect();

                for (column_name, ddl) in [
                    (
                        "package_full_name",
                        "ALTER TABLE bedrock_versions ADD COLUMN package_full_name TEXT",
                    ),
                    (
                        "gdk_urls_json",
                        "ALTER TABLE bedrock_versions ADD COLUMN gdk_urls_json TEXT",
                    ),
                    (
                        "architecture",
                        "ALTER TABLE bedrock_versions ADD COLUMN architecture TEXT NOT NULL DEFAULT 'x64'",
                    ),
                ] {
                    if !existing.contains(column_name) {
                        sqlx::query(ddl).execute(&mut conn).await?;
                    }
                }

                sqlx::query(
                    "CREATE TABLE bedrock_versions_v3 (
                        uuid TEXT PRIMARY KEY,
                        version_name TEXT NOT NULL,
                        update_id TEXT NOT NULL,
                        revision_number INTEGER NOT NULL DEFAULT 1,
                        channel TEXT NOT NULL CHECK(channel IN ('release', 'beta', 'preview')),
                        package_format TEXT NOT NULL CHECK(package_format IN ('uwp_appx', 'gdk_msixvc')),
                        status TEXT NOT NULL CHECK(status IN ('remote', 'downloading', 'extracting', 'installed', 'failed')),
                        install_dir TEXT,
                        package_size_bytes INTEGER,
                        installed_at TEXT,
                        updated_at TEXT NOT NULL,
                        package_full_name TEXT,
                        gdk_urls_json TEXT,
                        architecture TEXT NOT NULL DEFAULT 'x64'
                    )",
                )
                .execute(&mut conn)
                .await?;

                sqlx::query(
                    "INSERT INTO bedrock_versions_v3 (
                        uuid,
                        version_name,
                        update_id,
                        revision_number,
                        channel,
                        package_format,
                        status,
                        install_dir,
                        package_size_bytes,
                        installed_at,
                        updated_at,
                        package_full_name,
                        gdk_urls_json,
                        architecture
                    )
                    SELECT
                        uuid,
                        version_name,
                        update_id,
                        revision_number,
                        channel,
                        package_format,
                        status,
                        install_dir,
                        package_size_bytes,
                        installed_at,
                        updated_at,
                        package_full_name,
                        gdk_urls_json,
                        architecture
                    FROM bedrock_versions",
                )
                .execute(&mut conn)
                .await?;
                sqlx::query("DROP TABLE bedrock_versions")
                    .execute(&mut conn)
                    .await?;
                sqlx::query("ALTER TABLE bedrock_versions_v3 RENAME TO bedrock_versions")
                    .execute(&mut conn)
                    .await?;
            }

            if current_version < 2 {
                sqlx::query(
                    "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (?, ?)",
                )
                .bind(2_i64)
                .bind(&now)
                .execute(&mut conn)
                .await?;
            }
            sqlx::query(
                "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (?, ?)",
            )
            .bind(3_i64)
            .bind(&now)
            .execute(&mut conn)
            .await?;

            sqlx::query("COMMIT").execute(&mut conn).await?;
            Ok(())
        }
        .await;

        if tx_result.is_err() {
            let _ = sqlx::query("ROLLBACK").execute(&mut conn).await;
        }
        let _ = sqlx::query("PRAGMA foreign_keys = ON")
            .execute(&mut conn)
            .await;
        tx_result?;

        let fk_violations = sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(&mut conn)
            .await?;
        if !fk_violations.is_empty() {
            return Err(BedrockError::DbError(format!(
                "Database foreign key check failed after v3 migration ({} violation(s))",
                fk_violations.len()
            )));
        }

        Ok(())
    }
    .await;

    let close_result = conn.close().await;
    if let Err(err) = close_result {
        tracing::warn!("Failed to close v3 migration SQLite connection: {err}");
    }

    migration_result
}

async fn apply_migrations_and_seed(
    pool: &SqlitePool,
    paths: &BedrockPaths,
    current_version: i64,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    let mut tx = pool.begin().await?;

    if current_version < i64::from(SCHEMA_VERSION) {
        for statement in [
            DDL_SCHEMA_MIGRATIONS,
            DDL_BEDROCK_SETTINGS,
            DDL_BEDROCK_VERSIONS,
            DDL_BEDROCK_INSTALLATIONS,
            DDL_BEDROCK_BACKUPS,
        ] {
            sqlx::query(statement).execute(&mut *tx).await?;
        }

        if current_version < 1 {
            sqlx::query(
                "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (?, ?)",
            )
            .bind(1_i64)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
        }

        if current_version < 2 {
            sqlx::query(
                "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (?, ?)",
            )
            .bind(2_i64)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
        }

        if current_version < 3 {
            sqlx::query(
                "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (?, ?)",
            )
            .bind(3_i64)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
        }
    }

    for (sentinel_uuid, display_name, channel) in [
        (
            LATEST_RELEASE_UUID,
            DEFAULT_INSTALLATION_NAME,
            BedrockChannel::Release,
        ),
        (
            LATEST_PREVIEW_UUID,
            DEFAULT_PREVIEW_NAME,
            BedrockChannel::Preview,
        ),
        (LATEST_BETA_UUID, DEFAULT_BETA_NAME, BedrockChannel::Beta),
    ] {
        sqlx::query(
            "INSERT OR IGNORE INTO bedrock_versions (
                uuid,
                version_name,
                update_id,
                revision_number,
                channel,
                package_format,
                status,
                install_dir,
                package_size_bytes,
                installed_at,
                updated_at,
                package_full_name,
                gdk_urls_json,
                architecture
            ) VALUES (?, ?, ?, ?, ?, ?, ?, NULL, NULL, NULL, ?, NULL, NULL, 'x64')",
        )
        .bind(sentinel_uuid)
        .bind(display_name)
        .bind(sentinel_uuid)
        .bind(1_i64)
        .bind(channel.as_str())
        .bind(BedrockPackageFormat::UwpAppx.as_str())
        .bind(BedrockVersionStatus::Remote.as_str())
        .bind(&now)
        .execute(&mut *tx)
        .await?;
    }

    let installation_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM bedrock_installations")
            .fetch_one(&mut *tx)
            .await?;

    let seeded_default = installation_count == 0;
    if seeded_default {
        sqlx::query(
            "INSERT INTO bedrock_installations (
                id,
                name,
                version_uuid,
                icon,
                directory_name,
                last_played_at,
                created_at,
                updated_at
            ) VALUES (?, ?, ?, NULL, ?, NULL, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(DEFAULT_INSTALLATION_NAME)
        .bind(LATEST_RELEASE_UUID)
        .bind(DEFAULT_INSTALLATION_DIR)
        .bind(&now)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;

    if seeded_default {
        let default_dir = paths.installations_dir().join(DEFAULT_INSTALLATION_DIR);
        tokio::fs::create_dir_all(&default_dir).await.map_err(|err| {
            if is_io_locked_or_access_denied(&err) {
                BedrockError::IoLocked(format!(
                    "Default installation directory '{}' is locked: {err}",
                    default_dir.display()
                ))
            } else {
                BedrockError::InvalidPathOrTraversal(format!(
                    "Failed to create default installation directory '{}': {err}",
                    default_dir.display()
                ))
            }
        })?;
    }

    Ok(())
}

#[cfg(test)]
pub(crate) fn sweep_orphaned_temp_entries(paths: &BedrockPaths) {
    sweep_orphaned_temp_entries_with_extras(paths, None, None, None);
}

fn collect_live_com_mojang_parents() -> Vec<PathBuf> {
    let mut candidates = vec![
        crate::mojang_data::default_uwp_com_mojang_dir_for_channel(BedrockChannel::Release),
        crate::mojang_data::default_uwp_com_mojang_dir_for_channel(BedrockChannel::Preview),
        crate::mojang_data::default_gdk_com_mojang_dir_for_channel(BedrockChannel::Release),
        crate::mojang_data::default_gdk_com_mojang_dir_for_channel(BedrockChannel::Preview),
    ];
    for channel in [BedrockChannel::Release, BedrockChannel::Preview] {
        if let Ok(user_dirs) = crate::mojang_data::gdk_user_com_mojang_dirs_for_channel(channel) {
            for (_uid, path) in user_dirs {
                candidates.push(Ok(path));
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut parents = Vec::new();
    for result in candidates {
        if let Ok(dir) = result
            && let Some(parent) = dir.parent()
        {
            let key = crate::versions::normalize_path_for_compare(parent);
            if seen.insert(key) {
                parents.push(parent.to_path_buf());
            }
        }
    }
    parents
}

#[cfg(test)]
pub(crate) fn sweep_orphaned_temp_entries_with_extras(
    paths: &BedrockPaths,
    custom_versions_dir: Option<&Path>,
    custom_backups_dir: Option<&Path>,
    live_com_mojang_parent: Option<&Path>,
) {
    let parents: Vec<PathBuf> = live_com_mojang_parent
        .into_iter()
        .map(Path::to_path_buf)
        .collect();
    sweep_orphaned_temp_entries_with_live_parents(
        paths,
        custom_versions_dir,
        custom_backups_dir,
        &parents,
    );
}

#[cfg(test)]
pub(crate) fn sweep_orphaned_temp_entries_with_live_parents(
    paths: &BedrockPaths,
    custom_versions_dir: Option<&Path>,
    custom_backups_dir: Option<&Path>,
    live_com_mojang_parents: &[PathBuf],
) {
    sweep_orphaned_temp_entries_with_roots(
        paths,
        custom_versions_dir,
        custom_backups_dir,
        live_com_mojang_parents,
        None,
    );
}

pub(crate) fn sweep_orphaned_temp_entries_with_roots(
    paths: &BedrockPaths,
    custom_versions_dir: Option<&Path>,
    custom_backups_dir: Option<&Path>,
    live_com_mojang_parents: &[PathBuf],
    addon_temp_root: Option<&Path>,
) {
    if crate::system::is_bedrock_running() {
        return;
    }

    let default_versions_dir = paths.versions_dir();
    sweep_temp_dir_entries(&default_versions_dir, TEMP_DIR_PREFIXES, None, false);

    let installations_dir = paths.installations_dir();
    let long_installations = to_windows_long_path(&installations_dir);
    if let Ok(meta) = std::fs::symlink_metadata(&long_installations)
        && !is_reparse_point_or_symlink(&meta)
        && meta.is_dir()
    {
        sweep_temp_dir_entries(&installations_dir, TEMP_DIR_PREFIXES, None, false);
        if let Ok(entries) = std::fs::read_dir(&long_installations) {
            for entry in entries.flatten() {
                let child_path = installations_dir.join(entry.file_name());
                let long_child = to_windows_long_path(&child_path);
                let Ok(child_meta) = std::fs::symlink_metadata(&long_child) else {
                    continue;
                };
                if is_reparse_point_or_symlink(&child_meta) || !child_meta.is_dir() {
                    continue;
                }
                let expected_dest = child_path.join("com.mojang");
                sweep_temp_dir_entries(
                    &child_path,
                    TEMP_DIR_PREFIXES,
                    Some(&expected_dest),
                    false,
                );
                sweep_com_mojang_staging_dirs(&expected_dest);

                let gdk_users_dir = child_path.join("gdk-users");
                let long_gdk_users = to_windows_long_path(&gdk_users_dir);
                if let Ok(users_meta) = std::fs::symlink_metadata(&long_gdk_users)
                    && !is_reparse_point_or_symlink(&users_meta)
                    && users_meta.is_dir()
                    && let Ok(user_entries) = std::fs::read_dir(&long_gdk_users)
                {
                    for user_entry in user_entries.flatten() {
                        let uid_dir = gdk_users_dir.join(user_entry.file_name());
                        let long_uid = to_windows_long_path(&uid_dir);
                        let Ok(uid_meta) = std::fs::symlink_metadata(&long_uid) else {
                            continue;
                        };
                        if is_reparse_point_or_symlink(&uid_meta) || !uid_meta.is_dir() {
                            continue;
                        }
                        let uid_mojang = uid_dir.join("com.mojang");
                        sweep_temp_dir_entries(
                            &uid_dir,
                            TEMP_DIR_PREFIXES,
                            Some(&uid_mojang),
                            false,
                        );
                        sweep_com_mojang_staging_dirs(&uid_mojang);
                    }
                }
            }
        }
    }

    let default_backups_dir = paths.com_mojang_backups_dir();
    sweep_temp_dir_entries(&default_backups_dir, MIGRATING_DIR_PREFIXES, None, true);
    sweep_backup_zip_parts(&default_backups_dir);

    if let Some(custom_dir) = custom_versions_dir
        && crate::versions::normalize_path_for_compare(custom_dir)
            != crate::versions::normalize_path_for_compare(&default_versions_dir)
    {
        sweep_temp_dir_entries(custom_dir, TEMP_DIR_PREFIXES, None, false);
    }

    if let Some(custom_backups) = custom_backups_dir
        && crate::versions::normalize_path_for_compare(custom_backups)
            != crate::versions::normalize_path_for_compare(&default_backups_dir)
    {
        sweep_temp_dir_entries(custom_backups, MIGRATING_DIR_PREFIXES, None, true);
        sweep_backup_zip_parts(custom_backups);
    }

    for live_parent in live_com_mojang_parents {
        let expected_live = live_parent.join("com.mojang");
        sweep_temp_dir_entries(
            live_parent,
            LIVE_PARENT_TEMP_PREFIXES,
            Some(&expected_live),
            true,
        );
        sweep_com_mojang_staging_dirs(&expected_live);
    }

    if let Some(temp_root) = addon_temp_root {
        sweep_orphaned_addon_temp_dirs(temp_root);
    }
}

fn sweep_com_mojang_staging_dirs(com_mojang_dir: &Path) {
    let long_root = to_windows_long_path(com_mojang_dir);
    let Ok(root_meta) = std::fs::symlink_metadata(&long_root) else {
        return;
    };
    if is_reparse_point_or_symlink(&root_meta) || !root_meta.is_dir() {
        return;
    }
    sweep_temp_dir_entries(com_mojang_dir, STAGING_ONLY_PREFIXES, None, true);
    for subdir in CONTENT_SUBDIRS {
        sweep_temp_dir_entries(&com_mojang_dir.join(subdir), STAGING_ONLY_PREFIXES, None, true);
    }
}

fn sweep_orphaned_addon_temp_dirs(temp_root: &Path) {
    sweep_temp_dir_entries(temp_root, ADDON_TEMP_PREFIXES, None, true);
}

fn sweep_temp_dir_entries(
    dir: &Path,
    prefixes: &[&str],
    rollback_destination: Option<&Path>,
    dirs_only: bool,
) {
    let long_dir = to_windows_long_path(dir);
    let Ok(root_meta) = std::fs::symlink_metadata(&long_dir) else {
        return;
    };
    if is_reparse_point_or_symlink(&root_meta) || !root_meta.is_dir() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(&long_dir) else {
        return;
    };

    for entry in entries.flatten() {
        let name_os = entry.file_name();
        let name = name_os.to_string_lossy();
        let entry_path = dir.join(&name_os);
        let long_entry = to_windows_long_path(&entry_path);

        let Ok(meta) = std::fs::symlink_metadata(&long_entry) else {
            continue;
        };
        if is_reparse_point_or_symlink(&meta) {
            continue;
        }

        if name.starts_with(ROLLBACK_PREFIX) {
            let destination_missing = rollback_destination.is_none_or(|dest| {
                std::fs::symlink_metadata(to_windows_long_path(dest)).is_err()
            });
            if destination_missing {
                tracing::warn!(
                    "Preserving orphaned rollback entry '{}' because its destination is missing",
                    entry_path.display()
                );
            } else {
                tracing::warn!(
                    "Preserving rollback entry '{}' for manual inspection",
                    entry_path.display()
                );
            }
            continue;
        }

        if !prefixes.iter().any(|prefix| name.starts_with(prefix)) {
            continue;
        }

        let remove_result = if meta.is_dir() {
            std::fs::remove_dir_all(&long_entry)
        } else if !dirs_only && meta.is_file() {
            std::fs::remove_file(&long_entry)
        } else {
            continue;
        };

        if let Err(err) = remove_result {
            tracing::warn!(
                "Failed to sweep orphaned temp entry '{}': {err}",
                entry_path.display()
            );
        }
    }
}

fn sweep_backup_zip_parts(backups_dir: &Path) {
    let long_backups = to_windows_long_path(backups_dir);
    let Ok(root_meta) = std::fs::symlink_metadata(&long_backups) else {
        return;
    };
    if is_reparse_point_or_symlink(&root_meta) || !root_meta.is_dir() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(&long_backups) else {
        return;
    };

    for entry in entries.flatten() {
        let name_os = entry.file_name();
        let name = name_os.to_string_lossy();
        if !name.to_ascii_lowercase().ends_with(".zip.part") {
            continue;
        }
        let entry_path = backups_dir.join(&name_os);
        let long_entry = to_windows_long_path(&entry_path);
        let Ok(meta) = std::fs::symlink_metadata(&long_entry) else {
            continue;
        };
        if is_reparse_point_or_symlink(&meta) || !meta.is_file() {
            continue;
        }
        if let Err(err) = std::fs::remove_file(&long_entry) {
            tracing::warn!(
                "Failed to sweep orphaned backup partial file '{}': {err}",
                entry_path.display()
            );
        }
    }
}
