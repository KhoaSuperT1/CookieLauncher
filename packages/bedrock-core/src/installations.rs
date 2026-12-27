use crate::error::{BedrockError, Result, is_io_locked_or_access_denied};
use crate::models::{BedrockInstallation, CreateInstallationInput, UpdateInstallationInput};
use crate::paths::{BedrockPaths, slugify_directory_name, validate_directory_name};
use chrono::Utc;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection, SqlitePool};
use std::collections::HashSet;
use uuid::Uuid;

const MAX_DIR_NAME_LEN: usize = 64;

pub async fn list_installations(pool: &SqlitePool) -> Result<Vec<BedrockInstallation>> {
    let rows = sqlx::query(
        "SELECT id, name, version_uuid, icon, directory_name, last_played_at, created_at, updated_at
         FROM bedrock_installations
         ORDER BY created_at ASC, name ASC",
    )
    .fetch_all(pool)
    .await?;

    rows.into_iter().map(row_to_installation).collect()
}

pub async fn create_installation(
    pool: &SqlitePool,
    paths: &BedrockPaths,
    input: CreateInstallationInput,
) -> Result<BedrockInstallation> {
    let name = normalize_required_field(&input.name, "Installation name")?;
    let version_uuid = normalize_required_field(&input.version_uuid, "Version UUID")?;
    let icon = normalize_optional_string(input.icon);

    let mut tx = pool.begin().await?;
    ensure_version_exists(&mut tx, &version_uuid).await?;

    let directory_name = match input.directory_name {
        Some(raw) => {
            validate_directory_name(&raw)?;
            let taken: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM bedrock_installations WHERE directory_name = ?",
            )
            .bind(&raw)
            .fetch_one(&mut *tx)
            .await?;
            if taken > 0 {
                return Err(BedrockError::AlreadyExists(format!(
                    "Directory name '{raw}' is already used by another installation"
                )));
            }
            raw
        }
        None => deduplicate_directory_name(&mut tx, paths, &name).await?,
    };

    let installations_root = paths.installations_dir();
    let target_dir = installations_root.join(&directory_name);
    if target_dir.parent() != Some(installations_root.as_path()) {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Resolved installation directory '{}' escapes installations root",
            target_dir.display()
        )));
    }

    let now = Utc::now().to_rfc3339();
    let installation = BedrockInstallation {
        id: Uuid::new_v4().to_string(),
        name,
        version_uuid,
        icon,
        directory_name,
        last_played_at: None,
        created_at: now.clone(),
        updated_at: now,
    };

    sqlx::query(
        "INSERT INTO bedrock_installations (
            id, name, version_uuid, icon, directory_name, last_played_at, created_at, updated_at
        ) VALUES (?, ?, ?, ?, ?, NULL, ?, ?)",
    )
    .bind(&installation.id)
    .bind(&installation.name)
    .bind(&installation.version_uuid)
    .bind(&installation.icon)
    .bind(&installation.directory_name)
    .bind(&installation.created_at)
    .bind(&installation.updated_at)
    .execute(&mut *tx)
    .await?;

    tokio::fs::create_dir_all(&installations_root)
        .await
        .map_err(|err| map_dir_io_error("installations root", err))?;
    tokio::fs::create_dir_all(&target_dir)
        .await
        .map_err(|err| map_dir_io_error(&installation.directory_name, err))?;

    tx.commit().await?;
    Ok(installation)
}

pub async fn update_installation(
    pool: &SqlitePool,
    input: UpdateInstallationInput,
) -> Result<BedrockInstallation> {
    let mut tx = pool.begin().await?;
    let mut current = fetch_installation(&mut tx, &input.id).await?;

    if let Some(name) = input.name {
        current.name = normalize_required_field(&name, "Installation name")?;
    }
    if let Some(version_uuid) = input.version_uuid {
        let trimmed = normalize_required_field(&version_uuid, "Version UUID")?;
        ensure_version_exists(&mut tx, &trimmed).await?;
        current.version_uuid = trimmed;
    }
    if let Some(icon) = input.icon {
        current.icon = normalize_optional_string(icon);
    }

    current.updated_at = Utc::now().to_rfc3339();

    sqlx::query(
        "UPDATE bedrock_installations
         SET name = ?, version_uuid = ?, icon = ?, updated_at = ?
         WHERE id = ?",
    )
    .bind(&current.name)
    .bind(&current.version_uuid)
    .bind(&current.icon)
    .bind(&current.updated_at)
    .bind(&current.id)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(current)
}

pub async fn delete_installation(
    pool: &SqlitePool,
    paths: &BedrockPaths,
    id: &str,
    delete_data: bool,
) -> Result<()> {
    let mut conn = pool.acquire().await?;
    let current = fetch_installation(&mut conn, id).await?;
    drop(conn);

    let encoded_id = serde_json::to_string(id).map_err(|err| {
        BedrockError::DbError(format!("Failed to encode installation ID '{id}': {err}"))
    })?;
    let matched_keys: Vec<String> = sqlx::query_scalar(
        "SELECT key FROM bedrock_settings
         WHERE key IN (
             'active_synced_uwp_installation_id',
             'active_synced_gdk_installation_id',
             'active_synced_preview_uwp_installation_id',
             'active_synced_preview_gdk_installation_id',
             'active_synced_installation_id'
         ) AND value = ?",
    )
    .bind(&encoded_id)
    .fetch_all(pool)
    .await?;

    if delete_data || !matched_keys.is_empty() {
        let running = tokio::task::spawn_blocking(crate::system::is_bedrock_running)
            .await
            .map_err(|err| {
                BedrockError::WinRtError(format!("Process check worker failed: {err}"))
            })?;
        if running {
            return Err(BedrockError::GameAlreadyRunning(
                "Close Minecraft Bedrock Edition before deleting this installation".to_string(),
            ));
        }
    }

    if !matched_keys.is_empty() && !delete_data {
        crate::mojang_data::flush_live_com_mojang_to_installation(
            pool,
            paths,
            &current,
            &matched_keys,
        )
        .await?;
    }

    let mut staged_dir: Option<(std::path::PathBuf, std::path::PathBuf)> = None;
    if delete_data {
        validate_directory_name(&current.directory_name)?;
        let installations_root = paths.installations_dir();
        let target_dir = installations_root.join(&current.directory_name);
        if target_dir.parent() != Some(installations_root.as_path()) {
            return Err(BedrockError::InvalidPathOrTraversal(format!(
                "Installation directory '{}' escapes installations root",
                target_dir.display()
            )));
        }

        match tokio::fs::symlink_metadata(&target_dir).await {
            Ok(metadata) => {
                if is_reparse_point_or_symlink(&metadata) {
                    return Err(BedrockError::InvalidPathOrTraversal(format!(
                        "Refusing to remove symlinked or reparse installation directory '{}'",
                        target_dir.display()
                    )));
                }
                if metadata.is_dir() {
                    let temp_name = format!(".deleting-{}", Uuid::new_v4());
                    let temp_path = installations_root.join(temp_name);
                    tokio::fs::rename(&target_dir, &temp_path)
                        .await
                        .map_err(|err| map_dir_io_error(&current.directory_name, err))?;
                    staged_dir = Some((target_dir, temp_path));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(map_dir_io_error(&current.directory_name, err));
            }
        }
    }

    let mut tx = pool.begin().await?;
    let db_result: Result<()> = async {
        let deleted = sqlx::query("DELETE FROM bedrock_installations WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        if deleted.rows_affected() == 0 {
            return Err(BedrockError::NotFound(format!(
                "Installation '{id}' was not found"
            )));
        }

        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "UPDATE bedrock_settings
             SET value = 'null', updated_at = ?
             WHERE key IN (
                 'default_installation_id',
                 'active_synced_uwp_installation_id',
                 'active_synced_gdk_installation_id',
                 'active_synced_preview_uwp_installation_id',
                 'active_synced_preview_gdk_installation_id',
                 'active_synced_installation_id'
             ) AND value = ?",
        )
        .bind(&now)
        .bind(&encoded_id)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(())
    }
    .await;

    if let Err(err) = db_result {
        if let Some((original_path, temp_path)) = staged_dir
            && let Err(restore_err) = tokio::fs::rename(&temp_path, &original_path).await
        {
            tracing::warn!(
                "Failed to roll back staged installation directory '{}': {restore_err}",
                temp_path.display()
            );
        }
        return Err(err);
    }

    if let Some((_, temp_path)) = staged_dir
        && let Err(err) = tokio::fs::remove_dir_all(&temp_path).await
    {
        tracing::warn!(
            "Installation row deleted but cleanup of staged directory '{}' failed: {err}",
            temp_path.display()
        );
    }

    Ok(())
}

pub(crate) fn is_reparse_point_or_symlink(metadata: &std::fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        (metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub(crate) async fn fetch_installation(
    conn: &mut SqliteConnection,
    id: &str,
) -> Result<BedrockInstallation> {
    let row = sqlx::query(
        "SELECT id, name, version_uuid, icon, directory_name, last_played_at, created_at, updated_at
         FROM bedrock_installations
         WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(|| {
        BedrockError::NotFound(format!("Installation '{id}' was not found"))
    })?;

    row_to_installation(row)
}

async fn ensure_version_exists(conn: &mut SqliteConnection, version_uuid: &str) -> Result<()> {
    let exists: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM bedrock_versions WHERE uuid = ?")
            .bind(version_uuid)
            .fetch_one(&mut *conn)
            .await?;

    if exists == 0 {
        return Err(BedrockError::NotFound(format!(
            "Bedrock version '{version_uuid}' does not exist"
        )));
    }

    Ok(())
}

async fn deduplicate_directory_name(
    conn: &mut SqliteConnection,
    paths: &BedrockPaths,
    name: &str,
) -> Result<String> {
    let existing_rows = sqlx::query_scalar::<_, String>(
        "SELECT directory_name FROM bedrock_installations",
    )
    .fetch_all(&mut *conn)
    .await?;

    let existing: HashSet<String> = existing_rows
        .into_iter()
        .map(|entry| entry.to_ascii_lowercase())
        .collect();

    let base = slugify_directory_name(name);
    let installations_root = paths.installations_dir();

    for index in 1_u32..=10_000 {
        let candidate = if index == 1 {
            base.clone()
        } else {
            let suffix = format!("-{index}");
            let max_prefix = MAX_DIR_NAME_LEN.saturating_sub(suffix.len());
            let prefix = base
                .get(..max_prefix.min(base.len()))
                .unwrap_or(&base)
                .trim_end_matches(['-', '_']);
            let prefix = if prefix.is_empty() {
                "installation"
            } else {
                prefix
            };
            format!("{prefix}{suffix}")
        };

        if existing.contains(&candidate.to_ascii_lowercase()) {
            continue;
        }
        if tokio::fs::symlink_metadata(installations_root.join(&candidate))
            .await
            .is_ok()
        {
            continue;
        }
        validate_directory_name(&candidate)?;
        return Ok(candidate);
    }

    Err(BedrockError::InvalidPathOrTraversal(
        "Unable to allocate a unique installation directory name".to_string(),
    ))
}

fn row_to_installation(row: SqliteRow) -> Result<BedrockInstallation> {
    Ok(BedrockInstallation {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        version_uuid: row.try_get("version_uuid")?,
        icon: row.try_get("icon")?,
        directory_name: row.try_get("directory_name")?,
        last_played_at: row.try_get("last_played_at")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn normalize_required_field(raw: &str, label: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "{label} cannot be empty"
        )));
    }
    Ok(trimmed.to_string())
}

fn normalize_optional_string(value: Option<String>) -> Option<String> {
    value.and_then(|raw| {
        let trimmed = raw.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    })
}

fn map_dir_io_error(label: &str, err: std::io::Error) -> BedrockError {
    if is_io_locked_or_access_denied(&err) {
        BedrockError::IoLocked(format!("Directory '{label}' is locked: {err}"))
    } else {
        BedrockError::InvalidPathOrTraversal(format!(
            "Failed to access installation directory '{label}': {err}"
        ))
    }
}
