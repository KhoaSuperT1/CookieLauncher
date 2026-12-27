use crate::backend::{BedrockPackageBackend, InstalledPackageInfo};
use crate::error::{BedrockError, Result};
use crate::installations::is_reparse_point_or_symlink;
use crate::models::{BedrockChannel, BedrockPackageFormat, BedrockPackageStage};
use crate::system::{MINECRAFT_PREVIEW_PFN, MINECRAFT_RELEASE_PFN};
use crate::uwp_backend::UwpAppxBackend;
use quick_xml::{Reader, XmlVersion};
use quick_xml::events::Event;
use serde::Deserialize;
use serde::de::IgnoredAny;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use url::Url;
use uuid::Uuid;

pub const GDK_TRANSITION_VERSION: [u32; 3] = [1, 21, 120];
pub const GAMING_SERVICES_PFN: &str = "Microsoft.GamingServices_8wekyb3d8bbwe";
pub const GDK_LINKS_URLS: &[&str] = &[
    "https://www.raythnetwork.co.uk/gdk.urls.min.json",
    "https://www.raythnetwork.co.uk/gdk.urls.json",
    "https://raw.githubusercontent.com/MinecraftBedrockArchiver/GdkLinks/master/urls.json",
];
pub const GDK_CDN_HOSTS: &[&str] = &[
    "assets1.xboxlive.com",
    "assets2.xboxlive.com",
    "d1.xboxlive.com",
    "d2.xboxlive.com",
    "assets1.xboxlive.cn",
    "assets2.xboxlive.cn",
    "d1.xboxlive.cn",
    "d2.xboxlive.cn",
    "xvcf1.xboxlive.com",
    "xvcf2.xboxlive.com",
];

const RELEASE_PACKAGE_PREFIX: &str = "microsoft.minecraftuwp_";
const PREVIEW_PACKAGE_PREFIX: &str = "microsoft.minecraftwindowsbeta_";
const RELEASE_PACKAGE_SUFFIX: &str = "__8wekyb3d8bbwe";
const DEFAULT_GDK_APP_ID: &str = "Game";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GdkPackageIdentity {
    pub family_name: String,
    pub full_name: String,
    pub version: (u32, u32, u32, u32),
    pub architecture: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GdkCatalogEntry {
    pub uuid: String,
    pub version_name: String,
    pub channel: BedrockChannel,
    pub package_full_name: String,
    pub architecture: String,
    pub urls: Vec<String>,
}

pub fn host_gdk_architecture() -> &'static str {
    #[cfg(target_arch = "aarch64")]
    {
        "arm64"
    }
    #[cfg(target_arch = "x86")]
    {
        "x86"
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86")))]
    {
        "x64"
    }
}

pub fn is_allowed_gdk_cdn_url(parsed: &Url) -> bool {
    if !matches!(parsed.scheme(), "https" | "http") {
        return false;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    parsed
        .host_str()
        .is_some_and(|host| GDK_CDN_HOSTS.iter().any(|allowed| host.eq_ignore_ascii_case(allowed)))
}

pub fn encode_gdk_package_version(version_name: &str) -> Option<(u32, u32, u32, u32)> {
    let trimmed = version_name.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let mut parts = stripped.split('.');
    let major = parse_strict_u32(parts.next()?)?;
    let minor = parse_strict_u32(parts.next()?)?;
    let build = parse_strict_u32(parts.next()?)?;
    let revision = parse_strict_u32(parts.next()?)?;
    if parts.next().is_some() || revision > 99 {
        return None;
    }
    let encoded_build = build.checked_mul(100)?.checked_add(revision)?;
    Some((major, minor, encoded_build, 0))
}

pub fn decode_gdk_package_version(major: u32, minor: u32, build: u32, rev: u32) -> Option<String> {
    if rev != 0 {
        return None;
    }
    Some(format!("{major}.{minor}.{}.{}", build / 100, build % 100))
}

pub fn channel_matches_identity(channel: BedrockChannel, identity: &GdkPackageIdentity) -> bool {
    identity
        .family_name
        .eq_ignore_ascii_case(channel.package_family_name())
}

pub fn parse_gdk_package_identity_from_full_name(full_name: &str) -> Option<GdkPackageIdentity> {
    let trimmed = full_name.trim();
    let lower = trimmed.to_ascii_lowercase();
    if !lower.ends_with(RELEASE_PACKAGE_SUFFIX) {
        return None;
    }
    let (prefix_len, canonical_name, family_name) = if lower.starts_with(RELEASE_PACKAGE_PREFIX) {
        (
            RELEASE_PACKAGE_PREFIX.len(),
            "Microsoft.MinecraftUWP",
            MINECRAFT_RELEASE_PFN,
        )
    } else if lower.starts_with(PREVIEW_PACKAGE_PREFIX) {
        (
            PREVIEW_PACKAGE_PREFIX.len(),
            "Microsoft.MinecraftWindowsBeta",
            MINECRAFT_PREVIEW_PFN,
        )
    } else {
        return None;
    };
    let inner = &trimmed[prefix_len..trimmed.len() - RELEASE_PACKAGE_SUFFIX.len()];
    let (version_str, arch_raw) = inner.split_once('_')?;
    if arch_raw.is_empty()
        || !arch_raw
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric())
    {
        return None;
    }

    let mut version_parts = version_str.split('.');
    let major = parse_strict_u32(version_parts.next()?)?;
    let minor = parse_strict_u32(version_parts.next()?)?;
    let build = parse_strict_u32(version_parts.next()?)?;
    let rev = parse_strict_u32(version_parts.next()?)?;
    if version_parts.next().is_some() || rev != 0 {
        return None;
    }

    let architecture = arch_raw.to_ascii_lowercase();
    let canonical_full_name = format!(
        "{canonical_name}_{major}.{minor}.{build}.{rev}_{architecture}__8wekyb3d8bbwe"
    );

    Some(GdkPackageIdentity {
        family_name: family_name.to_string(),
        full_name: canonical_full_name,
        version: (major, minor, build, rev),
        architecture,
    })
}

pub fn parse_gdk_package_identity_from_url(url: &str) -> Option<GdkPackageIdentity> {
    let parsed = Url::parse(url.trim()).ok()?;
    if !is_allowed_gdk_cdn_url(&parsed) {
        return None;
    }
    let file_name = parsed.path_segments()?.next_back()?;
    let lower = file_name.to_ascii_lowercase();
    let stem_len = lower.strip_suffix(".msixvc")?.len();
    let stem = &file_name[..stem_len];
    if stem.is_empty() {
        return None;
    }
    parse_gdk_package_identity_from_full_name(stem)
}

pub fn stable_gdk_uuid(version_name: &str, architecture: &str) -> String {
    stable_gdk_uuid_for_channel(BedrockChannel::Release, version_name, architecture)
}

pub fn stable_gdk_uuid_for_channel(
    channel: BedrockChannel,
    version_name: &str,
    architecture: &str,
) -> String {
    let key = format!("gdk:{}:{version_name}:{architecture}", channel.label());
    let digest = Sha256::digest(key.as_bytes());
    let mut bytes = [0_u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0F) | 0x80;
    bytes[8] = (bytes[8] & 0x3F) | 0x80;
    Uuid::from_bytes(bytes).to_string()
}

#[derive(Deserialize)]
struct GdkLinksManifest {
    #[serde(default)]
    release: Option<MaybeChannelMap>,
    #[serde(default)]
    preview: Option<MaybeChannelMap>,
    #[serde(default)]
    beta: Option<MaybeChannelMap>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum MaybeChannelMap {
    Map(BTreeMap<String, GdkVersionNode>),
    Other(IgnoredAny),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum GdkVersionNode {
    Urls(Vec<MaybeUrlItem>),
    ArchMap(BTreeMap<String, MaybeUrlList>),
    Other(IgnoredAny),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum MaybeUrlList {
    Urls(Vec<MaybeUrlItem>),
    Other(IgnoredAny),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum MaybeUrlItem {
    Str(String),
    Other(IgnoredAny),
}

pub fn parse_gdk_links_json(json: &str) -> Result<Vec<GdkCatalogEntry>> {
    let manifest: GdkLinksManifest = serde_json::from_str(json).map_err(|err| {
        BedrockError::NetworkError(format!("Failed to parse GdkLinks JSON manifest: {err}"))
    })?;

    let host_arch = host_gdk_architecture();
    let mut entries = Vec::new();
    let mut seen_uuids = HashSet::new();

    for (channel_node, channel) in [
        (manifest.release, BedrockChannel::Release),
        (manifest.preview, BedrockChannel::Preview),
        (manifest.beta, BedrockChannel::Beta),
    ] {
        let Some(MaybeChannelMap::Map(channel_map)) = channel_node else {
            continue;
        };

        for (raw_version, value) in channel_map {
            let version_name = raw_version.trim();
            if version_name.is_empty() || encode_gdk_package_version(version_name).is_none() {
                continue;
            }
            match value {
                GdkVersionNode::Urls(urls) => {
                    if let Some(entry) =
                        process_gdk_url_list(channel, version_name, &urls, None, host_arch)
                        && seen_uuids.insert(entry.uuid.clone())
                    {
                        entries.push(entry);
                    }
                }
                GdkVersionNode::ArchMap(arch_map) => {
                    for (arch_hint, arch_val) in arch_map {
                        if let MaybeUrlList::Urls(urls) = arch_val
                            && let Some(entry) = process_gdk_url_list(
                                channel,
                                version_name,
                                &urls,
                                Some(&arch_hint),
                                host_arch,
                            )
                            && seen_uuids.insert(entry.uuid.clone())
                        {
                            entries.push(entry);
                        }
                    }
                }
                GdkVersionNode::Other(_) => {}
            }
        }
    }

    Ok(entries)
}

fn process_gdk_url_list(
    channel: BedrockChannel,
    version_name: &str,
    raw_urls: &[MaybeUrlItem],
    arch_hint: Option<&str>,
    host_arch: &str,
) -> Option<GdkCatalogEntry> {
    let channel_label = channel.label();
    let mut urls = Vec::new();
    let mut seen = HashSet::new();
    for item in raw_urls {
        let MaybeUrlItem::Str(raw) = item else {
            tracing::warn!("GdkLinks {channel_label} {version_name} skipped: non-string URL entry");
            return None;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = trimmed.to_ascii_lowercase();
        if seen.insert(key) {
            urls.push(trimmed.to_string());
        }
    }
    if urls.is_empty() {
        return None;
    }

    let expected_version = encode_gdk_package_version(version_name)?;
    let mut canonical_identity: Option<GdkPackageIdentity> = None;

    for url in &urls {
        let Some(identity) = parse_gdk_package_identity_from_url(url) else {
            tracing::warn!(
                "GdkLinks {channel_label} {version_name} skipped: invalid or untrusted URL '{url}'"
            );
            return None;
        };
        if let Some(ref existing) = canonical_identity {
            if existing != &identity {
                tracing::warn!(
                    "GdkLinks {channel_label} {version_name} skipped: URLs name different package identities"
                );
                return None;
            }
        } else {
            canonical_identity = Some(identity);
        }
    }

    let identity = canonical_identity?;
    if !channel_matches_identity(channel, &identity) {
        tracing::warn!(
            "GdkLinks {channel_label} {version_name} skipped: package family '{}' does not match '{}'",
            identity.family_name,
            channel.package_family_name()
        );
        return None;
    }
    if identity.version != expected_version {
        tracing::warn!(
            "GdkLinks {channel_label} {version_name} skipped: package version {:?} does not match {expected_version:?}",
            identity.version
        );
        return None;
    }
    if let Some(hint) = arch_hint
        && !hint.trim().eq_ignore_ascii_case(&identity.architecture)
    {
        tracing::warn!(
            "GdkLinks {channel_label} {version_name} skipped: architecture hint '{hint}' does not match '{}'",
            identity.architecture
        );
        return None;
    }
    if !identity.architecture.eq_ignore_ascii_case(host_arch) {
        return None;
    }

    let uuid = stable_gdk_uuid_for_channel(channel, version_name, &identity.architecture);
    Some(GdkCatalogEntry {
        uuid,
        version_name: version_name.to_string(),
        channel,
        package_full_name: identity.full_name,
        architecture: identity.architecture,
        urls,
    })
}

pub fn is_msixvc_hint(hint: &str) -> bool {
    let without_fragment = hint.split_once('#').map_or(hint, |(before, _)| before);
    let without_query = without_fragment
        .split_once('?')
        .map_or(without_fragment, |(before, _)| before);
    let trimmed = without_query.trim();
    let file_name = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let lower = file_name.to_ascii_lowercase();
    lower
        .strip_suffix(".msixvc")
        .is_some_and(|stem| !stem.is_empty())
}

fn parse_strict_u32(raw: &str) -> Option<u32> {
    if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    raw.parse::<u32>().ok()
}

fn parse_release_triplet(version_name: &str) -> Option<[u32; 3]> {
    let trimmed = version_name.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    if stripped.is_empty() {
        return None;
    }

    let mut out = [0_u32; 3];
    for (idx, segment) in stripped.split('.').take(3).enumerate() {
        out[idx] = parse_strict_u32(segment)?;
    }
    Some(out)
}

pub fn classify_package_format(
    version_name: &str,
    hint_url_or_path: Option<&str>,
) -> BedrockPackageFormat {
    if hint_url_or_path.is_some_and(is_msixvc_hint) {
        return BedrockPackageFormat::GdkMsixvc;
    }

    let Some([major, minor, patch]) = parse_release_triplet(version_name) else {
        return BedrockPackageFormat::UwpAppx;
    };

    if (major, minor, patch)
        >= (
            GDK_TRANSITION_VERSION[0],
            GDK_TRANSITION_VERSION[1],
            GDK_TRANSITION_VERSION[2],
        )
    {
        BedrockPackageFormat::GdkMsixvc
    } else {
        BedrockPackageFormat::UwpAppx
    }
}

pub fn is_gdk_installed_package(pkg: &InstalledPackageInfo) -> bool {
    if let Some(ref loc) = pkg.installed_location
        && has_top_level_file_case_insensitive(Path::new(loc), "microsoftgame.config")
    {
        return true;
    }
    let mut parts = pkg.version.split('.');
    let (Some(major), Some(minor), Some(build)) = (
        parts.next().and_then(parse_strict_u32),
        parts.next().and_then(parse_strict_u32),
        parts.next().and_then(parse_strict_u32),
    ) else {
        return false;
    };
    (major, minor, build) >= (1, 21, 12000)
}

pub fn detect_package_format_on_disk(install_dir: &Path) -> BedrockPackageFormat {
    let Ok(root_meta) = std::fs::symlink_metadata(install_dir) else {
        return BedrockPackageFormat::UwpAppx;
    };
    if is_reparse_point_or_symlink(&root_meta) || !root_meta.is_dir() {
        return BedrockPackageFormat::UwpAppx;
    }
    if has_top_level_file_case_insensitive(install_dir, "microsoftgame.config") {
        return BedrockPackageFormat::GdkMsixvc;
    }
    if has_top_level_file_case_insensitive(install_dir, "appxmanifest.xml") {
        return BedrockPackageFormat::UwpAppx;
    }
    if let Ok(entries) = std::fs::read_dir(install_dir) {
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let lower = file_name.to_string_lossy().to_ascii_lowercase();
            if lower.ends_with(".msixvc") && is_regular_non_reparse_file(&entry.path()) {
                return BedrockPackageFormat::GdkMsixvc;
            }
        }
    }
    BedrockPackageFormat::UwpAppx
}

pub(crate) fn has_top_level_file_case_insensitive(dir: &Path, target_lower: &str) -> bool {
    find_top_level_file_case_insensitive(dir, target_lower).is_some()
}

fn find_top_level_file_case_insensitive(dir: &Path, target_lower: &str) -> Option<PathBuf> {
    let root_meta = std::fs::symlink_metadata(dir).ok()?;
    if is_reparse_point_or_symlink(&root_meta) || !root_meta.is_dir() {
        return None;
    }
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_string_lossy().eq_ignore_ascii_case(target_lower) {
            let path = entry.path();
            if is_regular_non_reparse_file(&path) {
                return Some(path);
            }
        }
    }
    None
}

fn is_regular_non_reparse_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .is_ok_and(|meta| !is_reparse_point_or_symlink(&meta) && meta.is_file())
}

pub fn read_application_id(package_dir: &Path) -> String {
    read_application_id_with_default(package_dir, DEFAULT_GDK_APP_ID)
}

pub(crate) fn read_application_id_with_default(package_dir: &Path, default_id: &str) -> String {
    if let Some(manifest_path) =
        find_top_level_file_case_insensitive(package_dir, "appxmanifest.xml")
        && let Ok(xml) = std::fs::read_to_string(&manifest_path)
        && let Some(app_id) = parse_appx_manifest_application_id(&xml)
    {
        return app_id;
    }
    if let Some(config_path) =
        find_top_level_file_case_insensitive(package_dir, "microsoftgame.config")
        && let Ok(xml) = std::fs::read_to_string(&config_path)
        && let Some(app_id) = parse_game_config_application_id(&xml)
    {
        return app_id;
    }
    default_id.to_string()
}

fn parse_appx_manifest_application_id(xml: &str) -> Option<String> {
    let mut reader = Reader::from_str(xml);
    loop {
        match reader.read_event() {
            Ok(Event::Start(event) | Event::Empty(event))
                if event.local_name().as_ref() == "Application" =>
            {
                for attr in event.attributes().flatten() {
                    if attr.key.local_name().as_ref() == "Id"
                        && let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0)
                    {
                        let trimmed = val.trim();
                        if !trimmed.is_empty() {
                            return Some(trimmed.to_string());
                        }
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => return None,
            _ => {}
        }
    }
}

fn parse_game_config_application_id(xml: &str) -> Option<String> {
    let mut reader = Reader::from_str(xml);
    let mut fallback_id: Option<String> = None;
    loop {
        match reader.read_event() {
            Ok(Event::Start(event) | Event::Empty(event))
                if event.local_name().as_ref() == "Executable" =>
            {
                let mut has_target_family = false;
                let mut is_pc = false;
                let mut id_value: Option<String> = None;
                for attr in event.attributes().flatten() {
                    match attr.key.local_name().as_ref() {
                        "TargetDeviceFamily" => {
                            has_target_family = true;
                            if let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0) {
                                is_pc = val.trim().eq_ignore_ascii_case("PC");
                            }
                        }
                        "Id" => {
                            if let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0) {
                                let trimmed = val.trim();
                                if !trimmed.is_empty() {
                                    id_value = Some(trimmed.to_string());
                                }
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(id) = id_value {
                    if is_pc {
                        return Some(id);
                    }
                    if !has_target_family && fallback_id.is_none() {
                        fallback_id = Some(id);
                    }
                }
            }
            Ok(Event::Eof) => return fallback_id,
            Err(_) => return None,
            _ => {}
        }
    }
}

pub fn default_gdk_data_dir() -> Result<PathBuf> {
    #[cfg(windows)]
    {
        dirs::data_dir()
            .map(|dir| dir.join("Minecraft Bedrock"))
            .ok_or_else(|| {
                BedrockError::InvalidPathOrTraversal(
                    "Failed to resolve %APPDATA% directory for Minecraft Bedrock GDK data"
                        .to_string(),
                )
            })
    }

    #[cfg(not(windows))]
    {
        Err(BedrockError::UnsupportedPlatform(
            "Minecraft Bedrock GDK data directory is only supported on Windows".to_string(),
        ))
    }
}

pub fn is_gaming_services_installed() -> bool {
    #[cfg(windows)]
    {
        use crate::system::WinRtApartmentGuard;
        use windows::Management::Deployment::PackageManager;
        use windows_core::HSTRING;

        let Ok(_apartment) = WinRtApartmentGuard::init_mta() else {
            return false;
        };
        let Ok(manager) = PackageManager::new() else {
            return false;
        };
        let user_sid = HSTRING::new();
        let family_name = HSTRING::from(GAMING_SERVICES_PFN);
        manager
            .FindPackagesByUserSecurityIdPackageFamilyName(&user_sid, &family_name)
            .ok()
            .is_some_and(|packages| packages.into_iter().next().is_some())
    }

    #[cfg(not(windows))]
    {
        false
    }
}

pub fn install_msixvc_package(msixvc_path: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        use crate::paths::to_windows_long_path;
        use crate::system::WinRtApartmentGuard;
        use crate::uwp_backend::{
            AsyncOpCloseGuard, check_deployment_result, map_winrt_deployment_error,
            path_to_file_uri,
        };
        use windows::Foundation::Uri;
        use windows::Management::Deployment::{DeploymentOptions, PackageManager};
        use windows_core::HSTRING;

        let long_path = to_windows_long_path(msixvc_path);
        let meta = std::fs::symlink_metadata(&long_path).map_err(|err| {
            BedrockError::VersionNotInstalled(format!(
                "GDK package '{}' is missing or inaccessible: {err}",
                msixvc_path.display()
            ))
        })?;
        if is_reparse_point_or_symlink(&meta) || !meta.is_file() {
            return Err(BedrockError::InvalidPathOrTraversal(format!(
                "GDK package '{}' must be a regular file",
                msixvc_path.display()
            )));
        }

        if !is_gaming_services_installed() {
            return Err(BedrockError::StoreLicenseOrDependencyMissing(
                "Microsoft Gaming Services is not installed. Install Gaming Services from Microsoft Store and retry."
                    .to_string(),
            ));
        }

        let canonical = std::fs::canonicalize(&long_path).map_err(|err| {
            BedrockError::InvalidPathOrTraversal(format!(
                "Failed to canonicalize GDK package '{}': {err}",
                msixvc_path.display()
            ))
        })?;
        let uri_str = path_to_file_uri(&canonical)?;

        let _apartment = WinRtApartmentGuard::init_mta().map_err(|err| {
            BedrockError::WinRtError(format!(
                "Failed to initialize WinRT MTA apartment: {err}"
            ))
        })?;

        let package_uri = Uri::CreateUri(&HSTRING::from(uri_str))
            .map_err(|err| map_winrt_deployment_error(err.code().0, &err.message()))?;

        let manager = PackageManager::new().map_err(|err| {
            BedrockError::WinRtError(format!("Failed to create WinRT PackageManager: {err}"))
        })?;

        let op = manager
            .AddPackageAsync(
                &package_uri,
                None,
                DeploymentOptions::ForceTargetApplicationShutdown,
            )
            .map_err(|err| map_winrt_deployment_error(err.code().0, &err.message()))?;
        let _close_guard = AsyncOpCloseGuard::new(|| {
            let _ = op.Close();
        });

        let result = match op.get() {
            Ok(value) => value,
            Err(err) => {
                if let Ok(partial_result) = op.GetResults() {
                    check_deployment_result(&partial_result)?;
                }
                return Err(map_winrt_deployment_error(err.code().0, &err.message()));
            }
        };

        check_deployment_result(&result)
    }

    #[cfg(not(windows))]
    {
        let _ = msixvc_path;
        Err(BedrockError::UnsupportedPlatform(
            "GDK .msixvc deployment is only supported on Windows".to_string(),
        ))
    }
}

#[cfg(windows)]
fn is_non_fallback_activation_hresult(hr: i32) -> bool {
    const REGDB_E_CLASSNOTREG: i32 = 0x8004_0154_u32 as i32;
    const E_NOINTERFACE: i32 = 0x8000_4002_u32 as i32;
    const E_ACCESSDENIED: i32 = 0x8007_0005_u32 as i32;
    const HRESULT_DEPENDENCY_MISSING: i32 = 0x8007_3CF3_u32 as i32;
    const HRESULT_STORE_LICENSE_MISSING: i32 = 0x803F_8001_u32 as i32;
    const HRESULT_STORE_LICENSE_INVALID: i32 = 0x803F_8003_u32 as i32;
    const HRESULT_APP_LICENSE_REQUIRED: i32 = 0x8007_3D00_u32 as i32;
    const HRESULT_APP_BLOCKED: i32 = 0x8007_3D01_u32 as i32;
    const HRESULT_PACKAGE_STATE_INVALID: i32 = 0x8007_3D11_u32 as i32;

    matches!(
        hr,
        REGDB_E_CLASSNOTREG
            | E_NOINTERFACE
            | E_ACCESSDENIED
            | HRESULT_DEPENDENCY_MISSING
            | HRESULT_STORE_LICENSE_MISSING
            | HRESULT_STORE_LICENSE_INVALID
            | HRESULT_APP_LICENSE_REQUIRED
            | HRESULT_APP_BLOCKED
            | HRESULT_PACKAGE_STATE_INVALID
    )
}

pub fn activate_package_com(family_name: &str, app_id: &str) -> Result<Option<u32>> {
    let trimmed_family = family_name.trim();
    let trimmed_app_id = app_id.trim();
    if trimmed_family.is_empty()
        || trimmed_app_id.is_empty()
        || trimmed_family.contains('\0')
        || trimmed_app_id.contains('\0')
    {
        return Err(BedrockError::InvalidPathOrTraversal(
            "Invalid application user model identifier".to_string(),
        ));
    }

    #[cfg(windows)]
    {
        use crate::system::WinRtApartmentGuard;
        use crate::uwp_backend::map_winrt_deployment_error;
        use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
        use windows::Win32::UI::Shell::{
            AO_NONE, ApplicationActivationManager, IApplicationActivationManager,
        };
        use windows_core::PCWSTR;

        let aumid = format!("{trimmed_family}!{trimmed_app_id}");
        let aumid_wide: Vec<u16> = aumid.encode_utf16().chain(std::iter::once(0)).collect();

        let _apartment = WinRtApartmentGuard::init_mta().map_err(|err| {
            BedrockError::WinRtError(format!(
                "Failed to initialize COM/WinRT MTA apartment: {err}"
            ))
        })?;

        let manager: IApplicationActivationManager = unsafe {
            CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_ALL)
        }
        .map_err(|err| map_winrt_deployment_error(err.code().0, &err.message()))?;

        match unsafe {
            manager.ActivateApplication(
                PCWSTR::from_raw(aumid_wide.as_ptr()),
                PCWSTR::null(),
                AO_NONE,
            )
        } {
            Ok(pid) => Ok(Some(pid)),
            Err(err) => {
                let hr = err.code().0;
                if is_non_fallback_activation_hresult(hr) {
                    return Err(map_winrt_deployment_error(hr, &err.message()));
                }
                tracing::warn!(
                    "COM activation failed for '{aumid}' (HRESULT 0x{hr:08X}: {}); falling back to explorer.exe",
                    err.message()
                );
                std::process::Command::new("explorer.exe")
                    .arg(format!("shell:AppsFolder\\{aumid}"))
                    .spawn()
                    .map_err(|spawn_err| {
                        BedrockError::WinRtError(format!(
                            "Failed to launch Minecraft Bedrock Edition: {spawn_err}"
                        ))
                    })?;
                Ok(None)
            }
        }
    }

    #[cfg(not(windows))]
    {
        Err(BedrockError::UnsupportedPlatform(
            "COM package activation is only supported on Windows".to_string(),
        ))
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct GdkMsixvcBackend;

impl BedrockPackageBackend for GdkMsixvcBackend {
    fn format(&self) -> BedrockPackageFormat {
        BedrockPackageFormat::GdkMsixvc
    }

    fn query_installed(&self) -> Result<Option<InstalledPackageInfo>> {
        let packages = UwpAppxBackend::query_installed_packages()?;
        Ok(packages
            .into_iter()
            .find(|pkg| !pkg.is_development_mode && is_gdk_installed_package(pkg)))
    }

    fn supports_loose_registration(&self) -> bool {
        false
    }

    fn unregister_preserving_data(&self, full_name: &str) -> Result<()> {
        UwpAppxBackend::remove_package_preserving_data(full_name)
    }

    fn register_loose_package(&self, _install_dir: &Path) -> Result<()> {
        Err(BedrockError::WinRtError(
            "GDK .msixvc packages do not support loose registration; use official AddPackageAsync deployment."
                .to_string(),
        ))
    }

    fn launch_app(&self) -> Result<()> {
        let installed = self.query_installed()?.ok_or_else(|| {
            BedrockError::VersionNotInstalled(
                "No GDK Minecraft Bedrock package is currently registered in Windows.".to_string(),
            )
        })?;
        let app_id = installed
            .installed_location
            .as_deref()
            .map(|loc| read_application_id(Path::new(loc)))
            .unwrap_or_else(|| DEFAULT_GDK_APP_ID.to_string());
        activate_package_com(MINECRAFT_RELEASE_PFN, &app_id)?;
        Ok(())
    }

    fn manifest_path(&self, install_dir: &Path) -> PathBuf {
        install_dir.join("MicrosoftGame.config")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GdkInstallStatus {
    Exact,
    Missing,
    OlderInstalled,
    NewerInstalled,
    OccupiedByLauncherRegistration,
    WrongArchitecture,
    MultipleInstalled,
}

pub(crate) fn evaluate_gdk_install(
    required: &GdkPackageIdentity,
    installed_packages: &[InstalledPackageInfo],
) -> GdkInstallStatus {
    if installed_packages.is_empty() {
        return GdkInstallStatus::Missing;
    }
    if installed_packages.len() > 1 {
        return GdkInstallStatus::MultipleInstalled;
    }
    let pkg = &installed_packages[0];
    if pkg.is_development_mode {
        return GdkInstallStatus::OccupiedByLauncherRegistration;
    }
    if let Some(parsed) = parse_gdk_package_identity_from_full_name(&pkg.full_name) {
        if parsed == *required {
            return GdkInstallStatus::Exact;
        }
        if !parsed.architecture.eq_ignore_ascii_case(&required.architecture) {
            return GdkInstallStatus::WrongArchitecture;
        }
        if parsed.version < required.version {
            GdkInstallStatus::OlderInstalled
        } else {
            GdkInstallStatus::NewerInstalled
        }
    } else {
        GdkInstallStatus::WrongArchitecture
    }
}

pub(crate) fn is_missing_package_file_error(err: &BedrockError) -> bool {
    let message = err.to_string();
    message.contains("0x80073CF6") || message.contains("0x80070002")
}

pub(crate) fn is_corrupt_or_signature_error(err: &BedrockError) -> bool {
    let message = err.to_string();
    message.contains("0x800B0100")
        || message.contains("0x800B0109")
        || message.contains("0x80070570")
}

#[cfg(windows)]
pub(crate) async fn deploy_gdk_package_with_recovery<F>(
    required: &GdkPackageIdentity,
    installed_packages: &[InstalledPackageInfo],
    eval: GdkInstallStatus,
    msixvc_path: &Path,
    keep_downloaded_packages: bool,
    on_stage: F,
) -> Result<InstalledPackageInfo>
where
    F: Fn(BedrockPackageStage, u8),
{
    use crate::downloader::remove_file_best_effort;
    use crate::paths::to_windows_long_path;

    let must_remove_first = matches!(
        eval,
        GdkInstallStatus::OccupiedByLauncherRegistration
            | GdkInstallStatus::NewerInstalled
            | GdkInstallStatus::WrongArchitecture
            | GdkInstallStatus::MultipleInstalled
    );
    if must_remove_first {
        on_stage(BedrockPackageStage::RemovingOld, 55);
        for pkg in installed_packages {
            let full_name = pkg.full_name.clone();
            tokio::task::spawn_blocking(move || {
                UwpAppxBackend::remove_package_preserving_data(&full_name)
            })
            .await
            .map_err(|err| {
                BedrockError::WinRtError(format!("Package removal worker failed: {err}"))
            })??;
        }
    }

    on_stage(BedrockPackageStage::Registering, 70);
    let deploy_path = msixvc_path.to_path_buf();
    let deploy_result = tokio::task::spawn_blocking(move || install_msixvc_package(&deploy_path))
        .await
        .map_err(|err| BedrockError::WinRtError(format!("GDK deployment worker failed: {err}")))?;

    let final_deploy_result = match deploy_result {
        Ok(()) => Ok(()),
        Err(err) if eval == GdkInstallStatus::OlderInstalled && is_missing_package_file_error(&err) => {
            on_stage(BedrockPackageStage::RemovingOld, 60);
            for pkg in installed_packages {
                let full_name = pkg.full_name.clone();
                tokio::task::spawn_blocking(move || {
                    UwpAppxBackend::remove_package_preserving_data(&full_name)
                })
                .await
                .map_err(|join_err| {
                    BedrockError::WinRtError(format!("Package removal worker failed: {join_err}"))
                })??;
            }
            on_stage(BedrockPackageStage::Registering, 72);
            let retry_path = msixvc_path.to_path_buf();
            tokio::task::spawn_blocking(move || install_msixvc_package(&retry_path))
                .await
                .map_err(|join_err| {
                    BedrockError::WinRtError(format!(
                        "GDK deployment retry worker failed: {join_err}"
                    ))
                })?
        }
        Err(err) => Err(err),
    };

    if let Err(err) = final_deploy_result {
        if is_corrupt_or_signature_error(&err) && !keep_downloaded_packages {
            remove_file_best_effort(&to_windows_long_path(msixvc_path)).await;
        }
        return Err(err);
    }

    if !keep_downloaded_packages {
        remove_file_best_effort(&to_windows_long_path(msixvc_path)).await;
    }

    let query_family = required.family_name.clone();
    let post_packages = tokio::task::spawn_blocking(move || {
        UwpAppxBackend::query_installed_packages_for_family(&query_family)
    })
    .await
    .map_err(|err| BedrockError::WinRtError(format!("Package verify worker failed: {err}")))??;
    post_packages
        .into_iter()
        .find(|pkg| {
            !pkg.is_development_mode && pkg.full_name.eq_ignore_ascii_case(&required.full_name)
        })
        .ok_or_else(|| {
            BedrockError::UwpPackageConflict(format!(
                "Expected GDK package '{}' was not registered after installation. Older pinned GDK builds launched via the official Windows PC Bootstrapper may prompt or update through Gaming Services because CookieLauncher does not ship unauthorized gamelaunchhelper.dll patches.",
                required.full_name
            ))
        })
}

pub fn backend_for_format(format: BedrockPackageFormat) -> Box<dyn BedrockPackageBackend> {
    match format {
        BedrockPackageFormat::UwpAppx => Box::new(UwpAppxBackend),
        BedrockPackageFormat::GdkMsixvc => Box::new(GdkMsixvcBackend),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_game_config_application_id_handles_pc_and_fallback_priority() {
        let explicit_pc = r#"<Game><ExecutableList><Executable Id="PcGame" TargetDeviceFamily="PC" /></ExecutableList></Game>"#;
        assert_eq!(
            parse_game_config_application_id(explicit_pc).as_deref(),
            Some("PcGame")
        );

        let omitted_family = r#"<Game><ExecutableList><Executable Id="DefaultPc" /></ExecutableList></Game>"#;
        assert_eq!(
            parse_game_config_application_id(omitted_family).as_deref(),
            Some("DefaultPc")
        );

        let xbox_then_omitted = r#"<Game><ExecutableList><Executable Id="XboxGame" TargetDeviceFamily="XboxOne" /><Executable Id="FallbackPc" /></ExecutableList></Game>"#;
        assert_eq!(
            parse_game_config_application_id(xbox_then_omitted).as_deref(),
            Some("FallbackPc")
        );

        let xbox_then_pc = r#"<Game><ExecutableList><Executable Id="XboxGame" TargetDeviceFamily="XboxOne" /><Executable Id="FallbackPc" /><Executable Id="ExplicitPc" TargetDeviceFamily="PC" /></ExecutableList></Game>"#;
        assert_eq!(
            parse_game_config_application_id(xbox_then_pc).as_deref(),
            Some("ExplicitPc")
        );
    }

    #[test]
    fn parse_manifest_and_game_config_accept_namespaced_attributes() {
        let appx = r#"<Package><Applications><uap:Application uap:Id="NamespacedApp" /></Applications></Package>"#;
        assert_eq!(
            parse_appx_manifest_application_id(appx).as_deref(),
            Some("NamespacedApp")
        );

        let game_config = r#"<Game><g:ExecutableList><g:Executable g:TargetDeviceFamily="PC" g:Id="NamespacedGame" /></g:ExecutableList></Game>"#;
        assert_eq!(
            parse_game_config_application_id(game_config).as_deref(),
            Some("NamespacedGame")
        );
    }
}
