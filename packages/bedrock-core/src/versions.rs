use crate::db::LATEST_RELEASE_UUID;
use crate::downloader::{BedrockTaskManager, resolve_versions_root};
use crate::error::{BedrockError, Result, is_io_locked_or_access_denied};
use crate::installations::is_reparse_point_or_symlink;
use crate::models::{
    BedrockChannel, BedrockPackageFormat, BedrockSettings, BedrockVersion, BedrockVersionStatus,
};
use crate::paths::{
    BedrockPaths, to_windows_long_path, validate_directory_name, validate_no_parent_traversal,
};
use crate::wu_soap::validate_update_id;
use chrono::Utc;
use serde::de::{IgnoredAny, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};
use std::cmp::Reverse;
use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;

pub const VERSION_DB_URLS: &[&str] = &[
    "https://raw.githubusercontent.com/ddf8196/mc-w10-versiondb-auto-update/master/versions.json.min",
    "https://raw.githubusercontent.com/MCMrARM/mc-w10-versiondb/master/versions.json.min",
];
const MAX_MANIFEST_BYTES: usize = 8 * 1024 * 1024;
const MANIFEST_TIMEOUT_SECS: u64 = 30;
const RELEASE_VERSION_TYPE: u64 = 0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedVersionEntry {
    pub uuid: String,
    pub version_name: String,
    pub update_id: String,
    pub revision_number: i64,
    pub package_format: BedrockPackageFormat,
}

struct MaybeStr(Option<String>);

impl<'de> Deserialize<'de> for MaybeStr {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct MaybeStrVisitor;

        impl<'de> Visitor<'de> for MaybeStrVisitor {
            type Value = MaybeStr;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a string or ignored JSON value")
            }

            fn visit_str<E>(self, value: &str) -> std::result::Result<Self::Value, E> {
                Ok(MaybeStr(Some(value.to_string())))
            }

            fn visit_string<E>(self, value: String) -> std::result::Result<Self::Value, E> {
                Ok(MaybeStr(Some(value)))
            }

            fn visit_bool<E>(self, _value: bool) -> std::result::Result<Self::Value, E> {
                Ok(MaybeStr(None))
            }

            fn visit_i64<E>(self, _value: i64) -> std::result::Result<Self::Value, E> {
                Ok(MaybeStr(None))
            }

            fn visit_u64<E>(self, _value: u64) -> std::result::Result<Self::Value, E> {
                Ok(MaybeStr(None))
            }

            fn visit_f64<E>(self, _value: f64) -> std::result::Result<Self::Value, E> {
                Ok(MaybeStr(None))
            }

            fn visit_unit<E>(self) -> std::result::Result<Self::Value, E> {
                Ok(MaybeStr(None))
            }

            fn visit_none<E>(self) -> std::result::Result<Self::Value, E> {
                Ok(MaybeStr(None))
            }

            fn visit_seq<A>(self, mut seq: A) -> std::result::Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(MaybeStr(None))
            }

            fn visit_map<A>(self, mut map: A) -> std::result::Result<Self::Value, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(MaybeStr(None))
            }
        }

        deserializer.deserialize_any(MaybeStrVisitor)
    }
}

struct MaybeU64(Option<u64>);

impl<'de> Deserialize<'de> for MaybeU64 {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct MaybeU64Visitor;

        impl<'de> Visitor<'de> for MaybeU64Visitor {
            type Value = MaybeU64;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("an unsigned integer or ignored JSON value")
            }

            fn visit_u64<E>(self, value: u64) -> std::result::Result<Self::Value, E> {
                Ok(MaybeU64(Some(value)))
            }

            fn visit_i64<E>(self, value: i64) -> std::result::Result<Self::Value, E> {
                Ok(MaybeU64(u64::try_from(value).ok()))
            }

            fn visit_f64<E>(self, _value: f64) -> std::result::Result<Self::Value, E> {
                Ok(MaybeU64(None))
            }

            fn visit_bool<E>(self, _value: bool) -> std::result::Result<Self::Value, E> {
                Ok(MaybeU64(None))
            }

            fn visit_str<E>(self, _value: &str) -> std::result::Result<Self::Value, E> {
                Ok(MaybeU64(None))
            }

            fn visit_unit<E>(self) -> std::result::Result<Self::Value, E> {
                Ok(MaybeU64(None))
            }

            fn visit_none<E>(self) -> std::result::Result<Self::Value, E> {
                Ok(MaybeU64(None))
            }

            fn visit_seq<A>(self, mut seq: A) -> std::result::Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(MaybeU64(None))
            }

            fn visit_map<A>(self, mut map: A) -> std::result::Result<Self::Value, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(MaybeU64(None))
            }
        }

        deserializer.deserialize_any(MaybeU64Visitor)
    }
}

struct RawVersionTuple {
    version_name: String,
    update_id: String,
    version_type: u64,
}

struct MaybeVersionTuple(Option<RawVersionTuple>);

impl<'de> Deserialize<'de> for MaybeVersionTuple {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct TupleVisitor;

        impl<'de> Visitor<'de> for TupleVisitor {
            type Value = MaybeVersionTuple;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a VersionDB tuple array or ignored value")
            }

            fn visit_seq<A>(self, mut seq: A) -> std::result::Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let first = seq.next_element::<MaybeStr>()?.and_then(|v| v.0);
                let second = seq.next_element::<MaybeStr>()?.and_then(|v| v.0);
                let third = seq.next_element::<MaybeU64>()?.and_then(|v| v.0);
                while seq.next_element::<IgnoredAny>()?.is_some() {}

                let (Some(version_name), Some(update_id), Some(version_type)) =
                    (first, second, third)
                else {
                    return Ok(MaybeVersionTuple(None));
                };

                Ok(MaybeVersionTuple(Some(RawVersionTuple {
                    version_name,
                    update_id,
                    version_type,
                })))
            }

            fn visit_bool<E>(self, _value: bool) -> std::result::Result<Self::Value, E> {
                Ok(MaybeVersionTuple(None))
            }

            fn visit_i64<E>(self, _value: i64) -> std::result::Result<Self::Value, E> {
                Ok(MaybeVersionTuple(None))
            }

            fn visit_u64<E>(self, _value: u64) -> std::result::Result<Self::Value, E> {
                Ok(MaybeVersionTuple(None))
            }

            fn visit_f64<E>(self, _value: f64) -> std::result::Result<Self::Value, E> {
                Ok(MaybeVersionTuple(None))
            }

            fn visit_str<E>(self, _value: &str) -> std::result::Result<Self::Value, E> {
                Ok(MaybeVersionTuple(None))
            }

            fn visit_unit<E>(self) -> std::result::Result<Self::Value, E> {
                Ok(MaybeVersionTuple(None))
            }

            fn visit_none<E>(self) -> std::result::Result<Self::Value, E> {
                Ok(MaybeVersionTuple(None))
            }

            fn visit_map<A>(self, mut map: A) -> std::result::Result<Self::Value, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(MaybeVersionTuple(None))
            }
        }

        deserializer.deserialize_any(TupleVisitor)
    }
}

struct VersionDbManifest(Vec<ParsedVersionEntry>);

impl<'de> Deserialize<'de> for VersionDbManifest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct ManifestVisitor;

        impl<'de> Visitor<'de> for ManifestVisitor {
            type Value = VersionDbManifest;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a VersionDB JSON array")
            }

            fn visit_seq<A>(self, mut seq: A) -> std::result::Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let mut seen_uuids = HashSet::new();
                let mut entries = Vec::new();

                while let Some(item) = seq.next_element::<MaybeVersionTuple>()? {
                    let Some(raw) = item.0 else {
                        continue;
                    };
                    if raw.version_type != RELEASE_VERSION_TYPE {
                        continue;
                    }
                    let version_name = raw.version_name.trim();
                    if version_name.is_empty()
                        || version_name.eq_ignore_ascii_case(LATEST_RELEASE_UUID)
                    {
                        continue;
                    }
                    let Ok(update_id) = validate_update_id(&raw.update_id) else {
                        continue;
                    };
                    let uuid = update_id.to_ascii_lowercase();
                    if uuid == LATEST_RELEASE_UUID || !seen_uuids.insert(uuid.clone()) {
                        continue;
                    }
                    let package_format =
                        crate::gdk_backend::classify_package_format(version_name, None);
                    entries.push(ParsedVersionEntry {
                        uuid,
                        version_name: version_name.to_string(),
                        update_id,
                        revision_number: 1,
                        package_format,
                    });
                }

                Ok(VersionDbManifest(entries))
            }
        }

        deserializer.deserialize_seq(ManifestVisitor)
    }
}

pub fn parse_version_db_json(raw: &str) -> Result<Vec<ParsedVersionEntry>> {
    let manifest: VersionDbManifest = serde_json::from_str(raw).map_err(|err| {
        BedrockError::NetworkError(format!("Failed to parse VersionDB JSON manifest: {err}"))
    })?;
    Ok(manifest.0)
}

pub fn parse_version_sort_key(version_name: &str) -> Vec<u32> {
    version_name
        .split('.')
        .enumerate()
        .filter_map(|(idx, segment)| {
            let trimmed = segment.trim();
            let normalized = if idx == 0 {
                trimmed
                    .strip_prefix('v')
                    .or_else(|| trimmed.strip_prefix('V'))
                    .unwrap_or(trimmed)
            } else {
                trimmed
            };
            let digits: String = normalized
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            (!digits.is_empty()).then(|| digits.parse::<u32>().unwrap_or(u32::MAX))
        })
        .collect()
}

pub async fn refresh_version_catalog(
    pool: &SqlitePool,
    client: &reqwest::Client,
) -> Result<Vec<BedrockVersion>> {
    let mut errors = Vec::new();

    for url in VERSION_DB_URLS {
        let fetch_result = async {
            let response = client
                .get(*url)
                .timeout(Duration::from_secs(MANIFEST_TIMEOUT_SECS))
                .send()
                .await
                .map_err(|err| BedrockError::NetworkError(format!("{url}: {err}")))?;
            let status = response.status();
            if !status.is_success() {
                return Err(BedrockError::NetworkError(format!("{url}: HTTP {status}")));
            }
            let body =
                crate::downloader::read_response_text_limited(response, MAX_MANIFEST_BYTES).await?;
            let parsed = parse_version_db_json(&body)?;
            if parsed.is_empty() {
                return Err(BedrockError::NetworkError(format!(
                    "{url}: manifest contained zero valid Release entries"
                )));
            }
            Ok(parsed)
        }
        .await;

        match fetch_result {
            Ok(entries) => {
                upsert_version_entries(pool, &entries).await?;
                return list_versions(pool, None, None).await;
            }
            Err(err) => {
                tracing::warn!("VersionDB refresh attempt failed: {err}");
                errors.push(err.to_string());
            }
        }
    }

    Err(BedrockError::NetworkError(format!(
        "Failed to refresh Bedrock Release catalog from all sources: {}",
        errors.join("; ")
    )))
}

pub(crate) async fn upsert_version_entries(
    pool: &SqlitePool,
    entries: &[ParsedVersionEntry],
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    let mut tx = pool.begin().await?;

    for entry in entries {
        if entry.uuid == LATEST_RELEASE_UUID {
            continue;
        }
        sqlx::query(
            "INSERT INTO bedrock_versions (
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
                updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, NULL, NULL, NULL, ?)
            ON CONFLICT(uuid) DO UPDATE SET
                version_name = excluded.version_name,
                update_id = excluded.update_id,
                revision_number = excluded.revision_number,
                package_format = CASE
                    WHEN bedrock_versions.package_format = 'gdk_msixvc' THEN 'gdk_msixvc'
                    ELSE excluded.package_format
                END,
                updated_at = excluded.updated_at",
        )
        .bind(&entry.uuid)
        .bind(&entry.version_name)
        .bind(&entry.update_id)
        .bind(entry.revision_number)
        .bind(BedrockChannel::Release.as_str())
        .bind(entry.package_format.as_str())
        .bind(BedrockVersionStatus::Remote.as_str())
        .bind(&now)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;
    Ok(())
}

pub async fn list_versions(
    pool: &SqlitePool,
    query: Option<String>,
    installed_only: Option<bool>,
) -> Result<Vec<BedrockVersion>> {
    let rows = sqlx::query(
        "SELECT uuid, version_name, update_id, revision_number, channel, package_format,
                status, install_dir, package_size_bytes, installed_at, updated_at
         FROM bedrock_versions
         WHERE channel = ?",
    )
    .bind(BedrockChannel::Release.as_str())
    .fetch_all(pool)
    .await?;

    let installed_filter = installed_only.unwrap_or(false);
    let needle = query
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_ascii_lowercase);

    let mut versions = Vec::with_capacity(rows.len());
    for row in rows {
        let version = row_to_version(row)?;
        if installed_filter && version.status != BedrockVersionStatus::Installed {
            continue;
        }
        if let Some(ref q) = needle {
            let matches_name = version.version_name.to_ascii_lowercase().contains(q);
            let matches_uuid = version.uuid.to_ascii_lowercase().contains(q);
            if !matches_name && !matches_uuid {
                continue;
            }
        }
        versions.push(version);
    }

    sort_versions(&mut versions);
    Ok(versions)
}

pub async fn fetch_version(pool: &SqlitePool, uuid: &str) -> Result<BedrockVersion> {
    let trimmed = uuid.trim();
    let row = sqlx::query(
        "SELECT uuid, version_name, update_id, revision_number, channel, package_format,
                status, install_dir, package_size_bytes, installed_at, updated_at
         FROM bedrock_versions
         WHERE uuid = ? AND channel = ?",
    )
    .bind(trimmed)
    .bind(BedrockChannel::Release.as_str())
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| {
        BedrockError::NotFound(format!("Bedrock version '{trimmed}' was not found"))
    })?;

    row_to_version(row)
}

pub async fn reconcile_interrupted_versions(pool: &SqlitePool) -> Result<()> {
    let rows = sqlx::query(
        "SELECT uuid, install_dir FROM bedrock_versions WHERE status IN (?, ?)",
    )
    .bind(BedrockVersionStatus::Downloading.as_str())
    .bind(BedrockVersionStatus::Extracting.as_str())
    .fetch_all(pool)
    .await?;

    if rows.is_empty() {
        return Ok(());
    }

    let now = Utc::now().to_rfc3339();
    let mut tx = pool.begin().await?;
    for row in rows {
        let uuid: String = row.try_get("uuid")?;
        let install_dir: Option<String> = row.try_get("install_dir")?;
        let next_status = if install_dir.as_deref().is_some_and(has_valid_installed_manifest) {
            BedrockVersionStatus::Installed
        } else {
            BedrockVersionStatus::Failed
        };
        sqlx::query("UPDATE bedrock_versions SET status = ?, updated_at = ? WHERE uuid = ?")
            .bind(next_status.as_str())
            .bind(&now)
            .bind(&uuid)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

fn has_valid_installed_manifest(install_dir_str: &str) -> bool {
    if validate_no_parent_traversal(install_dir_str).is_err() {
        return false;
    }
    let dir = Path::new(install_dir_str);
    let long_dir = to_windows_long_path(dir);
    let Ok(dir_meta) = std::fs::symlink_metadata(&long_dir) else {
        return false;
    };
    if is_reparse_point_or_symlink(&dir_meta) || !dir_meta.is_dir() {
        return false;
    }
    let manifest_path = dir.join("AppxManifest.xml");
    let long_manifest = to_windows_long_path(&manifest_path);
    std::fs::symlink_metadata(&long_manifest)
        .is_ok_and(|meta| !is_reparse_point_or_symlink(&meta) && meta.is_file())
}

fn has_package_manifest_marker(dir: &Path) -> bool {
    ["AppxManifest.xml", "MicrosoftGame.config"].iter().any(|marker| {
        let path = dir.join(marker);
        let long_path = to_windows_long_path(&path);
        std::fs::symlink_metadata(&long_path)
            .is_ok_and(|meta| !is_reparse_point_or_symlink(&meta) && meta.is_file())
    })
}

pub async fn resolve_concrete_version(pool: &SqlitePool, uuid: &str) -> Result<BedrockVersion> {
    let version = fetch_version(pool, uuid).await?;
    if version.uuid != LATEST_RELEASE_UUID {
        return Ok(version);
    }

    let rows = sqlx::query(
        "SELECT uuid, version_name, update_id, revision_number, channel, package_format,
                status, install_dir, package_size_bytes, installed_at, updated_at
         FROM bedrock_versions
         WHERE channel = ? AND uuid != ?",
    )
    .bind(BedrockChannel::Release.as_str())
    .bind(LATEST_RELEASE_UUID)
    .fetch_all(pool)
    .await?;

    let mut concrete: Vec<BedrockVersion> = rows
        .into_iter()
        .map(row_to_version)
        .collect::<Result<_>>()?;
    sort_versions(&mut concrete);

    concrete.into_iter().next().ok_or_else(|| {
        BedrockError::NetworkError(
            "Version catalog is empty. Refresh the Release catalog before downloading Latest Release."
                .to_string(),
        )
    })
}

pub async fn remove_version_files(
    pool: &SqlitePool,
    paths: &BedrockPaths,
    settings: &BedrockSettings,
    active_tasks: &BedrockTaskManager,
    uuid: &str,
) -> Result<()> {
    let trimmed = uuid.trim();
    if trimmed == LATEST_RELEASE_UUID {
        return Err(BedrockError::InvalidPathOrTraversal(
            "Cannot remove files for the 'latest-release' sentinel entry".to_string(),
        ));
    }
    validate_directory_name(trimmed)?;

    let _reservation = active_tasks.reserve_version(trimmed, "remove")?;
    let version = fetch_version(pool, trimmed).await?;
    let versions_root = resolve_versions_root(paths, settings)?;

    let referenced_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM bedrock_installations WHERE version_uuid = ?")
            .bind(trimmed)
            .fetch_one(pool)
            .await?;
    if referenced_count > 0 {
        return Err(BedrockError::UwpPackageConflict(format!(
            "Version '{}' is still referenced by {referenced_count} installation(s)",
            version.version_name
        )));
    }

    if crate::system::is_bedrock_running() {
        return Err(BedrockError::GameAlreadyRunning(
            "Close Minecraft Bedrock Edition before removing version files".to_string(),
        ));
    }

    if version.status == BedrockVersionStatus::Installed
        && let Some(ref install_dir_str) = version.install_dir
    {
        #[cfg(windows)]
        {
            let target_norm = normalize_path_for_compare(Path::new(install_dir_str));
            let pkgs = tokio::task::spawn_blocking(
                crate::uwp_backend::UwpAppxBackend::query_installed_packages,
            )
            .await
            .map_err(|err| {
                BedrockError::WinRtError(format!("Package query worker failed: {err}"))
            })??;
            if pkgs.iter().any(|pkg| {
                pkg.is_development_mode
                    && pkg
                        .installed_location
                        .as_deref()
                        .is_some_and(|loc| normalize_path_for_compare(Path::new(loc)) == target_norm)
            }) {
                return Err(BedrockError::UwpPackageConflict(format!(
                    "Version '{}' is currently registered in Windows",
                    version.version_name
                )));
            }
        }
    }

    let mut staged_dir: Option<(PathBuf, PathBuf)> = None;
    if let Some(ref install_dir_str) = version.install_dir {
        validate_no_parent_traversal(install_dir_str)?;
        let target_dir = PathBuf::from(install_dir_str);

        let name_matches = target_dir
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                #[cfg(windows)]
                {
                    name.eq_ignore_ascii_case(trimmed)
                }
                #[cfg(not(windows))]
                {
                    name == trimmed
                }
            });
        if !name_matches {
            return Err(BedrockError::InvalidPathOrTraversal(format!(
                "Installed version directory '{}' does not match version UUID '{trimmed}'",
                target_dir.display()
            )));
        }

        let default_versions_dir = paths.versions_dir();
        let target_parent = target_dir.parent().ok_or_else(|| {
            BedrockError::InvalidPathOrTraversal(format!(
                "Installed version directory '{}' has no parent directory",
                target_dir.display()
            ))
        })?;

        let in_known_root = is_strict_child_of(&target_dir, &versions_root)
            || is_strict_child_of(&target_dir, &default_versions_dir);
        let has_manifest = has_package_manifest_marker(&target_dir);
        if !in_known_root && !has_manifest {
            return Err(BedrockError::InvalidPathOrTraversal(format!(
                "Installed version directory '{}' is outside active versions root '{}'",
                target_dir.display(),
                versions_root.display()
            )));
        }

        match tokio::fs::symlink_metadata(to_windows_long_path(target_parent)).await {
            Ok(root_meta) => {
                if is_reparse_point_or_symlink(&root_meta) || !root_meta.is_dir() {
                    return Err(BedrockError::InvalidPathOrTraversal(format!(
                        "Refusing to delete inside symlinked or reparse versions root '{}'",
                        target_parent.display()
                    )));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(map_version_io_error(target_parent, err)),
        }

        match tokio::fs::symlink_metadata(to_windows_long_path(&target_dir)).await {
            Ok(metadata) => {
                if is_reparse_point_or_symlink(&metadata) {
                    return Err(BedrockError::InvalidPathOrTraversal(format!(
                        "Refusing to remove symlinked or reparse version directory '{}'",
                        target_dir.display()
                    )));
                }
                if metadata.is_dir() {
                    let temp_path =
                        target_parent.join(format!(".deleting-{trimmed}-{}", Uuid::new_v4()));
                    tokio::fs::rename(
                        to_windows_long_path(&target_dir),
                        to_windows_long_path(&temp_path),
                    )
                    .await
                    .map_err(|err| map_version_io_error(&target_dir, err))?;
                    staged_dir = Some((target_dir, temp_path));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(map_version_io_error(&target_dir, err)),
        }
    }

    let now = Utc::now().to_rfc3339();
    let db_result: Result<()> = async {
        let mut tx = pool.begin().await?;
        sqlx::query(
            "UPDATE bedrock_versions
             SET status = ?,
                 install_dir = NULL,
                 package_size_bytes = NULL,
                 installed_at = NULL,
                 updated_at = ?
             WHERE uuid = ?",
        )
        .bind(BedrockVersionStatus::Remote.as_str())
        .bind(&now)
        .bind(trimmed)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }
    .await;

    if let Err(err) = db_result {
        if let Some((original_path, temp_path)) = staged_dir
            && let Err(restore_err) = tokio::fs::rename(
                to_windows_long_path(&temp_path),
                to_windows_long_path(&original_path),
            )
            .await
        {
            tracing::warn!(
                "Failed to roll back staged version directory '{}': {restore_err}",
                temp_path.display()
            );
        }
        return Err(err);
    }

    if let Some((_, temp_path)) = staged_dir
        && let Err(err) = tokio::fs::remove_dir_all(to_windows_long_path(&temp_path)).await
    {
        tracing::warn!(
            "Version record reset but cleanup of staged directory '{}' failed: {err}",
            temp_path.display()
        );
    }

    if !settings.keep_downloaded_packages {
        remove_cached_package(paths, trimmed).await;
    }
    Ok(())
}

async fn remove_cached_package(paths: &BedrockPaths, uuid: &str) {
    let downloads_dir = paths.downloads_dir();
    let cached_path = downloads_dir.join(format!("{uuid}.appx"));
    if !is_strict_child_of(&cached_path, &downloads_dir) {
        return;
    }

    match tokio::fs::symlink_metadata(&cached_path).await {
        Ok(meta) => {
            if is_reparse_point_or_symlink(&meta) || !meta.is_file() {
                tracing::warn!(
                    "Skipping removal of unexpected cached package entry '{}'",
                    cached_path.display()
                );
                return;
            }
            if let Err(err) = tokio::fs::remove_file(&cached_path).await {
                tracing::warn!(
                    "Failed to remove cached package '{}': {err}",
                    cached_path.display()
                );
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            tracing::warn!(
                "Failed to inspect cached package '{}': {err}",
                cached_path.display()
            );
        }
    }
}

fn sort_versions(versions: &mut [BedrockVersion]) {
    versions.sort_by_cached_key(|version| {
        (
            version.uuid != LATEST_RELEASE_UUID,
            Reverse(parse_version_sort_key(&version.version_name)),
            Reverse(version.version_name.clone()),
            version.uuid.clone(),
        )
    });
}

fn row_to_version(row: SqliteRow) -> Result<BedrockVersion> {
    let channel: String = row.try_get("channel")?;
    let package_format: String = row.try_get("package_format")?;
    let status: String = row.try_get("status")?;

    Ok(BedrockVersion {
        uuid: row.try_get("uuid")?,
        version_name: row.try_get("version_name")?,
        update_id: row.try_get("update_id")?,
        revision_number: row.try_get("revision_number")?,
        channel: BedrockChannel::from_db_str(&channel)?,
        package_format: BedrockPackageFormat::from_db_str(&package_format)?,
        status: BedrockVersionStatus::from_db_str(&status)?,
        install_dir: row.try_get("install_dir")?,
        package_size_bytes: row.try_get("package_size_bytes")?,
        installed_at: row.try_get("installed_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

pub(crate) fn is_strict_child_of(candidate: &Path, root: &Path) -> bool {
    let Some(parent) = candidate.parent() else {
        return false;
    };
    normalize_path_for_compare(parent) == normalize_path_for_compare(root)
}

pub(crate) fn normalize_path_for_compare(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = if let Some(unc) = raw.strip_prefix("\\\\?\\UNC\\") {
        format!("\\\\{unc}")
    } else if let Some(value) = raw.strip_prefix("\\\\?\\") {
        value.to_string()
    } else {
        raw.into_owned()
    };

    #[cfg(windows)]
    {
        let normalized = stripped.replace('/', "\\").to_lowercase();
        let trimmed = normalized.trim_end_matches('\\');
        if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
            format!("{trimmed}\\")
        } else {
            trimmed.to_string()
        }
    }
    #[cfg(not(windows))]
    {
        let trimmed = stripped.trim_end_matches('/');
        if trimmed.is_empty() && stripped.starts_with('/') {
            "/".to_string()
        } else {
            trimmed.to_string()
        }
    }
}

fn map_version_io_error(path: &Path, err: std::io::Error) -> BedrockError {
    if is_io_locked_or_access_denied(&err) {
        BedrockError::IoLocked(format!("Path '{}' is locked: {err}", path.display()))
    } else {
        BedrockError::InvalidPathOrTraversal(format!(
            "Failed to access version path '{}': {err}",
            path.display()
        ))
    }
}
