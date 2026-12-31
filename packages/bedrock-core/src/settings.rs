use crate::error::{BedrockError, Result};
use crate::models::{
    BedrockSettings, BedrockSettingsPatch, MAX_CONCURRENT_DOWNLOADS,
    MAX_DOWNLOAD_BUFFER_BYTES, MAX_KEEP_BACKUPS_LIMIT, MIN_CONCURRENT_DOWNLOADS,
    MIN_DOWNLOAD_BUFFER_BYTES, MIN_KEEP_BACKUPS_LIMIT,
};
use crate::paths::validate_custom_dir_path;
use chrono::Utc;
use serde::de::DeserializeOwned;
use serde::Serialize;
use sqlx::{Row, SqliteConnection, SqlitePool};

const KEY_AUTO_BACKUP_BEFORE_SWITCH: &str = "auto_backup_before_switch";
const KEY_HIDE_ON_LAUNCH: &str = "hide_on_launch";
const KEY_KEEP_BACKUPS_LIMIT: &str = "keep_backups_limit";
const KEY_MAX_CONCURRENT_DOWNLOADS: &str = "max_concurrent_downloads";
const KEY_DOWNLOAD_BUFFER_BYTES: &str = "download_buffer_bytes";
const KEY_KEEP_DOWNLOADED_PACKAGES: &str = "keep_downloaded_packages";
const KEY_CUSTOM_VERSIONS_DIR: &str = "custom_versions_dir";
const KEY_CUSTOM_BACKUPS_DIR: &str = "custom_backups_dir";
const KEY_DEFAULT_INSTALLATION_ID: &str = "default_installation_id";

pub async fn get_settings(pool: &SqlitePool) -> Result<BedrockSettings> {
    let mut conn = pool.acquire().await?;
    load_settings(&mut conn).await
}

pub async fn update_settings(
    pool: &SqlitePool,
    patch: BedrockSettingsPatch,
) -> Result<BedrockSettings> {
    let mut tx = pool.begin().await?;
    let mut current = load_settings(&mut tx).await?;

    if let Some(value) = patch.auto_backup_before_switch {
        current.auto_backup_before_switch = value;
    }
    if let Some(value) = patch.hide_on_launch {
        current.hide_on_launch = value;
    }
    if let Some(value) = patch.keep_backups_limit {
        current.keep_backups_limit = value.clamp(MIN_KEEP_BACKUPS_LIMIT, MAX_KEEP_BACKUPS_LIMIT);
    }
    if let Some(value) = patch.max_concurrent_downloads {
        current.max_concurrent_downloads =
            value.clamp(MIN_CONCURRENT_DOWNLOADS, MAX_CONCURRENT_DOWNLOADS);
    }
    if let Some(value) = patch.download_buffer_bytes {
        current.download_buffer_bytes =
            value.clamp(MIN_DOWNLOAD_BUFFER_BYTES, MAX_DOWNLOAD_BUFFER_BYTES);
    }
    if let Some(value) = patch.keep_downloaded_packages {
        current.keep_downloaded_packages = value;
    }
    if let Some(value) = patch.custom_versions_dir {
        current.custom_versions_dir =
            normalize_custom_dir_path(value, "Custom versions directory")?;
    }
    if let Some(value) = patch.custom_backups_dir {
        current.custom_backups_dir =
            normalize_custom_dir_path(value, "Custom backups directory")?;
    }
    if let Some(value) = patch.default_installation_id {
        let normalized = normalize_optional_string(value);
        if let Some(ref installation_id) = normalized {
            let exists: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM bedrock_installations WHERE id = ?")
                    .bind(installation_id)
                    .fetch_one(&mut *tx)
                    .await?;
            if exists == 0 {
                return Err(BedrockError::NotFound(format!(
                    "Default installation '{installation_id}' does not exist"
                )));
            }
        }
        current.default_installation_id = normalized;
    }

    let now = Utc::now().to_rfc3339();
    upsert_setting(
        &mut tx,
        KEY_AUTO_BACKUP_BEFORE_SWITCH,
        &current.auto_backup_before_switch,
        &now,
    )
    .await?;
    upsert_setting(&mut tx, KEY_HIDE_ON_LAUNCH, &current.hide_on_launch, &now).await?;
    upsert_setting(
        &mut tx,
        KEY_KEEP_BACKUPS_LIMIT,
        &current.keep_backups_limit,
        &now,
    )
    .await?;
    upsert_setting(
        &mut tx,
        KEY_MAX_CONCURRENT_DOWNLOADS,
        &current.max_concurrent_downloads,
        &now,
    )
    .await?;
    upsert_setting(
        &mut tx,
        KEY_DOWNLOAD_BUFFER_BYTES,
        &current.download_buffer_bytes,
        &now,
    )
    .await?;
    upsert_setting(
        &mut tx,
        KEY_KEEP_DOWNLOADED_PACKAGES,
        &current.keep_downloaded_packages,
        &now,
    )
    .await?;
    upsert_setting(
        &mut tx,
        KEY_CUSTOM_VERSIONS_DIR,
        &current.custom_versions_dir,
        &now,
    )
    .await?;
    upsert_setting(
        &mut tx,
        KEY_CUSTOM_BACKUPS_DIR,
        &current.custom_backups_dir,
        &now,
    )
    .await?;
    upsert_setting(
        &mut tx,
        KEY_DEFAULT_INSTALLATION_ID,
        &current.default_installation_id,
        &now,
    )
    .await?;

    tx.commit().await?;
    Ok(current)
}

async fn load_settings(conn: &mut SqliteConnection) -> Result<BedrockSettings> {
    let rows = sqlx::query("SELECT key, value FROM bedrock_settings")
        .fetch_all(&mut *conn)
        .await?;

    let mut settings = BedrockSettings::default();
    for row in rows {
        let key: String = row.try_get("key")?;
        let raw_value: String = row.try_get("value")?;

        match key.as_str() {
            KEY_AUTO_BACKUP_BEFORE_SWITCH => {
                settings.auto_backup_before_switch = parse_setting(&key, &raw_value)?;
            }
            KEY_HIDE_ON_LAUNCH => {
                settings.hide_on_launch = parse_setting(&key, &raw_value)?;
            }
            KEY_KEEP_BACKUPS_LIMIT => {
                let parsed: u32 = parse_setting(&key, &raw_value)?;
                settings.keep_backups_limit =
                    parsed.clamp(MIN_KEEP_BACKUPS_LIMIT, MAX_KEEP_BACKUPS_LIMIT);
            }
            KEY_MAX_CONCURRENT_DOWNLOADS => {
                let parsed: u32 = parse_setting(&key, &raw_value)?;
                settings.max_concurrent_downloads =
                    parsed.clamp(MIN_CONCURRENT_DOWNLOADS, MAX_CONCURRENT_DOWNLOADS);
            }
            KEY_DOWNLOAD_BUFFER_BYTES => {
                let parsed: u32 = parse_setting(&key, &raw_value)?;
                settings.download_buffer_bytes =
                    parsed.clamp(MIN_DOWNLOAD_BUFFER_BYTES, MAX_DOWNLOAD_BUFFER_BYTES);
            }
            KEY_KEEP_DOWNLOADED_PACKAGES => {
                settings.keep_downloaded_packages = parse_setting(&key, &raw_value)?;
            }
            KEY_CUSTOM_VERSIONS_DIR => {
                settings.custom_versions_dir = parse_setting(&key, &raw_value)?;
            }
            KEY_CUSTOM_BACKUPS_DIR => {
                settings.custom_backups_dir = parse_setting(&key, &raw_value)?;
            }
            KEY_DEFAULT_INSTALLATION_ID => {
                settings.default_installation_id = parse_setting(&key, &raw_value)?;
            }
            _ => {}
        }
    }

    Ok(settings)
}

fn parse_setting<T: DeserializeOwned>(key: &str, raw_value: &str) -> Result<T> {
    serde_json::from_str(raw_value).map_err(|err| {
        BedrockError::DbError(format!("Failed to decode setting '{key}': {err}"))
    })
}

async fn upsert_setting<T: Serialize>(
    conn: &mut SqliteConnection,
    key: &str,
    value: &T,
    updated_at: &str,
) -> Result<()> {
    let encoded = serde_json::to_string(value).map_err(|err| {
        BedrockError::DbError(format!("Failed to encode setting '{key}': {err}"))
    })?;

    sqlx::query(
        "INSERT INTO bedrock_settings (key, value, updated_at)
         VALUES (?, ?, ?)
         ON CONFLICT(key) DO UPDATE SET
            value = excluded.value,
            updated_at = excluded.updated_at",
    )
    .bind(key)
    .bind(encoded)
    .bind(updated_at)
    .execute(&mut *conn)
    .await?;

    Ok(())
}

fn normalize_optional_string(value: Option<String>) -> Option<String> {
    value.and_then(|raw| {
        let trimmed = raw.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    })
}

fn normalize_custom_dir_path(value: Option<String>, label: &str) -> Result<Option<String>> {
    let Some(trimmed) = normalize_optional_string(value) else {
        return Ok(None);
    };

    validate_custom_dir_path(&trimmed, label)?;
    Ok(Some(trimmed))
}
