use crate::error::{BedrockError, Result};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};
use std::collections::HashMap;
use std::time::Duration;
use url::Url;
use uuid::Uuid;

pub const WU_SOAP_ENDPOINT: &str =
    "https://fe3.delivery.mp.microsoft.com/ClientWebService/client.asmx/secured";
const SOAP_CONTENT_TYPE: &str = "application/soap+xml; charset=utf-8";
const PREFERRED_CDN_HOST: &str = "tlu.dl.delivery.mp.microsoft.com";
const FALLBACK_CDN_HOST: &str = "dl.delivery.mp.microsoft.com";
const WU_SOAP_HOST: &str = "fe3.delivery.mp.microsoft.com";
const VERSION_DB_HOST: &str = "raw.githubusercontent.com";
const RAYTH_CATALOG_HOST: &str = "www.raythnetwork.co.uk";
const MAX_SOAP_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const SOAP_TIMEOUT_SECS: u64 = 30;
const DEVICE_ATTRIBUTES: &str = "E:BranchReadinessLevel=CBB&amp;DchuNvidiaGrfxExists=1&amp;ProcessorIdentifier=Intel64%20Family%206%20Model%2063%20Stepping%202&amp;CurrentBranch=rs4_release&amp;DataVer_RS5=1942&amp;FlightRing=Retail&amp;AttrDataVer=57&amp;InstallLanguage=en-US&amp;DchuAmdGrfxExists=1&amp;OSUILocale=en-US&amp;InstallationType=Client&amp;FlightingBranchName=&amp;Version_RS5=10&amp;UpgEx_RS5=Green&amp;GStatus_RS5=2&amp;OSSkuId=48&amp;App=WU&amp;InstallDate=1529700913&amp;ProcessorManufacturer=GenuineIntel&amp;AppVer=10.0.17134.471&amp;OSArchitecture=AMD64&amp;UpdateManagementGroup=2&amp;IsDeviceRetailDemo=0&amp;HidOverGattReg=C%3A%5CWINDOWS%5CSystem32%5CDriverStore%5CFileRepository%5Chidbthle.inf_amd64_467f1817f5360156%5Chidbthle.inf&amp;OEMModel=20HF001UCT&amp;EduN=0&amp;DeviceFamily=Windows.Desktop&amp;WUClientVer=10.0.17134.471&amp;OSVersion=10.0.17134.472&amp;DeviceAttributes=DchuIntelGrfxExists%3D1%3B&amp;BranchReadinessLevel=CB&amp;IsFlightingEnabled=0";

pub fn validate_update_id(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    let valid_compact = bytes.len() == 32 && bytes.iter().all(u8::is_ascii_hexdigit);
    let valid_hyphenated = bytes.len() == 36
        && bytes.iter().enumerate().all(|(idx, byte)| {
            if matches!(idx, 8 | 13 | 18 | 23) {
                *byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        });

    if !valid_compact && !valid_hyphenated {
        return Err(BedrockError::InvalidPathOrTraversal(format!(
            "Invalid Windows Update ID format: '{trimmed}'"
        )));
    }

    Ok(trimmed.to_string())
}

pub fn build_extended_update_info_envelope(
    update_id: &str,
    revision_number: i64,
    now: DateTime<Utc>,
) -> Result<String> {
    let validated_id = validate_update_id(update_id)?;
    if revision_number <= 0 {
        return Err(BedrockError::NetworkError(format!(
            "Invalid revision number {revision_number} for update ID '{validated_id}'"
        )));
    }

    let message_id = format!("urn:uuid:{}", Uuid::new_v4());
    let created = now.format("%Y-%m-%dT%H:%M:%S%.3fZ");
    let expires = (now + ChronoDuration::minutes(5)).format("%Y-%m-%dT%H:%M:%S%.3fZ");

    Ok(format!(
        "<s:Envelope xmlns:a=\"http://www.w3.org/2005/08/addressing\" xmlns:s=\"http://www.w3.org/2003/05/soap-envelope\">\
<s:Header>\
<a:Action s:mustUnderstand=\"1\">http://www.microsoft.com/SoftwareDistribution/Server/ClientWebService/GetExtendedUpdateInfo2</a:Action>\
<a:MessageID>{message_id}</a:MessageID>\
<a:To s:mustUnderstand=\"1\">{WU_SOAP_ENDPOINT}</a:To>\
<o:Security s:mustUnderstand=\"1\" xmlns:o=\"http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-secext-1.0.xsd\">\
<Timestamp xmlns=\"http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-utility-1.0.xsd\">\
<Created>{created}</Created>\
<Expires>{expires}</Expires>\
</Timestamp>\
<wuws:WindowsUpdateTicketsToken wsu:id=\"ClientMSA\" xmlns:wsu=\"http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-utility-1.0.xsd\" xmlns:wuws=\"http://schemas.microsoft.com/msus/2014/10/WindowsUpdateAuthorization\">\
<TicketType Name=\"MSA\" Version=\"1.0\" Policy=\"MBI_SSL\">\
<user></user>\
</TicketType>\
</wuws:WindowsUpdateTicketsToken>\
</o:Security>\
</s:Header>\
<s:Body>\
<GetExtendedUpdateInfo2 xmlns=\"http://www.microsoft.com/SoftwareDistribution/Server/ClientWebService\">\
<updateIDs>\
<UpdateIdentity>\
<UpdateID>{validated_id}</UpdateID>\
<RevisionNumber>{revision_number}</RevisionNumber>\
</UpdateIdentity>\
</updateIDs>\
<infoTypes>\
<XmlUpdateFragmentType>FileUrl</XmlUpdateFragmentType>\
<XmlUpdateFragmentType>Extended</XmlUpdateFragmentType>\
</infoTypes>\
<deviceAttributes>{DEVICE_ATTRIBUTES}</deviceAttributes>\
</GetExtendedUpdateInfo2>\
</s:Body>\
</s:Envelope>"
    ))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPackageLocation {
    pub url: String,
    pub file_digest_base64: Option<String>,
}

pub fn parse_download_url_from_soap_response(xml: &str) -> Result<String> {
    parse_package_location_from_soap_response(xml).map(|loc| loc.url)
}

pub fn parse_package_location_from_soap_response(xml: &str) -> Result<ResolvedPackageLocation> {
    let mut reader = Reader::from_str(xml);
    let mut file_location_depth: usize = 0;
    let mut xml_depth: usize = 0;
    let mut in_url = false;
    let mut in_digest = false;
    let mut saw_fault = false;
    let mut current_url = String::new();
    let mut current_digest = String::new();
    let mut current_xml_fragment = String::new();
    let mut digest_map: HashMap<String, String> = HashMap::new();
    let mut file_locations: Vec<(String, String)> = Vec::new();
    let mut saw_url_candidate = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(event)) => {
                let local_name = event.local_name();
                let name = local_name.as_ref();
                if name == "Fault" {
                    saw_fault = true;
                } else if name == "Xml" {
                    xml_depth = xml_depth.saturating_add(1);
                    if xml_depth == 1 {
                        current_xml_fragment.clear();
                    }
                } else if xml_depth == 0 {
                    if name == "File" {
                        insert_file_element_attrs(&event, &mut digest_map);
                    } else if name == "FileLocation" {
                        file_location_depth = file_location_depth.saturating_add(1);
                        if file_location_depth == 1 {
                            current_url.clear();
                            current_digest.clear();
                            in_url = false;
                            in_digest = false;
                        }
                    } else if file_location_depth == 1 && name == "Url" {
                        in_url = true;
                        current_url.clear();
                    } else if file_location_depth == 1 && name == "FileDigest" {
                        in_digest = true;
                        current_digest.clear();
                    }
                }
            }
            Ok(Event::Empty(event)) => {
                if xml_depth == 0 && event.local_name().as_ref() == "File" {
                    insert_file_element_attrs(&event, &mut digest_map);
                }
            }
            Ok(Event::End(event)) => {
                let local_name = event.local_name();
                let name = local_name.as_ref();
                if name == "Xml" && xml_depth > 0 {
                    if xml_depth == 1 {
                        parse_files_xml_fragment(&current_xml_fragment, &mut digest_map);
                        current_xml_fragment.clear();
                    }
                    xml_depth = xml_depth.saturating_sub(1);
                } else if xml_depth == 0 {
                    if name == "Url" && in_url {
                        in_url = false;
                    } else if name == "FileDigest" && in_digest {
                        in_digest = false;
                    } else if name == "FileLocation" && file_location_depth > 0 {
                        if file_location_depth == 1 {
                            in_url = false;
                            in_digest = false;
                            let candidate = current_url.trim();
                            if !candidate.is_empty() {
                                saw_url_candidate = true;
                                file_locations.push((
                                    candidate.to_string(),
                                    current_digest.trim().to_string(),
                                ));
                            }
                            current_url.clear();
                            current_digest.clear();
                        }
                        file_location_depth = file_location_depth.saturating_sub(1);
                    }
                }
            }
            Ok(Event::Text(event)) => {
                if in_url {
                    current_url.push_str(&event);
                } else if in_digest {
                    current_digest.push_str(&event);
                } else if xml_depth > 0 {
                    current_xml_fragment.push_str(&event);
                }
            }
            Ok(Event::CData(event)) => {
                if in_url {
                    current_url.push_str(&event);
                } else if in_digest {
                    current_digest.push_str(&event);
                } else if xml_depth > 0 {
                    current_xml_fragment.push_str(&event);
                }
            }
            Ok(Event::GeneralRef(event)) => {
                if in_url || in_digest {
                    let target = if in_url {
                        &mut current_url
                    } else {
                        &mut current_digest
                    };
                    append_resolved_general_ref(target, &event)?;
                } else if xml_depth > 0 {
                    let _ = append_resolved_general_ref(&mut current_xml_fragment, &event);
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(err) => {
                return Err(BedrockError::NetworkError(format!(
                    "Failed to parse Windows Update SOAP XML response: {err}"
                )));
            }
        }
    }

    let mut saw_encrypted_package = false;
    let mut best: Option<((u8, u8, u8, u8, bool), ResolvedPackageLocation)> = None;

    for (candidate, trimmed_digest) in file_locations {
        let Some((host_rank, is_https)) = classify_allowed_cdn_url(&candidate) else {
            continue;
        };
        let rank_opt = {
            let effective_name = digest_map
                .get(trimmed_digest.as_str())
                .map_or(candidate.as_str(), String::as_str);
            match classify_package_url_kind(effective_name) {
                PackageUrlKind::Blockmap => None,
                PackageUrlKind::Encrypted => {
                    saw_encrypted_package = true;
                    None
                }
                kind @ (PackageUrlKind::Single | PackageUrlKind::Bundle | PackageUrlKind::Unknown) => {
                    let lower_name = extract_lower_file_name(effective_name);
                    let is_non_dep = u8::from(!is_dependency_package_name(&lower_name));
                    let arch_rank =
                        package_arch_rank(&lower_name, matches!(kind, PackageUrlKind::Bundle));
                    let kind_rank = match kind {
                        PackageUrlKind::Single => 3_u8,
                        PackageUrlKind::Bundle => 2_u8,
                        _ => 1_u8,
                    };
                    Some((
                        is_non_dep,
                        arch_rank,
                        kind_rank,
                        match host_rank {
                            CdnHostRank::Preferred => 1_u8,
                            CdnHostRank::Fallback => 0_u8,
                        },
                        is_https,
                    ))
                }
            }
        };

        if let Some(rank) = rank_opt {
            let should_replace = match best {
                None => true,
                Some((existing_rank, _)) => rank > existing_rank,
            };
            if should_replace {
                best = Some((
                    rank,
                    ResolvedPackageLocation {
                        url: candidate,
                        file_digest_base64: (!trimmed_digest.is_empty()).then_some(trimmed_digest),
                    },
                ));
            }
        }
    }

    if let Some((_, location)) = best {
        return Ok(location);
    }

    if saw_fault {
        return Err(BedrockError::NetworkError(
            "Windows Update SOAP service returned a Fault response".to_string(),
        ));
    }

    if saw_encrypted_package {
        return Err(BedrockError::StoreLicenseOrDependencyMissing(
            "Windows Update returned only encrypted packages (.eappx/.eappxbundle/.emsix/.emsixbundle), which cannot be extracted loosely."
                .to_string(),
        ));
    }

    if saw_url_candidate {
        return Err(BedrockError::NetworkError(
            "Windows Update returned only untrusted or unsupported download URLs".to_string(),
        ));
    }

    Err(BedrockError::StoreLicenseOrDependencyMissing(
        "Windows Update did not return a download URL for this Minecraft Release package."
            .to_string(),
    ))
}

fn append_resolved_general_ref(
    target: &mut String,
    event: &quick_xml::events::BytesRef<'_>,
) -> Result<()> {
    if let Some(ch) = event.resolve_char_ref().map_err(|err| {
        BedrockError::NetworkError(format!(
            "Invalid XML character reference in Windows Update response: {err}"
        ))
    })? {
        target.push(ch);
        return Ok(());
    }

    let entity = match event.as_ref() {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        other => {
            return Err(BedrockError::NetworkError(format!(
                "Unrecognized XML entity '&{other};' in Windows Update response"
            )));
        }
    };
    target.push_str(entity);
    Ok(())
}

fn insert_file_element_attrs(
    event: &quick_xml::events::BytesStart<'_>,
    digest_map: &mut HashMap<String, String>,
) {
    let mut file_name: Option<String> = None;
    let mut digest: Option<String> = None;
    for attr in event.attributes().flatten() {
        match attr.key.local_name().as_ref() {
            "FileName" => {
                if let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0) {
                    let trimmed = val.trim();
                    if !trimmed.is_empty() {
                        file_name = Some(trimmed.to_string());
                    }
                }
            }
            "Digest" => {
                if let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0) {
                    let trimmed = val.trim();
                    if !trimmed.is_empty() {
                        digest = Some(trimmed.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    if let (Some(digest), Some(file_name)) = (digest, file_name) {
        digest_map.insert(digest, file_name);
    }
}

fn parse_files_xml_fragment(fragment: &str, digest_map: &mut HashMap<String, String>) {
    let trimmed = fragment.trim();
    if trimmed.is_empty() {
        return;
    }
    let mut reader = Reader::from_str(trimmed);
    let mut files_depth: usize = 0;
    loop {
        match reader.read_event() {
            Ok(Event::Start(event)) => {
                let local_name = event.local_name();
                let name = local_name.as_ref();
                if name == "Files" {
                    files_depth = files_depth.saturating_add(1);
                } else if files_depth > 0 && name == "File" {
                    insert_file_element_attrs(&event, digest_map);
                }
            }
            Ok(Event::Empty(event)) => {
                if files_depth > 0 && event.local_name().as_ref() == "File" {
                    insert_file_element_attrs(&event, digest_map);
                }
            }
            Ok(Event::End(event)) => {
                if event.local_name().as_ref() == "Files" && files_depth > 0 {
                    files_depth = files_depth.saturating_sub(1);
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
}

fn extract_lower_file_name(raw: &str) -> String {
    let without_fragment = raw.split_once('#').map_or(raw, |(b, _)| b);
    let without_query = without_fragment
        .split_once('?')
        .map_or(without_fragment, |(b, _)| b);
    without_query
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(without_query)
        .to_ascii_lowercase()
}

fn is_dependency_package_name(lower_file_name: &str) -> bool {
    lower_file_name.contains("microsoft.vclibs")
        || lower_file_name.contains("microsoft.services.store")
        || lower_file_name.contains("microsoft.ui.xaml")
        || lower_file_name.contains("microsoft.net.native")
}

pub(crate) fn package_arch_rank(lower_file_name: &str, is_bundle: bool) -> u8 {
    let has_x64 = lower_file_name.contains("x86_64")
        || lower_file_name.contains("x64")
        || lower_file_name.contains("amd64");
    let has_arm64 = lower_file_name.contains("arm64") || lower_file_name.contains("aarch64");
    let has_arm32 = lower_file_name.contains("_arm_")
        || lower_file_name.contains("_arm.")
        || lower_file_name.contains("-arm-")
        || lower_file_name.contains("-arm.");
    let has_x86 = !has_x64
        && (lower_file_name.contains("_x86_")
            || lower_file_name.contains("_x86.")
            || lower_file_name.contains("-x86-")
            || lower_file_name.contains("-x86."));
    let is_neutral = is_bundle || lower_file_name.contains("neutral");

    match std::env::consts::ARCH {
        "x86_64" => {
            if has_x64 {
                3
            } else if has_arm64 || has_arm32 || has_x86 {
                0
            } else if is_neutral {
                2
            } else {
                1
            }
        }
        "aarch64" => {
            if has_arm64 {
                3
            } else if has_x64 || has_arm32 || has_x86 {
                0
            } else if is_neutral {
                2
            } else {
                1
            }
        }
        _ => {
            if has_x64 || has_arm64 || has_arm32 || has_x86 {
                0
            } else if is_neutral {
                2
            } else {
                1
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PackageUrlKind {
    Blockmap,
    Encrypted,
    Unknown,
    Bundle,
    Single,
}

fn classify_package_url_kind(raw_url: &str) -> PackageUrlKind {
    let file_name = extract_lower_file_name(raw_url);

    if file_name.ends_with(".blockmap") {
        PackageUrlKind::Blockmap
    } else if file_name.ends_with(".eappx")
        || file_name.ends_with(".eappxbundle")
        || file_name.ends_with(".emsix")
        || file_name.ends_with(".emsixbundle")
    {
        PackageUrlKind::Encrypted
    } else if file_name.ends_with(".appxbundle") || file_name.ends_with(".msixbundle") {
        PackageUrlKind::Bundle
    } else if file_name.ends_with(".appx") || file_name.ends_with(".msix") {
        PackageUrlKind::Single
    } else {
        PackageUrlKind::Unknown
    }
}

pub async fn resolve_release_package_url(
    client: &reqwest::Client,
    update_id: &str,
    revision_number: i64,
) -> Result<String> {
    resolve_release_package_location(client, update_id, revision_number)
        .await
        .map(|loc| loc.url)
}

pub async fn resolve_release_package_location(
    client: &reqwest::Client,
    update_id: &str,
    revision_number: i64,
) -> Result<ResolvedPackageLocation> {
    let envelope = build_extended_update_info_envelope(update_id, revision_number, Utc::now())?;
    let response = client
        .post(WU_SOAP_ENDPOINT)
        .header(reqwest::header::CONTENT_TYPE, SOAP_CONTENT_TYPE)
        .timeout(Duration::from_secs(SOAP_TIMEOUT_SECS))
        .body(envelope)
        .send()
        .await
        .map_err(|err| {
            BedrockError::NetworkError(format!(
                "Failed to contact Windows Update SOAP service: {err}"
            ))
        })?;

    let status = response.status();
    if !status.is_success() {
        return Err(BedrockError::NetworkError(format!(
            "Windows Update SOAP service returned HTTP {status}"
        )));
    }

    let body = crate::downloader::read_response_text_limited(response, MAX_SOAP_RESPONSE_BYTES)
        .await?;
    parse_package_location_from_soap_response(&body)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CdnHostRank {
    Preferred,
    Fallback,
}

fn classify_allowed_cdn_url(raw: &str) -> Option<(CdnHostRank, bool)> {
    let parsed = Url::parse(raw).ok()?;
    let is_https = match parsed.scheme() {
        "https" => true,
        "http" => false,
        _ => return None,
    };
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    let host = parsed.host_str()?;
    if host.eq_ignore_ascii_case(PREFERRED_CDN_HOST) {
        Some((CdnHostRank::Preferred, is_https))
    } else if host.eq_ignore_ascii_case(FALLBACK_CDN_HOST) {
        Some((CdnHostRank::Fallback, is_https))
    } else {
        None
    }
}

pub(crate) fn is_allowed_cdn_url(parsed: &Url) -> bool {
    if !matches!(parsed.scheme(), "https" | "http") {
        return false;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    parsed.host_str().is_some_and(|host| {
        host.eq_ignore_ascii_case(PREFERRED_CDN_HOST)
            || host.eq_ignore_ascii_case(FALLBACK_CDN_HOST)
    })
}

pub(crate) fn is_allowed_redirect_url(parsed: &Url) -> bool {
    if is_allowed_cdn_url(parsed) || crate::gdk_backend::is_allowed_gdk_cdn_url(parsed) {
        return true;
    }
    if parsed.scheme() != "https" {
        return false;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    parsed.host_str().is_some_and(|host| {
        host.eq_ignore_ascii_case(WU_SOAP_HOST)
            || host.eq_ignore_ascii_case(VERSION_DB_HOST)
            || host.eq_ignore_ascii_case(RAYTH_CATALOG_HOST)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_x64_appx_from_guid_file_locations_using_xml_metadata() -> Result<()> {
        let xml = r#"<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope">
            <s:Body>
                <GetExtendedUpdateInfo2Response>
                    <GetExtendedUpdateInfo2Result>
                        <FileLocations>
                            <FileLocation>
                                <FileDigest>digest-blockmap=</FileDigest>
                                <Url>https://tlu.dl.delivery.mp.microsoft.com/filestreamingservice/files/11111111-1111-1111-1111-111111111111?P1=1&amp;P2=2</Url>
                            </FileLocation>
                            <FileLocation>
                                <FileDigest>digest-vclibs=</FileDigest>
                                <Url>https://tlu.dl.delivery.mp.microsoft.com/filestreamingservice/files/22222222-2222-2222-2222-222222222222?P1=1&amp;P2=2</Url>
                            </FileLocation>
                            <FileLocation>
                                <FileDigest>digest-arm64=</FileDigest>
                                <Url>https://tlu.dl.delivery.mp.microsoft.com/filestreamingservice/files/33333333-3333-3333-3333-333333333333?P1=1&amp;P2=2</Url>
                            </FileLocation>
                            <FileLocation>
                                <FileDigest>digest-x64=</FileDigest>
                                <Url>https://tlu.dl.delivery.mp.microsoft.com/filestreamingservice/files/44444444-4444-4444-4444-444444444444?P1=4&amp;P2=5</Url>
                            </FileLocation>
                            <FileLocation>
                                <FileDigest>digest-bundle=</FileDigest>
                                <Url>https://tlu.dl.delivery.mp.microsoft.com/filestreamingservice/files/55555555-5555-5555-5555-555555555555?P1=6&amp;P2=7</Url>
                            </FileLocation>
                        </FileLocations>
                        <NewUpdates>
                            <UpdateInfo>
                                <Xml>&lt;ExtendedProperties DefaultCulture=&quot;en-US&quot;/&gt;</Xml>
                            </UpdateInfo>
                            <UpdateInfo>
                                <Xml>&lt;Files&gt;&lt;File FileName=&quot;Microsoft.MinecraftUWP_1.21.51.1_x64__8wekyb3d8bbwe.appx.blockmap&quot; Digest=&quot;digest-blockmap=&quot;/&gt;&lt;File FileName=&quot;Microsoft.VCLibs.140.00_14.0.33519.0_x64__8wekyb3d8bbwe.appx&quot; Digest=&quot;digest-vclibs=&quot;/&gt;&lt;File FileName=&quot;Microsoft.MinecraftUWP_1.21.51.1_arm64__8wekyb3d8bbwe.appx&quot; Digest=&quot;digest-arm64=&quot;/&gt;&lt;File FileName=&quot;Microsoft.MinecraftUWP_1.21.51.1_x64__8wekyb3d8bbwe.appx&quot; Digest=&quot;digest-x64=&quot;/&gt;&lt;File FileName=&quot;Microsoft.MinecraftUWP_1.21.51.1_neutral__8wekyb3d8bbwe.appxbundle&quot; Digest=&quot;digest-bundle=&quot;/&gt;&lt;/Files&gt;</Xml>
                            </UpdateInfo>
                        </NewUpdates>
                    </GetExtendedUpdateInfo2Result>
                </GetExtendedUpdateInfo2Response>
            </s:Body>
        </s:Envelope>"#;

        let loc = parse_package_location_from_soap_response(xml)?;
        assert_eq!(
            loc.url,
            "https://tlu.dl.delivery.mp.microsoft.com/filestreamingservice/files/44444444-4444-4444-4444-444444444444?P1=4&P2=5"
        );
        assert_eq!(loc.file_digest_base64.as_deref(), Some("digest-x64="));
        Ok(())
    }
}
