use crate::db::{LATEST_BETA_UUID, LATEST_PREVIEW_UUID, LATEST_RELEASE_UUID};
use crate::downloader::{BedrockTaskManager, resolve_versions_root};
use crate::error::{BedrockError, Result, is_io_locked_or_access_denied};
use crate::installations::is_reparse_point_or_symlink;
use crate::models::{
    BedrockChannel, BedrockClearCacheResult, BedrockPackageCacheStats, BedrockPackageFormat,
    BedrockSettings, BedrockVersion, BedrockVersionStatus,
};
use crate::paths::{
    BedrockPaths, to_windows_long_path, validate_directory_name, validate_no_parent_traversal,
};
use crate::wu_soap::validate_update_id;
use chrono::Utc;
use futures_util::StreamExt;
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
    "https://www.raythnetwork.co.uk/versions.php?type=json",
];
const MAX_MANIFEST_BYTES: usize = 8 * 1024 * 1024;
const MANIFEST_TIMEOUT_SECS: u64 = 30;
const RELEASE_VERSION_TYPE: u64 = 0;
const BETA_VERSION_TYPE: u64 = 1;
const PREVIEW_VERSION_TYPE: u64 = 2;

fn is_synthetic_version_uuid(uuid: &str) -> bool {
    uuid.eq_ignore_ascii_case(LATEST_RELEASE_UUID)
        || uuid.eq_ignore_ascii_case(LATEST_PREVIEW_UUID)
        || uuid.eq_ignore_ascii_case(LATEST_BETA_UUID)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedVersionEntry {
    pub uuid: String,
    pub version_name: String,
    pub update_id: String,
    pub revision_number: i64,
    pub channel: BedrockChannel,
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

            fn visit_str<E>(self, value: &str) -> std::result::Result<Self::Value, E> {
                let trimmed = value.trim();
                let parsed = (!trimmed.is_empty() && trimmed.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| trimmed.parse::<u64>().ok())
                    .flatten();
                Ok(MaybeU64(parsed))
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
                    let channel = match raw.version_type {
                        RELEASE_VERSION_TYPE => BedrockChannel::Release,
                        BETA_VERSION_TYPE => BedrockChannel::Beta,
                        PREVIEW_VERSION_TYPE => BedrockChannel::Preview,
                        _ => continue,
                    };
                    let version_name = raw.version_name.trim();
                    if version_name.is_empty() || is_synthetic_version_uuid(version_name) {
                        continue;
                    }
                    let Ok(update_id) = validate_update_id(&raw.update_id) else {
                        continue;
                    };
                    let uuid = update_id.to_ascii_lowercase();
                    if is_synthetic_version_uuid(&uuid) || !seen_uuids.insert(uuid.clone()) {
                        continue;
                    }
                    let package_format =
                        crate::gdk_backend::classify_package_format(version_name, None);
                    entries.push(ParsedVersionEntry {
                        uuid,
                        version_name: version_name.to_string(),
                        update_id,
                        revision_number: 1,
                        channel,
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

pub(crate) struct FetchedCatalogs {
    gdk: Result<Vec<crate::gdk_backend::GdkCatalogEntry>>,
    uwp: Result<Vec<ParsedVersionEntry>>,
}

pub(crate) async fn fetch_catalogs(client: &reqwest::Client) -> Result<FetchedCatalogs> {
    let (gdk, uwp) = tokio::join!(
        fetch_first_gdk_catalog(client),
        fetch_first_uwp_catalog(client),
    );
    if gdk.is_err() && uwp.is_err() {
        let mut errors = Vec::new();
        if let Err(ref err) = gdk {
            tracing::warn!("GDK catalog refresh failed: {err}");
            errors.push(format!("GDK: {err}"));
        }
        if let Err(ref err) = uwp {
            tracing::warn!("UWP catalog refresh failed: {err}");
            errors.push(format!("UWP: {err}"));
        }
        return Err(BedrockError::NetworkError(format!(
            "Failed to refresh Bedrock Release catalog from all sources: {}",
            errors.join("; ")
        )));
    }
    Ok(FetchedCatalogs { gdk, uwp })
}

pub(crate) async fn apply_fetched_catalogs_with_paths(
    pool: &SqlitePool,
    paths: &BedrockPaths,
    fetched: FetchedCatalogs,
) -> Result<Vec<BedrockVersion>> {
    upsert_fetched_catalogs(pool, fetched).await?;
    if let Err(err) = sync_installed_store_gdk_into_db(pool, paths).await {
        tracing::warn!("Installed GDK sync after catalog refresh failed: {err}");
    }
    list_versions(pool, None, None).await
}

pub async fn refresh_version_catalog(
    pool: &SqlitePool,
    client: &reqwest::Client,
) -> Result<Vec<BedrockVersion>> {
    let fetched = fetch_catalogs(client).await?;
    upsert_fetched_catalogs(pool, fetched).await?;
    list_versions(pool, None, None).await
}

pub async fn refresh_version_catalog_with_paths(
    pool: &SqlitePool,
    paths: &BedrockPaths,
    client: &reqwest::Client,
) -> Result<Vec<BedrockVersion>> {
    let fetched = fetch_catalogs(client).await?;
    apply_fetched_catalogs_with_paths(pool, paths, fetched).await
}

async fn upsert_fetched_catalogs(pool: &SqlitePool, fetched: FetchedCatalogs) -> Result<()> {
    let mut any_succeeded = false;
    let mut errors = Vec::new();

    match fetched.gdk {
        Ok(entries) => {
            upsert_gdk_entries(pool, &entries).await?;
            any_succeeded = true;
        }
        Err(err) => {
            tracing::warn!("GDK catalog refresh failed: {err}");
            errors.push(format!("GDK: {err}"));
        }
    }

    match fetched.uwp {
        Ok(entries) => {
            upsert_version_entries(pool, &entries).await?;
            any_succeeded = true;
        }
        Err(err) => {
            tracing::warn!("UWP catalog refresh failed: {err}");
            errors.push(format!("UWP: {err}"));
        }
    }

    if any_succeeded {
        Ok(())
    } else {
        Err(BedrockError::NetworkError(format!(
            "Failed to refresh Bedrock Release catalog from all sources: {}",
            errors.join("; ")
        )))
    }
}

async fn fetch_first_gdk_catalog(
    client: &reqwest::Client,
) -> Result<Vec<crate::gdk_backend::GdkCatalogEntry>> {
    let mut errors = Vec::new();
    for url in crate::gdk_backend::GDK_LINKS_URLS {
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
            let parsed = crate::gdk_backend::parse_gdk_links_json(&body)?;
            if parsed.is_empty() {
                return Err(BedrockError::NetworkError(format!(
                    "{url}: manifest contained zero valid entries for host architecture"
                )));
            }
            Ok(parsed)
        }
        .await;

        match fetch_result {
            Ok(entries) => return Ok(entries),
            Err(err) => {
                tracing::warn!("GdkLinks refresh attempt failed: {err}");
                errors.push(err.to_string());
            }
        }
    }

    Err(BedrockError::NetworkError(errors.join("; ")))
}

async fn fetch_first_uwp_catalog(client: &reqwest::Client) -> Result<Vec<ParsedVersionEntry>> {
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
                    "{url}: manifest contained zero valid entries"
                )));
            }
            Ok(parsed)
        }
        .await;

        match fetch_result {
            Ok(entries) => return Ok(entries),
            Err(err) => {
                tracing::warn!("VersionDB refresh attempt failed: {err}");
                errors.push(err.to_string());
            }
        }
    }

    Err(BedrockError::NetworkError(errors.join("; ")))
}

pub(crate) async fn upsert_gdk_entries(
    pool: &SqlitePool,
    entries: &[crate::gdk_backend::GdkCatalogEntry],
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    let mut tx = pool.begin().await?;

    for entry in entries {
        if is_synthetic_version_uuid(&entry.uuid) {
            continue;
        }
        let urls_json = serde_json::to_string(&entry.urls).map_err(|err| {
            BedrockError::DbError(format!(
                "Failed to serialize GDK URLs for '{}': {err}",
                entry.version_name
            ))
        })?;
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
                updated_at,
                package_full_name,
                gdk_urls_json,
                architecture
            ) VALUES (?, ?, ?, 1, ?, ?, ?, NULL, NULL, NULL, ?, ?, ?, ?)
            ON CONFLICT(uuid) DO UPDATE SET
                version_name = excluded.version_name,
                channel = bedrock_versions.channel,
                package_format = 'gdk_msixvc',
                update_id = COALESCE(bedrock_versions.package_full_name, excluded.update_id),
                package_full_name = COALESCE(bedrock_versions.package_full_name, excluded.package_full_name),
                gdk_urls_json = excluded.gdk_urls_json,
                architecture = excluded.architecture,
                updated_at = excluded.updated_at",
        )
        .bind(&entry.uuid)
        .bind(&entry.version_name)
        .bind(&entry.package_full_name)
        .bind(entry.channel.as_str())
        .bind(BedrockPackageFormat::GdkMsixvc.as_str())
        .bind(BedrockVersionStatus::Remote.as_str())
        .bind(&now)
        .bind(&entry.package_full_name)
        .bind(&urls_json)
        .bind(&entry.architecture)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;
    Ok(())
}

pub(crate) async fn fetch_gdk_urls(pool: &SqlitePool, uuid: &str) -> Result<Vec<String>> {
    let raw: Option<String> =
        sqlx::query_scalar("SELECT gdk_urls_json FROM bedrock_versions WHERE uuid = ?")
            .bind(uuid.trim())
            .fetch_optional(pool)
            .await?
            .flatten();
    let Some(json) = raw else {
        return Ok(Vec::new());
    };
    let urls: Vec<String> = serde_json::from_str(&json).map_err(|err| {
        BedrockError::DbError(format!(
            "Failed to decode stored GDK URLs for version '{uuid}': {err}"
        ))
    })?;
    Ok(urls)
}

#[cfg(windows)]
static STORE_GDK_SYNC_EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
#[cfg(windows)]
static LAST_STORE_GDK_SYNC_MS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
#[cfg(windows)]
const STORE_GDK_SYNC_TTL_MS: u64 = 5_000;

pub(crate) fn invalidate_store_gdk_sync_cache() {
    #[cfg(windows)]
    LAST_STORE_GDK_SYNC_MS.store(0, std::sync::atomic::Ordering::Release);
}

pub async fn sync_installed_store_gdk_into_db(
    pool: &SqlitePool,
    paths: &BedrockPaths,
) -> Result<()> {
    #[cfg(not(windows))]
    {
        let _ = (pool, paths);
        Ok(())
    }

    #[cfg(windows)]
    {
        use crate::gdk_backend::{
            decode_gdk_package_version, is_gdk_installed_package,
            parse_gdk_package_identity_from_full_name, stable_gdk_uuid_for_channel,
        };
        use crate::system::{MINECRAFT_PREVIEW_PFN, MINECRAFT_RELEASE_PFN};

        let epoch = *STORE_GDK_SYNC_EPOCH.get_or_init(std::time::Instant::now);
        let now_ms = u64::try_from(epoch.elapsed().as_millis()).unwrap_or(u64::MAX);
        let stamp = now_ms.saturating_add(1);
        let last = LAST_STORE_GDK_SYNC_MS.load(std::sync::atomic::Ordering::Acquire);
        if last != 0 && stamp.saturating_sub(last) < STORE_GDK_SYNC_TTL_MS {
            return Ok(());
        }

        let mut discovered_packages = Vec::new();
        for (channel, family_name) in [
            (BedrockChannel::Release, MINECRAFT_RELEASE_PFN),
            (BedrockChannel::Preview, MINECRAFT_PREVIEW_PFN),
        ] {
            let fam = family_name.to_string();
            match tokio::task::spawn_blocking(move || {
                crate::uwp_backend::UwpAppxBackend::query_installed_packages_for_family(&fam)
            })
            .await
            {
                Ok(Ok(list)) => {
                    for pkg in list {
                        discovered_packages.push((channel, pkg));
                    }
                }
                Ok(Err(err)) => {
                    tracing::warn!(
                        "Skipping installed GDK sync for family '{family_name}' due to package query error: {err}"
                    );
                }
                Err(err) => {
                    tracing::warn!(
                        "Skipping installed GDK sync for family '{family_name}' due to worker join error: {err}"
                    );
                }
            }
        }

        let custom_root = crate::settings::get_settings(pool)
            .await
            .ok()
            .and_then(|s| s.custom_versions_dir)
            .map(PathBuf::from);
        let default_root = paths.versions_dir();

        let now = Utc::now().to_rfc3339();
        let mut active_full_names = HashSet::new();
        let mut tx = pool.begin().await?;

        for (channel, pkg) in discovered_packages {
            if pkg.is_development_mode || !is_gdk_installed_package(&pkg) {
                continue;
            }
            let Some(identity) = parse_gdk_package_identity_from_full_name(&pkg.full_name) else {
                continue;
            };
            let Some(decoded_version) = decode_gdk_package_version(
                identity.version.0,
                identity.version.1,
                identity.version.2,
                identity.version.3,
            ) else {
                continue;
            };

            active_full_names.insert(identity.full_name.to_ascii_lowercase());
            let synthetic_uuid =
                stable_gdk_uuid_for_channel(channel, &decoded_version, &identity.architecture);

            let matched_uuid: Option<String> = sqlx::query_scalar(
                "SELECT uuid FROM bedrock_versions
                 WHERE LOWER(package_full_name) = LOWER(?) OR uuid = ?
                 LIMIT 1",
            )
            .bind(&identity.full_name)
            .bind(&synthetic_uuid)
            .fetch_optional(&mut *tx)
            .await?;

            if let Some(existing_uuid) = matched_uuid {
                sqlx::query(
                    "UPDATE bedrock_versions
                     SET package_format = 'gdk_msixvc',
                         package_full_name = COALESCE(package_full_name, ?),
                         architecture = ?,
                         status = 'installed',
                         install_dir = ?,
                         installed_at = COALESCE(installed_at, ?),
                         updated_at = ?
                     WHERE uuid = ?",
                )
                .bind(&identity.full_name)
                .bind(&identity.architecture)
                .bind(&pkg.installed_location)
                .bind(&now)
                .bind(&now)
                .bind(&existing_uuid)
                .execute(&mut *tx)
                .await?;
            } else {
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
                        updated_at,
                        package_full_name,
                        gdk_urls_json,
                        architecture
                    ) VALUES (?, ?, ?, 1, ?, 'gdk_msixvc', 'installed', ?, NULL, ?, ?, ?, '[]', ?)",
                )
                .bind(&synthetic_uuid)
                .bind(&decoded_version)
                .bind(&identity.full_name)
                .bind(channel.as_str())
                .bind(&pkg.installed_location)
                .bind(&now)
                .bind(&now)
                .bind(&identity.full_name)
                .bind(&identity.architecture)
                .execute(&mut *tx)
                .await?;
            }
        }

        let gdk_installed_rows = sqlx::query(
            "SELECT uuid, package_full_name FROM bedrock_versions
             WHERE package_format = 'gdk_msixvc'
               AND status = 'installed'
               AND uuid NOT IN (?, ?, ?)",
        )
        .bind(LATEST_RELEASE_UUID)
        .bind(LATEST_PREVIEW_UUID)
        .bind(LATEST_BETA_UUID)
        .fetch_all(&mut *tx)
        .await?;

        for row in gdk_installed_rows {
            let uuid: String = row.try_get("uuid")?;
            let full_name: Option<String> = row.try_get("package_full_name")?;
            let is_registered = full_name
                .as_deref()
                .is_some_and(|name| active_full_names.contains(&name.to_ascii_lowercase()));
            if is_registered {
                continue;
            }
            let has_cached_default = dir_has_cached_msixvc(&default_root.join(&uuid));
            let has_cached_custom = custom_root
                .as_deref()
                .is_some_and(|root| dir_has_cached_msixvc(&root.join(&uuid)));
            if !has_cached_default && !has_cached_custom {
                sqlx::query(
                    "UPDATE bedrock_versions
                     SET status = 'remote',
                         install_dir = NULL,
                         installed_at = NULL,
                         updated_at = ?
                     WHERE uuid = ?",
                )
                .bind(&now)
                .bind(&uuid)
                .execute(&mut *tx)
                .await?;
            }
        }

        tx.commit().await?;
        LAST_STORE_GDK_SYNC_MS.store(stamp, std::sync::atomic::Ordering::Release);
        Ok(())
    }
}

#[cfg(windows)]
fn dir_has_cached_msixvc(dir: &Path) -> bool {
    let long_dir = to_windows_long_path(dir);
    let Ok(meta) = std::fs::symlink_metadata(&long_dir) else {
        return false;
    };
    if is_reparse_point_or_symlink(&meta) || !meta.is_dir() {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(&long_dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !name.to_string_lossy().to_ascii_lowercase().ends_with(".msixvc") {
            continue;
        }
        let path = long_dir.join(name);
        if std::fs::symlink_metadata(&path)
            .is_ok_and(|entry_meta| {
                !is_reparse_point_or_symlink(&entry_meta)
                    && entry_meta.is_file()
                    && entry_meta.len() > 0
            })
        {
            return true;
        }
    }
    false
}

pub(crate) async fn upsert_version_entries(
    pool: &SqlitePool,
    entries: &[ParsedVersionEntry],
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    let mut tx = pool.begin().await?;

    for entry in entries {
        if is_synthetic_version_uuid(&entry.uuid) {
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
                channel = bedrock_versions.channel,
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
        .bind(entry.channel.as_str())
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
    let installed_filter = installed_only.unwrap_or(false);
    let needle = query
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_ascii_lowercase);

    let rows = match (needle, installed_filter) {
        (Some(ref q), true) => {
            let escaped = q
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            let pattern = format!("%{escaped}%");
            sqlx::query(
                "SELECT uuid, version_name, update_id, revision_number, channel, package_format,
                        status, install_dir, package_size_bytes, installed_at, updated_at,
                        package_full_name, architecture
                 FROM bedrock_versions
                 WHERE status = 'installed'
                   AND (LOWER(version_name) LIKE ? ESCAPE '\\'
                    OR LOWER(uuid) LIKE ? ESCAPE '\\'
                    OR LOWER(COALESCE(package_full_name, '')) LIKE ? ESCAPE '\\')",
            )
            .bind(&pattern)
            .bind(&pattern)
            .bind(&pattern)
            .fetch_all(pool)
            .await?
        }
        (Some(ref q), false) => {
            let escaped = q
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            let pattern = format!("%{escaped}%");
            sqlx::query(
                "SELECT uuid, version_name, update_id, revision_number, channel, package_format,
                        status, install_dir, package_size_bytes, installed_at, updated_at,
                        package_full_name, architecture
                 FROM bedrock_versions
                 WHERE LOWER(version_name) LIKE ? ESCAPE '\\'
                    OR LOWER(uuid) LIKE ? ESCAPE '\\'
                    OR LOWER(COALESCE(package_full_name, '')) LIKE ? ESCAPE '\\'",
            )
            .bind(&pattern)
            .bind(&pattern)
            .bind(&pattern)
            .fetch_all(pool)
            .await?
        }
        (None, true) => {
            sqlx::query(
                "SELECT uuid, version_name, update_id, revision_number, channel, package_format,
                        status, install_dir, package_size_bytes, installed_at, updated_at,
                        package_full_name, architecture
                 FROM bedrock_versions
                 WHERE status = 'installed'",
            )
            .fetch_all(pool)
            .await?
        }
        (None, false) => {
            sqlx::query(
                "SELECT uuid, version_name, update_id, revision_number, channel, package_format,
                        status, install_dir, package_size_bytes, installed_at, updated_at,
                        package_full_name, architecture
                 FROM bedrock_versions",
            )
            .fetch_all(pool)
            .await?
        }
    };

    let mut versions = Vec::with_capacity(rows.len());
    for row in rows {
        versions.push(row_to_version(row)?);
    }

    sort_versions(&mut versions);
    Ok(versions)
}

pub async fn fetch_version(pool: &SqlitePool, uuid: &str) -> Result<BedrockVersion> {
    let trimmed = uuid.trim();
    let row = sqlx::query(
        "SELECT uuid, version_name, update_id, revision_number, channel, package_format,
                status, install_dir, package_size_bytes, installed_at, updated_at,
                package_full_name, architecture
         FROM bedrock_versions
         WHERE uuid = ?",
    )
    .bind(trimmed)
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
    has_package_manifest_marker(dir)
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
    let target_channel = match version.uuid.as_str() {
        LATEST_RELEASE_UUID => BedrockChannel::Release,
        LATEST_PREVIEW_UUID => BedrockChannel::Preview,
        LATEST_BETA_UUID => BedrockChannel::Beta,
        _ => return Ok(version),
    };

    let mut rows = sqlx::query(
        "SELECT uuid, version_name, update_id, revision_number, channel, package_format,
                status, install_dir, package_size_bytes, installed_at, updated_at,
                package_full_name, architecture
         FROM bedrock_versions
         WHERE channel = ? AND uuid NOT IN (?, ?, ?)",
    )
    .bind(target_channel.as_str())
    .bind(LATEST_RELEASE_UUID)
    .bind(LATEST_PREVIEW_UUID)
    .bind(LATEST_BETA_UUID)
    .fetch(pool);

    let mut best: Option<(VersionSortKey, BedrockVersion)> = None;
    while let Some(row_result) = rows.next().await {
        update_best_version(&mut best, row_to_version(row_result?)?);
    }

    best.map(|(_, version)| version).ok_or_else(|| {
        BedrockError::NetworkError(format!(
            "Version catalog has no {} builds. Refresh the version catalog before using Latest {}.",
            target_channel.label(),
            target_channel.label()
        ))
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
    if is_synthetic_version_uuid(trimmed) {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Cannot remove files for synthetic sentinel entry '{trimmed}'"
        )));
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

    if crate::system::is_bedrock_running_async().await {
        return Err(BedrockError::GameAlreadyRunning(
            "Close Minecraft Bedrock Edition before removing version files".to_string(),
        ));
    }

    if version.package_format == BedrockPackageFormat::GdkMsixvc {
        #[cfg(windows)]
        {
            if let Some(ref pfn) = version.package_full_name {
                let family = version.channel.package_family_name().to_string();
                let pkgs = tokio::task::spawn_blocking(move || {
                    crate::uwp_backend::UwpAppxBackend::query_installed_packages_for_family(&family)
                })
                .await
                .map_err(|err| {
                    BedrockError::WinRtError(format!("Package query worker failed: {err}"))
                })??;
                if pkgs
                    .iter()
                    .any(|pkg| pkg.full_name.eq_ignore_ascii_case(pfn))
                {
                    return Err(BedrockError::UwpPackageConflict(format!(
                        "Version '{}' ({pfn}) is currently registered in Windows",
                        version.version_name
                    )));
                }
            }
        }

        if !settings.keep_downloaded_packages {
            let mut candidate_dirs = vec![versions_root.join(trimmed)];
            let default_dir = paths.versions_dir().join(trimmed);
            if normalize_path_for_compare(&candidate_dirs[0])
                != normalize_path_for_compare(&default_dir)
            {
                candidate_dirs.push(default_dir);
            }
            for dir in candidate_dirs {
                remove_cached_msixvc_in_dir(&dir).await;
            }
        }

        let now = Utc::now().to_rfc3339();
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
        .execute(pool)
        .await?;
        invalidate_store_gdk_sync_cache();
        return Ok(());
    }

    if version.status == BedrockVersionStatus::Installed
        && let Some(ref install_dir_str) = version.install_dir
    {
        #[cfg(windows)]
        {
            let target_norm = normalize_path_for_compare(Path::new(install_dir_str));
            let family = version.channel.package_family_name().to_string();
            let pkgs = tokio::task::spawn_blocking(move || {
                crate::uwp_backend::UwpAppxBackend::query_installed_packages_for_family(&family)
            })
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
    invalidate_store_gdk_sync_cache();
    Ok(())
}

fn collect_cached_package_files(
    paths: &BedrockPaths,
    settings: &BedrockSettings,
) -> Result<Vec<(PathBuf, u64)>> {
    let mut seen = HashSet::new();
    let mut files = Vec::new();

    let downloads_dir = paths.downloads_dir();
    let long_downloads_dir = to_windows_long_path(&downloads_dir);
    if let Ok(downloads_meta) = std::fs::symlink_metadata(&long_downloads_dir)
        && !is_reparse_point_or_symlink(&downloads_meta)
        && downloads_meta.is_dir()
        && let Ok(entries) = std::fs::read_dir(&long_downloads_dir)
    {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let lower = name.to_string_lossy().to_ascii_lowercase();
            let is_cached_download = lower.ends_with(".appx")
                || lower.ends_with(".appxbundle")
                || lower.ends_with(".msixvc")
                || lower.ends_with(".eappx")
                || lower.ends_with(".part");
            if !is_cached_download {
                continue;
            }
            let path = downloads_dir.join(name);
            let long_path = to_windows_long_path(&path);
            if let Ok(entry_meta) = std::fs::symlink_metadata(&long_path)
                && !is_reparse_point_or_symlink(&entry_meta)
                && entry_meta.is_file()
                && seen.insert(normalize_path_for_compare(&path))
            {
                files.push((path, entry_meta.len()));
            }
        }
    }

    let versions_root = resolve_versions_root(paths, settings)?;
    let default_versions_dir = paths.versions_dir();
    let mut version_roots = vec![versions_root];
    if normalize_path_for_compare(&version_roots[0])
        != normalize_path_for_compare(&default_versions_dir)
    {
        version_roots.push(default_versions_dir);
    }

    for root in version_roots {
        let long_root = to_windows_long_path(&root);
        let Ok(root_meta) = std::fs::symlink_metadata(&long_root) else {
            continue;
        };
        if is_reparse_point_or_symlink(&root_meta) || !root_meta.is_dir() {
            continue;
        }
        let Ok(children) = std::fs::read_dir(&long_root) else {
            continue;
        };
        for child_entry in children.flatten() {
            let child_path = root.join(child_entry.file_name());
            let long_child = to_windows_long_path(&child_path);
            let Ok(child_meta) = std::fs::symlink_metadata(&long_child) else {
                continue;
            };
            if is_reparse_point_or_symlink(&child_meta) || !child_meta.is_dir() {
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&long_child) else {
                continue;
            };
            for file_entry in entries.flatten() {
                let name = file_entry.file_name();
                let lower = name.to_string_lossy().to_ascii_lowercase();
                if !lower.ends_with(".msixvc") && !lower.ends_with(".msixvc.part") {
                    continue;
                }
                let file_path = child_path.join(name);
                let long_file = to_windows_long_path(&file_path);
                if let Ok(file_meta) = std::fs::symlink_metadata(&long_file)
                    && !is_reparse_point_or_symlink(&file_meta)
                    && file_meta.is_file()
                    && seen.insert(normalize_path_for_compare(&file_path))
                {
                    files.push((file_path, file_meta.len()));
                }
            }
        }
    }

    Ok(files)
}

pub(crate) async fn get_package_cache_stats(
    paths: &BedrockPaths,
    settings: &BedrockSettings,
) -> Result<BedrockPackageCacheStats> {
    let paths_owned = paths.clone();
    let settings_owned = settings.clone();
    tokio::task::spawn_blocking(move || {
        let files = collect_cached_package_files(&paths_owned, &settings_owned)?;
        let file_count = files.len() as u64;
        let total_bytes = files
            .into_iter()
            .fold(0_u64, |acc, (_, len)| acc.saturating_add(len));
        Ok(BedrockPackageCacheStats {
            file_count,
            total_bytes,
        })
    })
    .await
    .map_err(|err| BedrockError::WinRtError(format!("Package cache scan worker failed: {err}")))?
}

pub(crate) async fn clear_package_cache(
    paths: &BedrockPaths,
    settings: &BedrockSettings,
) -> Result<BedrockClearCacheResult> {
    let paths_owned = paths.clone();
    let settings_owned = settings.clone();
    tokio::task::spawn_blocking(move || {
        let files = collect_cached_package_files(&paths_owned, &settings_owned)?;
        let mut removed_files = 0_u64;
        let mut freed_bytes = 0_u64;
        for (path, size) in files {
            match std::fs::remove_file(to_windows_long_path(&path)) {
                Ok(()) => {
                    removed_files = removed_files.saturating_add(1);
                    freed_bytes = freed_bytes.saturating_add(size);
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(map_version_io_error(&path, err)),
            }
        }
        Ok(BedrockClearCacheResult {
            removed_files,
            freed_bytes,
        })
    })
    .await
    .map_err(|err| BedrockError::WinRtError(format!("Package cache cleanup worker failed: {err}")))?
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

async fn remove_cached_msixvc_in_dir(dir: &Path) {
    let long_dir = to_windows_long_path(dir);
    let Ok(meta) = tokio::fs::symlink_metadata(&long_dir).await else {
        return;
    };
    if is_reparse_point_or_symlink(&meta) || !meta.is_dir() {
        return;
    }
    let Ok(mut entries) = tokio::fs::read_dir(&long_dir).await else {
        return;
    };
    let mut removed_any = false;
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name();
        let lower = name.to_string_lossy().to_ascii_lowercase();
        if !lower.ends_with(".msixvc") && !lower.ends_with(".msixvc.part") {
            continue;
        }
        let path = long_dir.join(name);
        if let Ok(entry_meta) = tokio::fs::symlink_metadata(&path).await
            && !is_reparse_point_or_symlink(&entry_meta)
            && entry_meta.is_file()
            && tokio::fs::remove_file(&path).await.is_ok()
        {
            removed_any = true;
        }
    }
    if removed_any {
        let _ = tokio::fs::remove_dir(&long_dir).await;
    }
}

fn synthetic_rank(uuid: &str) -> u8 {
    match uuid {
        LATEST_RELEASE_UUID => 0,
        LATEST_PREVIEW_UUID => 1,
        LATEST_BETA_UUID => 2,
        _ => 3,
    }
}

fn channel_rank(channel: BedrockChannel) -> u8 {
    match channel {
        BedrockChannel::Release => 0,
        BedrockChannel::Preview => 1,
        BedrockChannel::Beta => 2,
    }
}

type VersionSortKey = (u8, Reverse<Vec<u32>>, Reverse<String>, u8, bool, String);

fn version_sort_key(version: &BedrockVersion) -> VersionSortKey {
    (
        synthetic_rank(&version.uuid),
        Reverse(parse_version_sort_key(&version.version_name)),
        Reverse(version.version_name.clone()),
        channel_rank(version.channel),
        version.package_format != BedrockPackageFormat::GdkMsixvc,
        version.uuid.clone(),
    )
}

fn update_best_version(
    best: &mut Option<(VersionSortKey, BedrockVersion)>,
    candidate: BedrockVersion,
) {
    let key = version_sort_key(&candidate);
    if best.as_ref().is_none_or(|(best_key, _)| key < *best_key) {
        *best = Some((key, candidate));
    }
}

#[cfg(test)]
fn select_best_version<I>(versions: I) -> Option<BedrockVersion>
where
    I: IntoIterator<Item = BedrockVersion>,
{
    let mut best: Option<(VersionSortKey, BedrockVersion)> = None;
    for version in versions {
        update_best_version(&mut best, version);
    }
    best.map(|(_, version)| version)
}

fn sort_versions(versions: &mut [BedrockVersion]) {
    versions.sort_by_cached_key(version_sort_key);
}

fn row_to_version(row: SqliteRow) -> Result<BedrockVersion> {
    let channel: String = row.try_get("channel")?;
    let package_format: String = row.try_get("package_format")?;
    let status: String = row.try_get("status")?;
    let package_full_name: Option<String> = row.try_get("package_full_name").unwrap_or(None);
    let architecture = row
        .try_get::<Option<String>, _>("architecture")
        .ok()
        .flatten()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "x64".to_string());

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
        package_full_name,
        architecture,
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

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn has_valid_installed_manifest_accepts_microsoft_game_config_only()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new()?;
        let gdk_dir = tmp.path().join("gdk-pkg");
        std::fs::create_dir_all(&gdk_dir)?;
        assert!(!has_valid_installed_manifest(
            gdk_dir.to_string_lossy().as_ref()
        ));
        std::fs::write(gdk_dir.join("MicrosoftGame.config"), b"<Game/>")?;
        assert!(has_valid_installed_manifest(
            gdk_dir.to_string_lossy().as_ref()
        ));
        Ok(())
    }

    #[tokio::test]
    async fn list_versions_installed_only_filters_in_sql()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let tmp = TempDir::new()?;
        let state = crate::BedrockState::init_with_root(tmp.path().join("bedrock")).await?;
        let installed_uuid = "aaaaaaaa-1111-2222-3333-444444444444";
        let remote_uuid = "bbbbbbbb-1111-2222-3333-444444444444";
        let db = state.current_db().await?;
        upsert_version_entries(
            db.pool(),
            &[
                ParsedVersionEntry {
                    uuid: installed_uuid.to_string(),
                    version_name: "1.21.50.1".to_string(),
                    update_id: installed_uuid.to_string(),
                    revision_number: 1,
                    channel: BedrockChannel::Release,
                    package_format: BedrockPackageFormat::UwpAppx,
                },
                ParsedVersionEntry {
                    uuid: remote_uuid.to_string(),
                    version_name: "1.21.51.1".to_string(),
                    update_id: remote_uuid.to_string(),
                    revision_number: 1,
                    channel: BedrockChannel::Release,
                    package_format: BedrockPackageFormat::UwpAppx,
                },
            ],
        )
        .await?;
        sqlx::query("UPDATE bedrock_versions SET status = 'installed' WHERE uuid = ?")
            .bind(installed_uuid)
            .execute(db.pool())
            .await?;

        let installed = list_versions(db.pool(), None, Some(true)).await?;
        assert_eq!(installed.len(), 1);
        assert_eq!(installed[0].uuid, installed_uuid);

        let matching = list_versions(
            db.pool(),
            Some("1.21.50".to_string()),
            Some(true),
        )
        .await?;
        assert_eq!(matching.len(), 1);
        assert_eq!(matching[0].uuid, installed_uuid);

        let non_matching = list_versions(
            db.pool(),
            Some("1.21.51".to_string()),
            Some(true),
        )
        .await?;
        assert!(non_matching.is_empty());

        drop(db);
        state.shutdown().await;
        Ok(())
    }

    #[test]
    fn select_best_version_matches_sort_versions() {
        let make = |uuid: &str, name: &str, format: BedrockPackageFormat| BedrockVersion {
            uuid: uuid.to_string(),
            version_name: name.to_string(),
            update_id: uuid.to_string(),
            revision_number: 1,
            channel: BedrockChannel::Release,
            package_format: format,
            status: BedrockVersionStatus::Remote,
            install_dir: None,
            package_size_bytes: None,
            installed_at: None,
            updated_at: String::new(),
            package_full_name: None,
            architecture: "x64".to_string(),
        };
        let versions = vec![
            make("u1", "1.21.50.1", BedrockPackageFormat::UwpAppx),
            make("u2", "1.21.120.4", BedrockPackageFormat::UwpAppx),
            make("u3", "1.21.120.4", BedrockPackageFormat::GdkMsixvc),
            make("u4", "1.21.90.2", BedrockPackageFormat::UwpAppx),
            make("u5", "1.21.120.4", BedrockPackageFormat::GdkMsixvc),
        ];
        let mut sorted = versions.clone();
        sort_versions(&mut sorted);
        assert_eq!(select_best_version(versions), sorted.into_iter().next());
        assert_eq!(select_best_version(Vec::new()), None);
    }
}
