use crate::ErrorKind;
use crate::state::offline_auth::{
    offline_player_uuid, validate_offline_username,
};
use crate::util::fetch::REQWEST_CLIENT;
use anyhow::Context;
use base64::Engine;
use base64::prelude::{BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD};
use chrono::{DateTime, Duration, TimeZone, Utc};
use dashmap::DashMap;
use heck::ToTitleCase;
use modrinth_app_analytics_sdk::types::enums::{
    MinecraftAuthErrorCode, MinecraftAuthStep as AnalyticsAuthStep,
};
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey, VerifyingKey};
use p256::elliptic_curve::Generate;
use p256::pkcs8::{DecodePrivateKey, EncodePrivateKey, LineEnding};
use rand::RngExt;
use reqwest::header::HeaderMap;
use reqwest::{Response, StatusCode};
use serde::de::DeserializeOwned;
use serde::ser::SerializeStruct;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::json;
use sha2::Digest;
use sqlx::Row;
use std::borrow::Cow;
use std::collections::HashMap;
use std::error::Error;
use std::future::Future;
use std::hash::{BuildHasherDefault, DefaultHasher};
use std::ops::Deref;
use std::sync::Arc;
use std::time::Instant;
use std::{io, iter};
use tokio::runtime::{Handle, RuntimeFlavor};
use tokio::sync::Mutex;
use tokio::task;
use url::Url;
use uuid::Uuid;

#[cfg(windows)]
const DPAPI_PREFIX: &str = "dpapi:v1:";

#[cfg(windows)]
pub(crate) fn encrypt_stored_secret(secret: &str) -> crate::Result<String> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
    };

    if secret.is_empty() || secret == "0" {
        return Ok(secret.to_string());
    }

    let bytes = secret.as_bytes();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(bytes.len())
            .context("stored secret exceeds DPAPI size limit")?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();

    let encrypted = unsafe {
        let result = CryptProtectData(
            &in_blob,
            windows_core::PCWSTR::null(),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        );
        let copied = if result.is_ok() && !out_blob.pbData.is_null() && out_blob.cbData > 0 {
            Some(
                std::slice::from_raw_parts(
                    out_blob.pbData,
                    out_blob.cbData as usize,
                )
                .to_vec(),
            )
        } else {
            None
        };
        if !out_blob.pbData.is_null() {
            let _ = LocalFree(Some(HLOCAL(out_blob.pbData.cast())));
        }
        match result {
            Ok(()) => copied.context("DPAPI returned an empty output buffer")?,
            Err(err) => {
                return Err(anyhow::anyhow!(
                    "Failed to protect stored secret with DPAPI: {err}"
                )
                .into());
            }
        }
    };

    Ok(format!("{DPAPI_PREFIX}{}", BASE64_STANDARD.encode(encrypted)))
}

#[cfg(windows)]
pub(crate) fn decrypt_stored_secret(stored: &str) -> String {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptUnprotectData,
    };

    if stored.is_empty() || stored == "0" {
        return stored.to_string();
    }

    let Some(encoded) = stored.strip_prefix(DPAPI_PREFIX) else {
        return stored.to_string();
    };
    let Ok(encrypted) = BASE64_STANDARD.decode(encoded) else {
        tracing::warn!("Failed to base64-decode DPAPI-protected stored secret");
        return String::new();
    };
    if encrypted.is_empty() {
        tracing::warn!("Stored DPAPI secret payload is empty");
        return String::new();
    }
    let Ok(cb_data) = u32::try_from(encrypted.len()) else {
        tracing::warn!("Stored DPAPI secret payload exceeds size limit");
        return String::new();
    };

    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: cb_data,
        pbData: encrypted.as_ptr().cast_mut(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();

    let decrypted = unsafe {
        let result = CryptUnprotectData(
            &in_blob,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        );
        let copied = if result.is_ok() && !out_blob.pbData.is_null() && out_blob.cbData > 0 {
            Some(
                std::slice::from_raw_parts(
                    out_blob.pbData,
                    out_blob.cbData as usize,
                )
                .to_vec(),
            )
        } else {
            if let Err(ref err) = result {
                tracing::warn!("Failed to decrypt DPAPI-protected stored secret: {err}");
            }
            None
        };
        if !out_blob.pbData.is_null() {
            let _ = LocalFree(Some(HLOCAL(out_blob.pbData.cast())));
        }
        copied
    };

    let Some(bytes) = decrypted else {
        return String::new();
    };
    String::from_utf8(bytes).unwrap_or_else(|_| {
        tracing::warn!("DPAPI-protected stored secret could not be decoded as UTF-8");
        String::new()
    })
}

#[cfg(not(windows))]
pub(crate) fn encrypt_stored_secret(secret: &str) -> crate::Result<String> {
    Ok(secret.to_string())
}

#[cfg(not(windows))]
pub(crate) fn decrypt_stored_secret(stored: &str) -> String {
    stored.to_string()
}

#[derive(Clone)]
pub struct RedactedBody(pub String);

impl std::fmt::Debug for RedactedBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[REDACTED]")
    }
}

#[derive(Debug, Clone, Copy)]
pub enum MinecraftAuthStep {
    GetDeviceToken,
    SisuAuthenticate,
    GetOAuthToken,
    RefreshOAuthToken,
    SisuAuthorize,
    XstsAuthorize,
    MinecraftToken,
    MinecraftEntitlements,
    MinecraftProfile,
}

#[derive(thiserror::Error, Debug)]
pub enum MinecraftAuthenticationError {
    #[error("Error reading public key during generation")]
    ReadingPublicKey,
    #[error("Failed to serialize private key to PEM: {0}")]
    PEMSerialize(#[from] p256::pkcs8::Error),
    #[error("Failed to serialize body to JSON during step {step:?}: {source}")]
    SerializeBody {
        step: MinecraftAuthStep,
        #[source]
        source: serde_json::Error,
    },
    #[error(
        "Failed to deserialize response to JSON during step {step:?}: {source}. Status Code: {status_code}"
    )]
    DeserializeResponse {
        step: MinecraftAuthStep,
        raw: RedactedBody,
        #[source]
        source: serde_json::Error,
        status_code: StatusCode,
    },
    #[error("Request failed during step {step:?}: {source}")]
    Request {
        step: MinecraftAuthStep,
        #[source]
        source: reqwest::Error,
    },
    #[error("Error reading XBOX Session ID header")]
    NoSessionId,
    #[error("Error reading user hash")]
    NoUserHash,
}

#[derive(Deserialize)]
struct OAuthErrorResponse {
    error: String,
}

#[derive(Deserialize)]
struct XboxErrorResponse {
    #[serde(rename = "XErr")]
    xerr: u64,
}

impl From<MinecraftAuthStep> for AnalyticsAuthStep {
    fn from(step: MinecraftAuthStep) -> Self {
        match step {
            MinecraftAuthStep::GetDeviceToken => Self::GetDeviceToken,
            MinecraftAuthStep::SisuAuthenticate => Self::SisuAuthenticate,
            MinecraftAuthStep::GetOAuthToken => Self::GetOAuthToken,
            MinecraftAuthStep::RefreshOAuthToken => Self::RefreshOAuthToken,
            MinecraftAuthStep::SisuAuthorize => Self::SisuAuthorize,
            MinecraftAuthStep::XstsAuthorize => Self::XstsAuthorize,
            MinecraftAuthStep::MinecraftToken => Self::MinecraftToken,
            MinecraftAuthStep::MinecraftEntitlements => {
                Self::MinecraftEntitlements
            }
            MinecraftAuthStep::MinecraftProfile => Self::MinecraftProfile,
        }
    }
}

impl MinecraftAuthenticationError {
    pub(crate) fn code(&self) -> &'static str {
        match self.error_code() {
            MinecraftAuthErrorCode::TokenExpired => {
                "minecraft_auth_token_expired"
            }
            MinecraftAuthErrorCode::ClockOutOfSync => {
                "minecraft_auth_clock_out_of_sync"
            }
            MinecraftAuthErrorCode::RateLimited => {
                "minecraft_auth_rate_limited"
            }
            MinecraftAuthErrorCode::ServiceUnavailable => {
                "minecraft_auth_service_unavailable"
            }
            MinecraftAuthErrorCode::ConnectionRefused => {
                "minecraft_auth_connection_refused"
            }
            MinecraftAuthErrorCode::Network => "minecraft_auth_network",
            MinecraftAuthErrorCode::AgeVerification => {
                "minecraft_auth_age_verification"
            }
            MinecraftAuthErrorCode::Banned => "minecraft_auth_banned",
            MinecraftAuthErrorCode::Restricted => "minecraft_auth_restricted",
            MinecraftAuthErrorCode::NoXboxProfile => {
                "minecraft_auth_no_xbox_profile"
            }
            MinecraftAuthErrorCode::TermsNotAccepted => {
                "minecraft_auth_terms_not_accepted"
            }
            MinecraftAuthErrorCode::RegionUnavailable => {
                "minecraft_auth_region_unavailable"
            }
            MinecraftAuthErrorCode::AdultVerification => {
                "minecraft_auth_adult_verification"
            }
            MinecraftAuthErrorCode::Underage => "minecraft_auth_underage",
            MinecraftAuthErrorCode::XstsRejected(_) => {
                "minecraft_auth_xsts_rejected"
            }
            MinecraftAuthErrorCode::OtherKnown(_)
            | MinecraftAuthErrorCode::OtherUnknown => "minecraft_auth_error",
        }
    }

    pub(crate) fn related_authentication_flow_step(
        &self,
    ) -> Option<MinecraftAuthStep> {
        match self {
            Self::SerializeBody { step, .. }
            | Self::DeserializeResponse { step, .. }
            | Self::Request { step, .. } => Some(*step),
            Self::ReadingPublicKey
            | Self::PEMSerialize(_)
            | Self::NoSessionId
            | Self::NoUserHash => None,
        }
    }

    pub(crate) fn error_code(&self) -> MinecraftAuthErrorCode {
        match self {
            Self::DeserializeResponse {
                step: MinecraftAuthStep::RefreshOAuthToken,
                ..
            } => MinecraftAuthErrorCode::TokenExpired,
            Self::DeserializeResponse {
                step: MinecraftAuthStep::SisuAuthenticate,
                ..
            } => MinecraftAuthErrorCode::ClockOutOfSync,
            Self::DeserializeResponse {
                step: MinecraftAuthStep::MinecraftToken,
                status_code: StatusCode::TOO_MANY_REQUESTS,
                ..
            } => MinecraftAuthErrorCode::RateLimited,
            Self::DeserializeResponse {
                step: MinecraftAuthStep::MinecraftToken,
                status_code,
                ..
            } if status_code.is_server_error() => {
                MinecraftAuthErrorCode::ServiceUnavailable
            }
            Self::Request { source, .. } if source.is_request() => {
                let connection_refused = iter::successors(
                    Some(source as &(dyn Error + 'static)),
                    |&error| error.source(),
                )
                .any(|error| {
                    error.downcast_ref::<io::Error>().is_some_and(|error| {
                        error.kind() == io::ErrorKind::ConnectionRefused
                    })
                });

                if connection_refused {
                    MinecraftAuthErrorCode::ConnectionRefused
                } else {
                    MinecraftAuthErrorCode::Network
                }
            }
            Self::DeserializeResponse { step, raw, .. } => {
                match serde_json::from_str::<XboxErrorResponse>(&raw.0)
                    .map(|response| response.xerr)
                {
                    Ok(2148916222) => MinecraftAuthErrorCode::AgeVerification,
                    Ok(2148916227) => MinecraftAuthErrorCode::Banned,
                    Ok(2148916229) => MinecraftAuthErrorCode::Restricted,
                    Ok(2148916233) => MinecraftAuthErrorCode::NoXboxProfile,
                    Ok(2148916234) => MinecraftAuthErrorCode::TermsNotAccepted,
                    Ok(2148916235) => MinecraftAuthErrorCode::RegionUnavailable,
                    Ok(2148916236 | 2148916237) => {
                        MinecraftAuthErrorCode::AdultVerification
                    }
                    Ok(2148916238) => MinecraftAuthErrorCode::Underage,
                    result
                        if matches!(step, MinecraftAuthStep::XstsAuthorize) =>
                    {
                        MinecraftAuthErrorCode::XstsRejected(result.ok())
                    }
                    Ok(num) => MinecraftAuthErrorCode::OtherKnown(num),
                    _ => MinecraftAuthErrorCode::OtherUnknown,
                }
            }
            _ => MinecraftAuthErrorCode::OtherUnknown,
        }
    }

    fn is_invalid_grant(&self) -> bool {
        matches!(
            self,
            Self::DeserializeResponse {
                step: MinecraftAuthStep::RefreshOAuthToken,
                raw,
                status_code: StatusCode::BAD_REQUEST,
                ..
            } if serde_json::from_str::<OAuthErrorResponse>(&raw.0)
                .is_ok_and(|response| response.error == "invalid_grant")
        )
    }

    fn is_transient(&self) -> bool {
        match self {
            Self::Request { .. } => true,
            Self::DeserializeResponse { status_code, .. } => {
                *status_code == StatusCode::TOO_MANY_REQUESTS
                    || status_code.is_server_error()
            }
            _ => false,
        }
    }
}

#[derive(Serialize, Deserialize, Debug)]
pub struct MinecraftLoginFlow {
    pub verifier: String,
    pub challenge: String,
    pub session_id: String,
    pub auth_request_uri: String,
}

#[tracing::instrument]
pub async fn login_begin(
    exec: impl sqlx::Executor<'_, Database = sqlx::Sqlite> + Copy,
) -> crate::Result<MinecraftLoginFlow> {
    let (pair, current_date) =
        DeviceTokenPair::refresh_and_get_device_token(Utc::now(), exec).await?;

    let verifier = generate_oauth_challenge();
    let result = sha2::Sha256::digest(&verifier);
    let challenge = BASE64_URL_SAFE_NO_PAD.encode(result);

    match sisu_authenticate(
        &pair.token.token,
        &challenge,
        &pair.key,
        current_date,
    )
    .await
    {
        Ok((session_id, redirect_uri)) => {
            return Ok(MinecraftLoginFlow {
                verifier,
                challenge,
                session_id,
                auth_request_uri: redirect_uri.value.msa_oauth_redirect,
            });
        }
        Err(err) => return Err(err.into()),
    }
}

#[tracing::instrument(skip_all)]
pub async fn login_finish(
    code: &str,
    flow: MinecraftLoginFlow,
    exec: impl sqlx::Executor<'_, Database = sqlx::Sqlite> + Copy,
) -> crate::Result<Credentials> {
    let (pair, _) =
        DeviceTokenPair::refresh_and_get_device_token(Utc::now(), exec).await?;

    let oauth_token = oauth_token(code, &flow.verifier).await?;
    let sisu_authorize = sisu_authorize(
        Some(&flow.session_id),
        &oauth_token.value.access_token,
        &pair.token.token,
        &pair.key,
        oauth_token.date,
    )
    .await?;

    let xbox_token = xsts_authorize(
        sisu_authorize.value,
        &pair.token.token,
        &pair.key,
        sisu_authorize.date,
    )
    .await?;
    let minecraft_token = minecraft_token(xbox_token.value).await?;

    minecraft_entitlements(&minecraft_token.access_token).await?;

    let mut credentials = Credentials {
        offline_profile: MinecraftProfile::default(),
        access_token: minecraft_token.access_token,
        refresh_token: oauth_token.value.refresh_token,
        expires: oauth_token.date
            + Duration::seconds(oauth_token.value.expires_in as i64),
        active: true,
        is_offline: false,
    };

    // During login, we need to fetch the online profile at least once to get the
    // player UUID and name to use for the offline profile, in order for that offline
    // profile to make sense. It's also important to modify the returned credentials
    // object, as otherwise continued usage of it will skip the profile cache due to
    // the dummy UUID
    let online_profile = credentials
        .online_profile()
        .await
        .ok_or(ErrorKind::NoMinecraftProfile)?;
    credentials.offline_profile = MinecraftProfile {
        id: online_profile.id,
        name: online_profile.name.clone(),
        ..credentials.offline_profile
    };

    credentials.upsert(exec).await?;

    Ok(credentials)
}

#[derive(Deserialize)]
pub struct Credentials {
    /// The offline profile of the user these credentials are for.
    ///
    /// Such a profile can only be relied upon to have a proper player UUID, which is
    /// never changed. A potentially stale username may be available, but no other data
    /// such as skins or capes is available.
    #[serde(rename = "profile")]
    pub offline_profile: MinecraftProfile,
    pub access_token: String,
    pub refresh_token: String,
    pub expires: DateTime<Utc>,
    pub active: bool,
    #[serde(default)]
    pub is_offline: bool,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("offline_profile", &self.offline_profile)
            .field("access_token", &"[REDACTED]")
            .field("refresh_token", &"[REDACTED]")
            .field("expires", &self.expires)
            .field("active", &self.active)
            .field("is_offline", &self.is_offline)
            .finish()
    }
}

/// An entry in the player profile cache, keyed by player UUID.
pub(super) enum ProfileCacheEntry {
    /// A cached profile that is valid, even though it may be stale.
    Hit(Arc<MinecraftProfile>),
    /// A negative profile fetch result due to an authentication error,
    /// from which we're recovering by holding off from repeatedly
    /// attempting to fetch the profile until the token is refreshed
    /// or some time has passed.
    AuthErrorBackoff {
        likely_expired_token: String,
        last_attempt: Instant,
    },
}

/// A thread-safe cache of online profiles, used to avoid fetching the
/// same profile multiple times as long as they don't get too stale.
///
/// The cache has to be static because credential objects are short lived
/// and disposable, and in the future several threads may be interested in
/// profile data.
pub(super) static PROFILE_CACHE: Mutex<
    HashMap<Uuid, ProfileCacheEntry, BuildHasherDefault<DefaultHasher>>,
> = Mutex::const_new(HashMap::with_hasher(BuildHasherDefault::new()));

const ONLINE_PROFILE_CACHE_MAX_AGE: std::time::Duration =
    std::time::Duration::from_secs(60);
const ONLINE_PROFILE_LIVE_STATE_MAX_AGE: std::time::Duration =
    std::time::Duration::from_secs(5);
const ONLINE_PROFILE_AUTH_ERROR_BACKOFF: std::time::Duration =
    std::time::Duration::from_secs(60);

#[derive(Debug, Clone, Copy)]
enum OnlineProfileCacheIntent {
    NormalRead,
    LiveStateRead,
    RefreshFromMojang,
}

impl OnlineProfileCacheIntent {
    fn max_age(self) -> std::time::Duration {
        match self {
            Self::NormalRead => ONLINE_PROFILE_CACHE_MAX_AGE,
            Self::LiveStateRead => ONLINE_PROFILE_LIVE_STATE_MAX_AGE,
            Self::RefreshFromMojang => std::time::Duration::ZERO,
        }
    }

    fn can_use_stale_on_fetch_error(self) -> bool {
        matches!(self, Self::LiveStateRead)
    }
}

struct RefreshedTokens {
    access_token: String,
    refresh_token: String,
    expires: DateTime<Utc>,
}

#[derive(Default)]
struct RefreshState {
    tokens: Option<RefreshedTokens>,
    transient_failure_at: Option<Instant>,
}

static REFRESH_STATES: Mutex<
    HashMap<Uuid, Arc<Mutex<RefreshState>>, BuildHasherDefault<DefaultHasher>>,
> = Mutex::const_new(HashMap::with_hasher(BuildHasherDefault::new()));

const REFRESH_TRANSIENT_FAILURE_BACKOFF: std::time::Duration =
    std::time::Duration::from_secs(30);

/// Whether a token expiring at `expires` should be refreshed now.
///
/// Uses a margin of 5 minutes to give e.g. Minecraft and potentially other
/// operations that depend on a fresh token 5 minutes to complete from now,
/// and deal with some classes of clock skew.
fn needs_refresh(expires: DateTime<Utc>) -> bool {
    expires <= Utc::now() + Duration::minutes(5)
}

impl Credentials {
    pub fn new_offline(username: &str) -> crate::Result<Self> {
        let valid_username = validate_offline_username(username)?;
        let id = offline_player_uuid(valid_username);
        Ok(Self {
            offline_profile: MinecraftProfile {
                id,
                name: valid_username.to_string(),
                ..MinecraftProfile::default()
            },
            access_token: "0".to_string(),
            refresh_token: String::new(),
            expires: Utc::now() + Duration::days(365 * 100),
            active: true,
            is_offline: true,
        })
    }

    /// Refreshes the authentication tokens for this user if they are expired, or
    /// very close to expiration.
    async fn refresh(
        &mut self,
        exec: impl sqlx::Executor<'_, Database = sqlx::Sqlite> + Copy,
    ) -> crate::Result<()> {
        if self.is_offline {
            return Ok(());
        }
        if !needs_refresh(self.expires) {
            return Ok(());
        }

        let state = Arc::clone(
            REFRESH_STATES
                .lock()
                .await
                .entry(self.offline_profile.id)
                .or_default(),
        );
        let mut state = state.lock().await;

        if let Some(tokens) = &state.tokens
            && !needs_refresh(tokens.expires)
        {
            self.access_token.clone_from(&tokens.access_token);
            self.refresh_token.clone_from(&tokens.refresh_token);
            self.expires = tokens.expires;
            return Ok(());
        }

        if state.transient_failure_at.is_some_and(|failed_at| {
            failed_at.elapsed() < REFRESH_TRANSIENT_FAILURE_BACKOFF
        }) {
            return Ok(());
        }

        match self.refresh_tokens(exec).await {
            Ok(()) => {
                state.tokens = Some(RefreshedTokens {
                    access_token: self.access_token.clone(),
                    refresh_token: self.refresh_token.clone(),
                    expires: self.expires,
                });
                state.transient_failure_at = None;
                Ok(())
            }
            Err(err) => {
                if err
                    .downcast_ref::<MinecraftAuthenticationError>()
                    .is_some_and(MinecraftAuthenticationError::is_transient)
                {
                    state.transient_failure_at = Some(Instant::now());
                }
                Err(err)
            }
        }
    }

    async fn refresh_tokens(
        &mut self,
        exec: impl sqlx::Executor<'_, Database = sqlx::Sqlite> + Copy,
    ) -> crate::Result<()> {
        let oauth_token = oauth_refresh(&self.refresh_token).await?;
        let (pair, current_date) =
            DeviceTokenPair::refresh_and_get_device_token(
                oauth_token.date,
                exec,
            )
            .await?;

        let sisu_authorize = sisu_authorize(
            None,
            &oauth_token.value.access_token,
            &pair.token.token,
            &pair.key,
            current_date,
        )
        .await?;

        let xbox_token = xsts_authorize(
            sisu_authorize.value,
            &pair.token.token,
            &pair.key,
            sisu_authorize.date,
        )
        .await?;

        let minecraft_token = minecraft_token(xbox_token.value).await?;

        self.access_token = minecraft_token.access_token;
        self.refresh_token = oauth_token.value.refresh_token;
        self.expires = oauth_token.date
            + Duration::seconds(oauth_token.value.expires_in as i64);

        self.upsert(exec).await?;

        Ok(())
    }

    /// Returns online profile data when the cached copy is still recent enough.
    #[tracing::instrument(skip(self))]
    pub async fn online_profile(&self) -> Option<Arc<MinecraftProfile>> {
        self.online_profile_with_cache_intent(
            OnlineProfileCacheIntent::NormalRead,
        )
        .await
    }

    /// Returns profile data recent enough for skin and cape state.
    ///
    /// Reuses a profile read from the last few seconds so opening the skins page
    /// does not send several identical Mojang requests.
    #[tracing::instrument(skip(self))]
    pub async fn online_profile_fresh(&self) -> Option<Arc<MinecraftProfile>> {
        self.online_profile_with_cache_intent(
            OnlineProfileCacheIntent::LiveStateRead,
        )
        .await
    }

    /// Fetches the online profile from Mojang after a skin or cape change.
    #[tracing::instrument(skip(self))]
    pub async fn refresh_online_profile(
        &self,
    ) -> Option<Arc<MinecraftProfile>> {
        self.online_profile_with_cache_intent(
            OnlineProfileCacheIntent::RefreshFromMojang,
        )
        .await
    }

    async fn online_profile_with_cache_intent(
        &self,
        cache_intent: OnlineProfileCacheIntent,
    ) -> Option<Arc<MinecraftProfile>> {
        if self.is_offline {
            return None;
        }
        let max_age = cache_intent.max_age();
        let stale_profile = {
            let mut profile_cache = PROFILE_CACHE.lock().await;
            let mut remove_cached_entry = false;

            let stale_profile = if let Some(cache_entry) =
                profile_cache.get(&self.offline_profile.id)
            {
                match cache_entry {
                    ProfileCacheEntry::Hit(profile)
                        if profile.is_fresh(max_age) =>
                    {
                        return Some(Arc::clone(profile));
                    }
                    ProfileCacheEntry::Hit(profile) => {
                        Some(Arc::clone(profile))
                    }
                    // Auth errors must be handled with a backoff strategy because it
                    // has been experimentally found that Mojang quickly rate limits
                    // the profile data endpoint on repeated attempts with bad auth
                    ProfileCacheEntry::AuthErrorBackoff {
                        likely_expired_token,
                        last_attempt,
                    } if &self.access_token != likely_expired_token
                        || Instant::now()
                            .saturating_duration_since(*last_attempt)
                            > ONLINE_PROFILE_AUTH_ERROR_BACKOFF =>
                    {
                        remove_cached_entry = true;
                        None
                    }
                    ProfileCacheEntry::AuthErrorBackoff { .. } => {
                        return None;
                    }
                }
            } else {
                None
            };

            if remove_cached_entry {
                profile_cache.remove(&self.offline_profile.id);
            }

            stale_profile
        };

        match minecraft_profile(&self.access_token).await {
            Ok(profile) => {
                let profile = Arc::new(profile);
                let cache_entry = ProfileCacheEntry::Hit(Arc::clone(&profile));

                let mut profile_cache = PROFILE_CACHE.lock().await;
                if self.offline_profile.id != profile.id {
                    profile_cache.remove(&self.offline_profile.id);
                }
                profile_cache.insert(profile.id, cache_entry);

                Some(profile)
            }
            Err(
                err @ MinecraftAuthenticationError::DeserializeResponse {
                    status_code: StatusCode::UNAUTHORIZED,
                    ..
                },
            ) => {
                tracing::warn!(
                    "Failed to fetch online profile for UUID {} likely due to stale credentials, backing off: {err}",
                    self.offline_profile.id
                );

                let mut profile_cache = PROFILE_CACHE.lock().await;
                profile_cache.insert(
                    self.offline_profile.id,
                    ProfileCacheEntry::AuthErrorBackoff {
                        likely_expired_token: self.access_token.clone(),
                        last_attempt: Instant::now(),
                    },
                );

                None
            }
            Err(err) => {
                tracing::warn!(
                    "Failed to fetch online profile for UUID {}: {err}",
                    self.offline_profile.id
                );

                if cache_intent.can_use_stale_on_fetch_error() {
                    stale_profile
                } else {
                    None
                }
            }
        }
    }

    /// Attempts to fetch the online profile for this user if possible, and if that fails
    /// falls back to the known offline profile data.
    ///
    /// See also the [`online_profile`](Self::online_profile) method.
    pub async fn maybe_online_profile(
        &self,
    ) -> MaybeOnlineMinecraftProfile<'_> {
        let online_profile = self.online_profile().await;
        online_profile.map_or_else(
            || MaybeOnlineMinecraftProfile::Offline(&self.offline_profile),
            MaybeOnlineMinecraftProfile::Online,
        )
    }

    /// Like [`get_active`](Self::get_active), but enforces credentials to be
    /// successfully refreshed unless the failure is transient, such as the
    /// network being unreachable or Mojang rate limiting the refresh.
    #[tracing::instrument]
    pub async fn get_default_credential(
        exec: impl sqlx::Executor<'_, Database = sqlx::Sqlite> + Copy,
    ) -> crate::Result<Option<Credentials>> {
        let credentials = Self::get_active(exec).await?;

        if let Some(mut creds) = credentials {
            let res = creds.refresh(exec).await;

            match res {
                Ok(_) => Ok(Some(creds)),
                Err(err) => {
                    let auth_error =
                        err.downcast_ref::<MinecraftAuthenticationError>();

                    if auth_error
                        .is_some_and(MinecraftAuthenticationError::is_transient)
                    {
                        return Ok(Some(creds));
                    }

                    if auth_error.is_some_and(|error| error.is_invalid_grant())
                    {
                        Self::remove(creds.offline_profile.id, exec).await?;

                        if let Some((_, mut user)) =
                            Self::get_all(exec).await?.into_iter().next()
                        {
                            user.active = true;
                            user.upsert(exec).await?;
                        }

                        return Ok(None);
                    }

                    Err(err)
                }
            }
        } else {
            Ok(None)
        }
    }

    /// Fetches the currently selected credentials from the database without
    /// refreshing them.
    pub async fn get_active(
        exec: impl sqlx::Executor<'_, Database = sqlx::Sqlite> + Copy,
    ) -> crate::Result<Option<Self>> {
        let res = sqlx::query(
            "
            SELECT
                uuid, active, username, access_token, refresh_token, expires, is_offline
            FROM minecraft_users
            WHERE active = TRUE
            ",
        )
        .fetch_optional(exec)
        .await?;

        Ok(match res {
            Some(x) => {
                let uuid_str: String = x.try_get("uuid")?;
                let active: i64 = x.try_get("active")?;
                let username: String = x.try_get("username")?;
                let access_token = decrypt_stored_secret(
                    &x.try_get::<String, _>("access_token")?,
                );
                let refresh_token = decrypt_stored_secret(
                    &x.try_get::<String, _>("refresh_token")?,
                );
                let expires: i64 = x.try_get("expires")?;
                let is_offline: i64 = x.try_get("is_offline")?;
                Some(Self {
                    offline_profile: MinecraftProfile {
                        id: Uuid::parse_str(&uuid_str).unwrap_or_default(),
                        name: username,
                        ..MinecraftProfile::default()
                    },
                    access_token,
                    refresh_token,
                    expires: Utc
                        .timestamp_opt(expires, 0)
                        .single()
                        .unwrap_or_else(Utc::now),
                    active: active == 1,
                    is_offline: is_offline == 1,
                })
            }
            None => None,
        })
    }

    pub async fn get_all(
        exec: impl sqlx::Executor<'_, Database = sqlx::Sqlite> + Copy,
    ) -> crate::Result<DashMap<Uuid, Self>> {
        let rows = sqlx::query(
            "
            SELECT
                uuid, active, username, access_token, refresh_token, expires, is_offline
            FROM minecraft_users
            ",
        )
        .fetch_all(exec)
        .await?;

        let acc = DashMap::new();
        for x in rows {
            let uuid_str: String = x.try_get("uuid")?;
            let active: i64 = x.try_get("active")?;
            let username: String = x.try_get("username")?;
            let access_token = decrypt_stored_secret(
                &x.try_get::<String, _>("access_token")?,
            );
            let refresh_token = decrypt_stored_secret(
                &x.try_get::<String, _>("refresh_token")?,
            );
            let expires: i64 = x.try_get("expires")?;
            let is_offline: i64 = x.try_get("is_offline")?;
            let uuid = Uuid::parse_str(&uuid_str).unwrap_or_default();
            let mut credentials = Self {
                offline_profile: MinecraftProfile {
                    id: uuid,
                    name: username,
                    ..MinecraftProfile::default()
                },
                access_token,
                refresh_token,
                expires: Utc
                    .timestamp_opt(expires, 0)
                    .single()
                    .unwrap_or_else(Utc::now),
                active: active == 1,
                is_offline: is_offline == 1,
            };
            if !credentials.is_offline {
                credentials.refresh(exec).await.ok();
            }
            acc.insert(uuid, credentials);
        }

        Ok(acc)
    }

    pub async fn upsert(
        &self,
        exec: impl sqlx::Executor<'_, Database = sqlx::Sqlite> + Copy,
    ) -> crate::Result<()> {
        let profile = self.maybe_online_profile().await;
        let expires = self.expires.timestamp();
        let uuid = profile.id.as_hyphenated().to_string();
        let active = i64::from(self.active);
        let is_offline = i64::from(self.is_offline);
        let access_token = encrypt_stored_secret(&self.access_token)?;
        let refresh_token = encrypt_stored_secret(&self.refresh_token)?;

        if self.active {
            sqlx::query(
                "
                UPDATE minecraft_users
                SET active = FALSE
                ",
            )
            .execute(exec)
            .await?;
        }

        sqlx::query(
            "
            INSERT INTO minecraft_users (uuid, active, username, access_token, refresh_token, expires, is_offline)
            VALUES ($1, $2, $3, $4, $5, $6, $7)
            ON CONFLICT (uuid) DO UPDATE SET
                active = $2,
                username = $3,
                access_token = $4,
                refresh_token = $5,
                expires = $6,
                is_offline = $7
            ",
        )
        .bind(&uuid)
        .bind(active)
        .bind(&profile.name)
        .bind(&access_token)
        .bind(&refresh_token)
        .bind(expires)
        .bind(is_offline)
        .execute(exec)
        .await?;

        Ok(())
    }

    pub async fn remove(
        uuid: Uuid,
        exec: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    ) -> crate::Result<()> {
        let uuid = uuid.as_hyphenated().to_string();

        sqlx::query!(
            "
            DELETE FROM minecraft_users WHERE uuid = $1
            ",
            uuid,
        )
        .execute(exec)
        .await?;

        Ok(())
    }
}

impl Serialize for Credentials {
    fn serialize<S: Serializer>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let profile = if self.is_offline {
            MaybeOnlineMinecraftProfile::Offline(&self.offline_profile)
        } else {
            match Handle::try_current().ok() {
                Some(runtime)
                    if runtime.runtime_flavor()
                        == RuntimeFlavor::CurrentThread =>
                {
                    runtime.block_on(self.maybe_online_profile())
                }
                Some(runtime) => task::block_in_place(|| {
                    runtime.block_on(self.maybe_online_profile())
                }),
                None => tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_or_else(
                        |_| {
                            MaybeOnlineMinecraftProfile::Offline(
                                &self.offline_profile,
                            )
                        },
                        |runtime| runtime.block_on(self.maybe_online_profile()),
                    ),
            }
        };

        let mut ser = serializer.serialize_struct("Credentials", 4)?;
        ser.serialize_field("profile", &*profile)?;
        ser.serialize_field("expires", &self.expires)?;
        ser.serialize_field("active", &self.active)?;
        ser.serialize_field("is_offline", &self.is_offline)?;
        ser.end()
    }
}

pub struct DeviceTokenPair {
    pub token: DeviceToken,
    pub key: DeviceTokenKey,
}

impl DeviceTokenPair {
    #[tracing::instrument(skip(exec))]
    async fn refresh_and_get_device_token(
        current_date: DateTime<Utc>,
        exec: impl sqlx::Executor<'_, Database = sqlx::Sqlite> + Copy,
    ) -> crate::Result<(Self, DateTime<Utc>)> {
        let pair = Self::get(exec).await?;

        if let Some(mut pair) = pair {
            if pair.token.not_after > current_date {
                Ok((pair, current_date))
            } else {
                let res = device_token(&pair.key, current_date).await?;

                pair.token = res.value;
                pair.upsert(exec).await?;

                Ok((pair, res.date))
            }
        } else {
            let key = generate_key()?;
            let res = device_token(&key, current_date).await?;

            let pair = Self {
                key,
                token: res.value,
            };

            pair.upsert(exec).await?;

            Ok((pair, res.date))
        }
    }

    async fn get(
        exec: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    ) -> crate::Result<Option<Self>> {
        let res = sqlx::query!(
            r#"
            SELECT
                uuid, private_key, x, y, issue_instant, not_after, token, json(display_claims) as "display_claims!: serde_json::Value"
            FROM minecraft_device_tokens
            "#
        )
            .fetch_optional(exec)
            .await?;

        if let Some(x) = res {
            let private_key_pem = decrypt_stored_secret(&x.private_key);
            let token = decrypt_stored_secret(&x.token);
            if let Ok(uuid) = Uuid::parse_str(&x.uuid)
                && let Ok(private_key) =
                    SigningKey::from_pkcs8_pem(&private_key_pem)
            {
                return Ok(Some(Self {
                    token: DeviceToken {
                        issue_instant: Utc
                            .timestamp_opt(x.issue_instant, 0)
                            .single()
                            .unwrap_or_else(Utc::now),
                        not_after: Utc
                            .timestamp_opt(x.not_after, 0)
                            .single()
                            .unwrap_or_else(Utc::now),
                        token,
                        display_claims: serde_json::from_value(
                            x.display_claims,
                        )
                        .unwrap_or_default(),
                    },
                    key: DeviceTokenKey {
                        id: uuid,
                        key: private_key,
                        x: x.x,
                        y: x.y,
                    },
                }));
            }
        }

        Ok(None)
    }

    pub async fn upsert(
        &self,
        exec: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    ) -> crate::Result<()> {
        let uuid = self.key.id.as_hyphenated().to_string();
        let issue_instant = self.token.issue_instant.timestamp();
        let not_after = self.token.not_after.timestamp();
        let key = encrypt_stored_secret(
            &self
                .key
                .key
                .to_pkcs8_pem(LineEnding::default())
                .map_err(MinecraftAuthenticationError::PEMSerialize)?,
        )?;
        let token = encrypt_stored_secret(&self.token.token)?;
        let display_claims = serde_json::to_string(&self.token.display_claims)?;

        sqlx::query!(
            "
            INSERT INTO minecraft_device_tokens (id, uuid, private_key, x, y, issue_instant, not_after, token, display_claims)
            VALUES (0, $1, $2, $3, $4, $5, $6, $7, $8)
            ON CONFLICT (id) DO UPDATE SET
                uuid = $1,
                private_key = $2,
                x = $3,
                y = $4,
                issue_instant = $5,
                not_after = $6,
                token = $7,
                display_claims = jsonb($8)
            ",
            uuid,
            key,
            self.key.x,
            self.key.y,
            issue_instant,
            not_after,
            token,
            display_claims,
        )
            .execute(exec)
            .await?;

        Ok(())
    }
}

const MICROSOFT_CLIENT_ID: &str = "00000000402b5328";
const AUTH_REPLY_URL: &str = "https://login.live.com/oauth20_desktop.srf";
const REQUESTED_SCOPE: &str = "service::user.auth.xboxlive.com::MBI_SSL";
pub const MINECRAFT_SERVICES_USER_AGENT: &str =
    "Modrinth App (support@modrinth.com; https://modrinth.com/app)";

pub struct RequestWithDate<T> {
    pub date: DateTime<Utc>,
    pub value: T,
}

// flow steps
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "PascalCase")]
pub struct DeviceToken {
    pub issue_instant: DateTime<Utc>,
    pub not_after: DateTime<Utc>,
    pub token: String,
    pub display_claims: HashMap<String, serde_json::Value>,
}

#[tracing::instrument(skip_all)]
pub async fn device_token(
    key: &DeviceTokenKey,
    current_date: DateTime<Utc>,
) -> Result<RequestWithDate<DeviceToken>, MinecraftAuthenticationError> {
    let res = send_signed_request(
        None,
        "https://device.auth.xboxlive.com/device/authenticate",
        "/device/authenticate",
        json!({
            "Properties": {
                "AuthMethod": "ProofOfPossession",
                "Id": format!("{{{}}}", key.id.to_string().to_uppercase()),
                "DeviceType": "Win32",
                "Version": "10.16.0",
                "ProofKey": {
                    "kty": "EC",
                    "x": key.x,
                    "y": key.y,
                    "crv": "P-256",
                    "alg": "ES256",
                    "use": "sig"
                }
            },
            "RelyingParty": "http://auth.xboxlive.com",
            "TokenType": "JWT"

        }),
        key,
        MinecraftAuthStep::GetDeviceToken,
        current_date,
    )
    .await?;

    Ok(RequestWithDate {
        date: res.current_date,
        value: res.body,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RedirectUri {
    pub msa_oauth_redirect: String,
}

#[tracing::instrument(skip_all)]
async fn sisu_authenticate(
    token: &str,
    challenge: &str,
    key: &DeviceTokenKey,
    current_date: DateTime<Utc>,
) -> Result<(String, RequestWithDate<RedirectUri>), MinecraftAuthenticationError>
{
    let res = send_signed_request::<RedirectUri>(
        None,
        "https://sisu.xboxlive.com/authenticate",
        "/authenticate",
        json!({
          "AppId": MICROSOFT_CLIENT_ID,
          "DeviceToken": token,
          "Offers": [
            REQUESTED_SCOPE
          ],
          "Query": {
            "code_challenge": challenge,
            "code_challenge_method": "S256",
            "state": generate_oauth_challenge(),
            "prompt": "select_account"
          },
          "RedirectUri": AUTH_REPLY_URL,
          "Sandbox": "RETAIL",
          "TokenType": "code",
          "TitleId": "1794566092",
        }),
        key,
        MinecraftAuthStep::SisuAuthenticate,
        current_date,
    )
    .await?;

    let session_id = res
        .headers
        .get("X-SessionId")
        .and_then(|x| x.to_str().ok())
        .ok_or(MinecraftAuthenticationError::NoSessionId)?
        .to_string();

    Ok((
        session_id,
        RequestWithDate {
            date: res.current_date,
            value: res.body,
        },
    ))
}

#[derive(Deserialize)]
struct OAuthToken {
    // pub token_type: String,
    pub expires_in: u64,
    // pub scope: String,
    pub access_token: String,
    pub refresh_token: String,
    // pub user_id: String,
    // pub foci: String,
}

#[tracing::instrument(skip_all)]
async fn oauth_token(
    code: &str,
    verifier: &str,
) -> Result<RequestWithDate<OAuthToken>, MinecraftAuthenticationError> {
    let mut query = HashMap::new();
    query.insert("client_id", MICROSOFT_CLIENT_ID);
    query.insert("code", code);
    query.insert("code_verifier", verifier);
    query.insert("grant_type", "authorization_code");
    query.insert("redirect_uri", AUTH_REPLY_URL);
    query.insert("scope", REQUESTED_SCOPE);

    let res = auth_retry(|| {
        REQWEST_CLIENT
            .post("https://login.live.com/oauth20_token.srf")
            .header("Accept", "application/json")
            .form(&query)
            .send()
    })
    .await
    .map_err(|source| MinecraftAuthenticationError::Request {
        source,
        step: MinecraftAuthStep::GetOAuthToken,
    })?;

    let status = res.status();
    let current_date = get_date_header(res.headers());
    let text = res.text().await.map_err(|source| {
        MinecraftAuthenticationError::Request {
            source,
            step: MinecraftAuthStep::GetOAuthToken,
        }
    })?;

    let body = serde_json::from_str(&text).map_err(|source| {
        MinecraftAuthenticationError::DeserializeResponse {
            source,
            raw: RedactedBody(text),
            step: MinecraftAuthStep::GetOAuthToken,
            status_code: status,
        }
    })?;

    Ok(RequestWithDate {
        date: current_date,
        value: body,
    })
}

#[tracing::instrument(skip_all)]
async fn oauth_refresh(
    refresh_token: &str,
) -> Result<RequestWithDate<OAuthToken>, MinecraftAuthenticationError> {
    let mut query = HashMap::new();
    query.insert("client_id", MICROSOFT_CLIENT_ID);
    query.insert("refresh_token", refresh_token);
    query.insert("grant_type", "refresh_token");
    query.insert("redirect_uri", AUTH_REPLY_URL);
    query.insert("scope", REQUESTED_SCOPE);

    let res = auth_retry(|| {
        REQWEST_CLIENT
            .post("https://login.live.com/oauth20_token.srf")
            .header("Accept", "application/json")
            .form(&query)
            .send()
    })
    .await
    .map_err(|source| MinecraftAuthenticationError::Request {
        source,
        step: MinecraftAuthStep::RefreshOAuthToken,
    })?;

    let status = res.status();
    let current_date = get_date_header(res.headers());
    let text = res.text().await.map_err(|source| {
        MinecraftAuthenticationError::Request {
            source,
            step: MinecraftAuthStep::RefreshOAuthToken,
        }
    })?;

    let body = serde_json::from_str(&text).map_err(|source| {
        MinecraftAuthenticationError::DeserializeResponse {
            source,
            raw: RedactedBody(text),
            step: MinecraftAuthStep::RefreshOAuthToken,
            status_code: status,
        }
    })?;

    Ok(RequestWithDate {
        date: current_date,
        value: body,
    })
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "PascalCase")]
struct SisuAuthorize {
    // pub authorization_token: DeviceToken,
    // pub device_token: String,
    // pub sandbox: String,
    pub title_token: DeviceToken,
    pub user_token: DeviceToken,
    // pub web_page: String,
}

#[tracing::instrument(skip_all)]
async fn sisu_authorize(
    session_id: Option<&str>,
    access_token: &str,
    device_token: &str,
    key: &DeviceTokenKey,
    current_date: DateTime<Utc>,
) -> Result<RequestWithDate<SisuAuthorize>, MinecraftAuthenticationError> {
    let res = send_signed_request(
        None,
        "https://sisu.xboxlive.com/authorize",
        "/authorize",
        json!({
            "AccessToken": format!("t={access_token}"),
            "AppId": MICROSOFT_CLIENT_ID,
            "DeviceToken": device_token,
            "ProofKey": {
                "kty": "EC",
                "x": key.x,
                "y": key.y,
                "crv": "P-256",
                "alg": "ES256",
                "use": "sig"
            },
            "Sandbox": "RETAIL",
            "SessionId": session_id,
            "SiteName": "user.auth.xboxlive.com",
            "RelyingParty": "http://xboxlive.com",
            "UseModernGamertag": true
        }),
        key,
        MinecraftAuthStep::SisuAuthorize,
        current_date,
    )
    .await?;

    Ok(RequestWithDate {
        date: res.current_date,
        value: res.body,
    })
}

#[tracing::instrument(skip_all)]
async fn xsts_authorize(
    authorize: SisuAuthorize,
    device_token: &str,
    key: &DeviceTokenKey,
    current_date: DateTime<Utc>,
) -> Result<RequestWithDate<DeviceToken>, MinecraftAuthenticationError> {
    let res = send_signed_request(
        None,
        "https://xsts.auth.xboxlive.com/xsts/authorize",
        "/xsts/authorize",
        json!({
            "RelyingParty": "rp://api.minecraftservices.com/",
            "TokenType": "JWT",
            "Properties": {
                "SandboxId": "RETAIL",
                "UserTokens": [authorize.user_token.token],
                "DeviceToken": device_token,
                "TitleToken": authorize.title_token.token,
            },
        }),
        key,
        MinecraftAuthStep::XstsAuthorize,
        current_date,
    )
    .await?;

    Ok(RequestWithDate {
        date: res.current_date,
        value: res.body,
    })
}

#[derive(Deserialize)]
struct MinecraftToken {
    // pub username: String,
    pub access_token: String,
    // pub token_type: String,
    // pub expires_in: u64,
}

#[tracing::instrument(skip_all)]
async fn minecraft_token(
    token: DeviceToken,
) -> Result<MinecraftToken, MinecraftAuthenticationError> {
    let uhs = token
        .display_claims
        .get("xui")
        .and_then(|x| x.get(0))
        .and_then(|x| x.get("uhs"))
        .and_then(|x| x.as_str().map(String::from))
        .ok_or(MinecraftAuthenticationError::NoUserHash)?;

    let token = token.token;

    let res = auth_retry(|| {
        REQWEST_CLIENT
            .post("https://api.minecraftservices.com/launcher/login")
            .header("Accept", "application/json")
            .header("User-Agent", MINECRAFT_SERVICES_USER_AGENT)
            .json(&json!({
                "platform": "PC_LAUNCHER",
                "xtoken": format!("XBL3.0 x={uhs};{token}"),
            }))
            .send()
    })
    .await
    .map_err(|source| MinecraftAuthenticationError::Request {
        source,
        step: MinecraftAuthStep::MinecraftToken,
    })?;

    let status = res.status();
    let text = res.text().await.map_err(|source| {
        MinecraftAuthenticationError::Request {
            source,
            step: MinecraftAuthStep::MinecraftToken,
        }
    })?;

    serde_json::from_str(&text).map_err(|source| {
        MinecraftAuthenticationError::DeserializeResponse {
            source,
            raw: RedactedBody(text),
            step: MinecraftAuthStep::MinecraftToken,
            status_code: status,
        }
    })
}

#[derive(
    sqlx::Type, Deserialize, Serialize, Debug, Copy, Clone, PartialEq, Eq,
)]
#[serde(rename_all = "UPPERCASE")]
#[sqlx(rename_all = "UPPERCASE")]
pub enum MinecraftSkinVariant {
    /// The classic player model, with arms that are 4 pixels wide.
    Classic,
    /// The slim player model, with arms that are 3 pixels wide.
    Slim,
    /// The player model is unknown.
    #[serde(other)]
    Unknown, // Defensive handling of unexpected Mojang API return values to
             // prevent breaking the entire profile parsing
}

#[derive(Deserialize, Serialize, Debug, Copy, Clone, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub enum MinecraftCharacterExpressionState {
    /// This expression is selected for being displayed ingame.
    ///
    /// At the moment, at most one expression can be selected at a time.
    Active,
    /// This expression is not selected for being displayed ingame.
    Inactive,
    /// The expression selection status is unknown.
    #[serde(other)]
    Unknown, // Defensive handling of unexpected Mojang API return values to
             // prevent breaking the entire profile parsing
}

#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct MinecraftSkin {
    /// The UUID of this skin object.
    ///
    /// As of 2025-04-08, in the production Mojang profile endpoint this UUID
    /// changes every time the player changes their skin, even if the skin
    /// texture is the same as before.
    pub id: Uuid,
    /// The selection state of the skin.
    ///
    /// As of 2025-04-08, in the production Mojang profile endpoint this
    /// is always `ACTIVE`, as only a single skin representing the current
    /// skin is returned.
    pub state: MinecraftCharacterExpressionState,
    /// The URL to the skin texture.
    ///
    /// As of 2025-04-08, in the production Mojang profile endpoint the file
    /// name for this URL is a hash of the skin texture, so that different
    /// players using the same skin texture will share a texture URL.
    pub url: Arc<Url>,
    /// A hash of the skin texture.
    ///
    /// As of 2025-04-08, in the production Mojang profile endpoint this
    /// is always set and the same as the file name of the skin texture URL.
    #[serde(
        default, // Defensive handling of unexpected Mojang API return values to
                 // prevent breaking the entire profile parsing
        rename = "textureKey"
    )]
    pub texture_key: Option<Arc<str>>,
    /// The player model variant this skin is for.
    pub variant: MinecraftSkinVariant,
    /// User-friendly name for the skin.
    ///
    /// As of 2025-04-08, in the production Mojang profile endpoint this is
    /// only set if the player has not set a custom skin, and this skin object
    /// is therefore the default skin for the player's UUID.
    #[serde(
        default,
        rename = "alias",
        deserialize_with = "normalize_skin_alias_case"
    )]
    pub name: Option<String>,
}

impl MinecraftSkin {
    /// Robustly computes the texture key for this skin, falling back to its
    /// URL file name and finally to the skin UUID when necessary.
    pub fn texture_key(&self) -> Arc<str> {
        self.texture_key.as_ref().cloned().unwrap_or_else(|| {
            self.url
                .path_segments()
                .and_then(|mut path_segments| {
                    path_segments.next_back().map(String::from)
                })
                .unwrap_or_else(|| self.id.as_simple().to_string())
                .into()
        })
    }
}

fn normalize_skin_alias_case<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    // Skin aliases have been spotted to be returned in all caps, so make sure
    // they are normalized to a prettier title case
    Ok(<Option<Cow<'_, str>>>::deserialize(deserializer)?
        .map(|alias| alias.to_title_case()))
}

#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct MinecraftCape {
    /// The UUID of the cape.
    pub id: Uuid,
    /// The selection state of the cape.
    pub state: MinecraftCharacterExpressionState,
    /// The URL to the cape texture.
    pub url: Arc<Url>,
    /// The user-friendly name for the cape.
    #[serde(rename = "alias")]
    pub name: Arc<str>,
}

#[derive(Deserialize, Serialize, Debug, Default, Clone)]
pub struct MinecraftProfile {
    /// The UUID of the player.
    #[serde(default)]
    pub id: Uuid,
    /// The username of the player.
    pub name: String,
    /// The skins the player is known to have.
    ///
    /// As of 2025-04-08, in the production Mojang profile endpoint every
    /// player has a single skin.
    pub skins: Vec<MinecraftSkin>,
    /// The capes the player is known to have.
    pub capes: Vec<MinecraftCape>,
    /// The instant when the profile was fetched. See also [Self::is_fresh].
    #[serde(skip)]
    pub fetch_time: Option<Instant>,
}

impl MinecraftProfile {
    /// Checks whether the profile data is fresh (i.e., highly likely to be
    /// up-to-date because it was fetched recently) or stale. If it is not
    /// known when this profile data has been fetched from Mojang servers (i.e.,
    /// `fetch_time` is `None`), the profile is considered stale.
    ///
    /// This can be used to determine if the profile data should be fetched again
    /// from the Mojang API: the vanilla launcher was seen refreshing profile
    /// data every 60 seconds when re-entering the skin selection screen, and
    /// external applications may change this data at any time.
    fn is_fresh(&self, max_age: std::time::Duration) -> bool {
        self.fetch_time.is_some_and(|last_profile_fetch_time| {
            Instant::now().saturating_duration_since(last_profile_fetch_time)
                < max_age
        })
    }

    /// Returns the currently selected skin for this profile.
    pub fn current_skin(&self) -> crate::Result<&MinecraftSkin> {
        self.skins
            .iter()
            .find(|skin| {
                skin.state == MinecraftCharacterExpressionState::Active
            })
            // There should always be one active skin, even when the player uses their default skin
            .context("no active skin found")
    }

    /// Returns the currently selected cape for this profile.
    pub fn current_cape(&self) -> Option<&MinecraftCape> {
        self.capes.iter().find(|cape| {
            cape.state == MinecraftCharacterExpressionState::Active
        })
    }
}

pub enum MaybeOnlineMinecraftProfile<'profile> {
    /// An online profile, fetched from the Mojang API.
    Online(Arc<MinecraftProfile>),
    /// An offline profile, which has not been fetched from the Mojang API.
    Offline(&'profile MinecraftProfile),
}

impl Deref for MaybeOnlineMinecraftProfile<'_> {
    type Target = MinecraftProfile;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Online(profile) => profile,
            Self::Offline(profile) => profile,
        }
    }
}

#[tracing::instrument(skip_all)]
async fn minecraft_profile(
    token: &str,
) -> Result<MinecraftProfile, MinecraftAuthenticationError> {
    let res = auth_retry(|| {
        REQWEST_CLIENT
            .get("https://api.minecraftservices.com/minecraft/profile")
            .header("Accept", "application/json")
            .header("User-Agent", MINECRAFT_SERVICES_USER_AGENT)
            .bearer_auth(token)
            // Profiles may be refreshed periodically in response to user actions,
            // so we want each refresh to be fast
            .timeout(std::time::Duration::from_secs(10))
            .send()
    })
    .await
    .map_err(|source| MinecraftAuthenticationError::Request {
        source,
        step: MinecraftAuthStep::MinecraftProfile,
    })?;

    let status = res.status();
    let text = res.text().await.map_err(|source| {
        MinecraftAuthenticationError::Request {
            source,
            step: MinecraftAuthStep::MinecraftProfile,
        }
    })?;

    let mut profile =
        serde_json::from_str::<MinecraftProfile>(&text).map_err(|source| {
            MinecraftAuthenticationError::DeserializeResponse {
                source,
                raw: RedactedBody(text),
                step: MinecraftAuthStep::MinecraftProfile,
                status_code: status,
            }
        })?;
    profile.fetch_time = Some(Instant::now());

    tracing::debug!(
        "Successfully fetched Minecraft profile for {}",
        profile.name
    );

    Ok(profile)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MinecraftEntitlements {}

#[tracing::instrument(skip_all)]
async fn minecraft_entitlements(
    token: &str,
) -> Result<MinecraftEntitlements, MinecraftAuthenticationError> {
    let res = auth_retry(|| {
		REQWEST_CLIENT
			.get(format!("https://api.minecraftservices.com/entitlements/license?requestId={}", Uuid::new_v4()))
			.header("Accept", "application/json")
			.header("User-Agent", MINECRAFT_SERVICES_USER_AGENT)
			.bearer_auth(token)
			.send()
	})
    .await.map_err(|source| MinecraftAuthenticationError::Request { source, step: MinecraftAuthStep::MinecraftEntitlements })?;

    let status = res.status();
    let text = res.text().await.map_err(|source| {
        MinecraftAuthenticationError::Request {
            source,
            step: MinecraftAuthStep::MinecraftEntitlements,
        }
    })?;

    serde_json::from_str(&text).map_err(|source| {
        MinecraftAuthenticationError::DeserializeResponse {
            source,
            raw: RedactedBody(text),
            step: MinecraftAuthStep::MinecraftEntitlements,
            status_code: status,
        }
    })
}

// auth utils
#[tracing::instrument(skip(reqwest_request))]
async fn auth_retry<F>(
    reqwest_request: impl Fn() -> F,
) -> Result<reqwest::Response, reqwest::Error>
where
    F: Future<Output = Result<Response, reqwest::Error>>,
{
    const RETRY_COUNT: usize = 5; // Does command 9 times
    const RETRY_WAIT: std::time::Duration =
        std::time::Duration::from_millis(250);

    let mut resp = reqwest_request().await;
    for i in 0..RETRY_COUNT {
        match &resp {
            Ok(_) => {
                break;
            }
            Err(err) => {
                if err.is_connect() || err.is_timeout() {
                    if i < RETRY_COUNT - 1 {
                        tracing::debug!(
                            "Request failed with connect error, retrying...",
                        );
                        tokio::time::sleep(RETRY_WAIT).await;
                        resp = reqwest_request().await;
                    } else {
                        break;
                    }
                }
            }
        }
    }

    resp
}

pub struct DeviceTokenKey {
    pub id: Uuid,
    pub key: SigningKey,
    pub x: String,
    pub y: String,
}

#[tracing::instrument]
fn generate_key() -> Result<DeviceTokenKey, MinecraftAuthenticationError> {
    let uuid = Uuid::new_v4();

    let signing_key = SigningKey::generate_from_rng(&mut rand::rng());
    let public_key = VerifyingKey::from(&signing_key);

    let encoded_point = public_key.to_sec1_point(false);

    Ok(DeviceTokenKey {
        id: uuid,
        key: signing_key,
        x: BASE64_URL_SAFE_NO_PAD.encode(
            encoded_point
                .x()
                .ok_or(MinecraftAuthenticationError::ReadingPublicKey)?,
        ),
        y: BASE64_URL_SAFE_NO_PAD.encode(
            encoded_point
                .y()
                .ok_or(MinecraftAuthenticationError::ReadingPublicKey)?,
        ),
    })
}

struct SignedRequestResponse<T> {
    pub headers: HeaderMap,
    pub current_date: DateTime<Utc>,
    pub body: T,
}

#[tracing::instrument(skip_all)]
async fn send_signed_request<T: DeserializeOwned>(
    authorization: Option<&str>,
    url: &str,
    url_path: &str,
    raw_body: serde_json::Value,
    key: &DeviceTokenKey,
    step: MinecraftAuthStep,
    current_date: DateTime<Utc>,
) -> Result<SignedRequestResponse<T>, MinecraftAuthenticationError> {
    let auth = authorization.map_or(Vec::new(), |v| v.as_bytes().to_vec());

    let body = serde_json::to_vec(&raw_body).map_err(|source| {
        MinecraftAuthenticationError::SerializeBody { source, step }
    })?;
    let time: u128 =
        { ((current_date.timestamp() as u128) + 11644473600) * 10000000 };

    let mut buffer = Vec::new();
    buffer.extend_from_slice(&1_u32.to_be_bytes()[..]);
    buffer.push(0_u8);
    buffer.extend_from_slice(&(time as u64).to_be_bytes()[..]);
    buffer.push(0_u8);
    buffer.extend_from_slice("POST".as_bytes());
    buffer.push(0_u8);
    buffer.extend_from_slice(url_path.as_bytes());
    buffer.push(0_u8);
    buffer.extend_from_slice(&auth);
    buffer.push(0_u8);
    buffer.extend_from_slice(&body);
    buffer.push(0_u8);

    let ecdsa_sig: Signature = key.key.sign(&buffer);

    let mut sig_buffer = Vec::new();
    sig_buffer.extend_from_slice(&1_i32.to_be_bytes()[..]);
    sig_buffer.extend_from_slice(&(time as u64).to_be_bytes()[..]);
    sig_buffer.extend_from_slice(&ecdsa_sig.to_bytes());

    let signature = BASE64_STANDARD.encode(&sig_buffer);

    let res = auth_retry(|| {
        let mut request = REQWEST_CLIENT
            .post(url)
            .header("Content-Type", "application/json; charset=utf-8")
            .header("Accept", "application/json")
            .header("Signature", &signature);

        if url != "https://sisu.xboxlive.com/authorize" {
            request = request.header("x-xbl-contract-version", "1");
        }

        if let Some(auth) = authorization {
            request = request.header("Authorization", auth);
        }

        request.body(body.clone()).send()
    })
    .await
    .map_err(|source| MinecraftAuthenticationError::Request { source, step })?;

    let status = res.status();
    let headers = res.headers().clone();

    let current_date = get_date_header(&headers);

    let body = res.text().await.map_err(|source| {
        MinecraftAuthenticationError::Request { source, step }
    })?;

    let body = serde_json::from_str(&body).map_err(|source| {
        MinecraftAuthenticationError::DeserializeResponse {
            source,
            raw: RedactedBody(body),
            step,
            status_code: status,
        }
    })?;
    Ok(SignedRequestResponse {
        headers,
        current_date,
        body,
    })
}

#[tracing::instrument(skip_all)]
fn get_date_header(headers: &HeaderMap) -> DateTime<Utc> {
    headers
        .get(reqwest::header::DATE)
        .and_then(|x| x.to_str().ok())
        .and_then(|x| DateTime::parse_from_rfc2822(x).ok())
        .map_or(Utc::now(), |x| x.with_timezone(&Utc))
}

#[tracing::instrument]
fn generate_oauth_challenge() -> String {
    let mut rng = rand::rng();

    let bytes: Vec<u8> = (0..64).map(|_| rng.random::<u8>()).collect();
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

    #[tokio::test]
    async fn offline_credentials_sqlite_migration_and_roundtrip()
    -> crate::Result<()> {
        let dir = tempfile::tempdir()?;
        let db_path = dir.path().join("app.db");
        let pool = SqlitePoolOptions::new()
            .max_connections(2)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(&db_path)
                    .create_if_missing(true),
            )
            .await?;

        sqlx::migrate!().run(&pool).await?;

        sqlx::query(
            "
            INSERT INTO minecraft_users (uuid, active, username, access_token, refresh_token, expires)
            VALUES ($1, 0, 'ExistingMsa', 'msa_tok', 'msa_ref', 9999999999)
            ",
        )
        .bind(Uuid::nil().hyphenated().to_string())
        .execute(&pool)
        .await?;

        let existing = Credentials::get_all(&pool).await?;
        let msa_user = existing.get(&Uuid::nil()).unwrap();
        assert!(!msa_user.is_offline);
        assert_eq!(msa_user.offline_profile.name, "ExistingMsa");

        let offline = Credentials::new_offline("  Steve  ")?;
        assert!(offline.is_offline);
        assert_eq!(offline.access_token, "0");
        assert_eq!(offline.offline_profile.name, "Steve");
        assert_eq!(
            offline.offline_profile.id.hyphenated().to_string(),
            "5627dd98-e6be-3c21-b8a8-e92344183641"
        );

        offline.upsert(&pool).await?;

        let active = Credentials::get_active(&pool).await?.unwrap();
        assert!(active.is_offline);
        assert!(active.active);
        assert_eq!(active.offline_profile.id, offline.offline_profile.id);
        assert_eq!(active.access_token, "0");

        let default_cred = Credentials::get_default_credential(&pool)
            .await?
            .unwrap();
        assert!(default_cred.is_offline);
        assert_eq!(default_cred.offline_profile.id, offline.offline_profile.id);

        let json = serde_json::to_value(&default_cred)?;
        assert_eq!(json["is_offline"], serde_json::json!(true));
        assert!(json.get("access_token").is_none());
        assert!(json.get("refresh_token").is_none());
        assert_eq!(
            json["profile"]["id"],
            serde_json::json!("5627dd98-e6be-3c21-b8a8-e92344183641")
        );

        let all = Credentials::get_all(&pool).await?;
        assert_eq!(all.len(), 2);
        assert!(all.get(&offline.offline_profile.id).unwrap().is_offline);

        Credentials::remove(offline.offline_profile.id, &pool).await?;
        assert!(Credentials::get_active(&pool).await?.is_none());

        Ok(())
    }

    #[tokio::test]
    async fn m7_offline_launch_contract_end_to_end() -> crate::Result<()> {
        if std::env::var_os("THESEUS_CONFIG_DIR").is_none() {
            let isolated =
                crate::state::DirectoryInfo::initial_settings_dir_path(
                    "dev.khoasupert1.cookielauncher",
                )
                .expect("expected isolated settings dir");
            assert!(isolated.ends_with("dev.khoasupert1.cookielauncher"));
            assert!(!isolated.to_string_lossy().contains("ModrinthApp"));
        }

        let dir = tempfile::tempdir()?;
        let db_path = dir.path().join("app.db");
        let pool = SqlitePoolOptions::new()
            .max_connections(2)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(&db_path)
                    .create_if_missing(true),
            )
            .await?;

        sqlx::migrate!().run(&pool).await?;

        let expected_uuid =
            crate::state::offline_auth::offline_player_uuid("DevTester");
        let offline = Credentials::new_offline("DevTester")?;
        offline.upsert(&pool).await?;

        let cred = Credentials::get_default_credential(&pool)
            .await?
            .expect("expected offline default credential");
        assert!(cred.is_offline);
        assert_eq!(cred.access_token, "0");
        assert_eq!(cred.offline_profile.id, expected_uuid);

        let user_type = if cred.is_offline { "legacy" } else { "msa" };
        let quick_play_version = crate::launcher::quick_play_version::QuickPlayVersion {
            server: crate::launcher::quick_play_version::QuickPlayServerVersion::Unsupported,
            singleplayer: crate::launcher::quick_play_version::QuickPlaySingleplayerVersion::Unsupported,
        };
        let mc_args = crate::launcher::args::get_minecraft_arguments(
            None,
            Some(
                "--username ${auth_player_name} --uuid ${auth_uuid} --accessToken ${auth_access_token} --userType ${user_type}",
            ),
            &cred.access_token,
            &cred.offline_profile.name,
            cred.offline_profile.id,
            user_type,
            "1.21.4",
            "19",
            dir.path(),
            dir.path(),
            &minecraft_meta_manifest::minecraft::VersionType::Release,
            crate::state::WindowSize(854, 480),
            "x86_64",
            &crate::instance::QuickPlayType::None,
            quick_play_version,
        )?;
        assert_eq!(
            mc_args,
            vec![
                "--username",
                "DevTester",
                "--uuid",
                &expected_uuid.simple().to_string(),
                "--accessToken",
                "0",
                "--userType",
                "legacy",
            ]
        );

        let memory = crate::state::MemorySettings {
            maximum: crate::api::jre::recommended_memory_max_mb(
                8 * 1024 * 1024 * 1024,
            ),
        };
        let jvm_args = crate::launcher::args::get_jvm_arguments(
            None,
            dir.path(),
            dir.path(),
            "1.21.4",
            memory,
            Vec::new(),
            "x86_64",
            21,
            &crate::instance::QuickPlayType::None,
            quick_play_version,
        )?;
        assert!(jvm_args.contains(&"-Xmx2560M".to_string()));
        assert!(jvm_args.contains(&"-XX:-UseBASE64Intrinsics".to_string()));

        Ok(())
    }

    #[tokio::test]
    async fn dual_microsoft_premium_and_offline_accounts_coexist()
    -> crate::Result<()> {
        let dir = tempfile::tempdir()?;
        let db_path = dir.path().join("app.db");
        let pool = SqlitePoolOptions::new()
            .max_connections(2)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(&db_path)
                    .create_if_missing(true),
            )
            .await?;

        sqlx::migrate!().run(&pool).await?;

        let msa_uuid = Uuid::from_u128(0x11111111_2222_3333_4444_555555555555);
        let msa_profile = MinecraftProfile {
            id: msa_uuid,
            name: "PremiumUser".to_string(),
            fetch_time: Some(Instant::now()),
            ..MinecraftProfile::default()
        };
        PROFILE_CACHE.lock().await.insert(
            msa_uuid,
            ProfileCacheEntry::Hit(Arc::new(msa_profile.clone())),
        );

        let mut msa = Credentials {
            offline_profile: msa_profile,
            access_token: "msa_live_token".to_string(),
            refresh_token: "msa_refresh_token".to_string(),
            expires: Utc::now() + Duration::hours(24),
            active: true,
            is_offline: false,
        };
        msa.upsert(&pool).await?;

        let mut offline = Credentials::new_offline("LocalDev")?;
        offline.upsert(&pool).await?;

        let all = Credentials::get_all(&pool).await?;
        assert_eq!(all.len(), 2);
        assert!(!all.get(&msa_uuid).unwrap().is_offline);
        assert!(all.get(&offline.offline_profile.id).unwrap().is_offline);

        let quick_play_version =
            crate::launcher::quick_play_version::QuickPlayVersion {
                server: crate::launcher::quick_play_version::QuickPlayServerVersion::Unsupported,
                singleplayer: crate::launcher::quick_play_version::QuickPlaySingleplayerVersion::Unsupported,
            };

        msa.active = true;
        msa.upsert(&pool).await?;
        let active_msa = Credentials::get_active(&pool).await?.unwrap();
        assert!(!active_msa.is_offline);
        assert_eq!(active_msa.access_token, "msa_live_token");

        let msa_args = crate::launcher::args::get_minecraft_arguments(
            None,
            Some("--username ${auth_player_name} --uuid ${auth_uuid} --accessToken ${auth_access_token} --userType ${user_type}"),
            &active_msa.access_token,
            &active_msa.offline_profile.name,
            active_msa.offline_profile.id,
            if active_msa.is_offline { "legacy" } else { "msa" },
            "1.21.4",
            "19",
            dir.path(),
            dir.path(),
            &minecraft_meta_manifest::minecraft::VersionType::Release,
            crate::state::WindowSize(854, 480),
            "x86_64",
            &crate::instance::QuickPlayType::None,
            quick_play_version,
        )?;
        assert_eq!(
            msa_args,
            vec![
                "--username",
                "PremiumUser",
                "--uuid",
                &msa_uuid.simple().to_string(),
                "--accessToken",
                "msa_live_token",
                "--userType",
                "msa",
            ]
        );

        offline.active = true;
        offline.upsert(&pool).await?;
        let active_offline = Credentials::get_active(&pool).await?.unwrap();
        assert!(active_offline.is_offline);
        assert_eq!(active_offline.access_token, "0");

        let offline_args = crate::launcher::args::get_minecraft_arguments(
            None,
            Some("--username ${auth_player_name} --uuid ${auth_uuid} --accessToken ${auth_access_token} --userType ${user_type}"),
            &active_offline.access_token,
            &active_offline.offline_profile.name,
            active_offline.offline_profile.id,
            if active_offline.is_offline { "legacy" } else { "msa" },
            "1.21.4",
            "19",
            dir.path(),
            dir.path(),
            &minecraft_meta_manifest::minecraft::VersionType::Release,
            crate::state::WindowSize(854, 480),
            "x86_64",
            &crate::instance::QuickPlayType::None,
            quick_play_version,
        )?;
        assert_eq!(
            offline_args,
            vec![
                "--username",
                "LocalDev",
                "--uuid",
                &offline.offline_profile.id.simple().to_string(),
                "--accessToken",
                "0",
                "--userType",
                "legacy",
            ]
        );

        PROFILE_CACHE.lock().await.remove(&msa_uuid);
        Ok(())
    }

    #[test]
    fn stored_secret_dpapi_roundtrip_and_passthrough() -> crate::Result<()> {
        assert_eq!(encrypt_stored_secret("")?, "");
        assert_eq!(decrypt_stored_secret(""), "");
        assert_eq!(encrypt_stored_secret("0")?, "0");
        assert_eq!(decrypt_stored_secret("0"), "0");
        assert_eq!(
            decrypt_stored_secret("legacy_plain_token"),
            "legacy_plain_token"
        );

        let secret = "eyJhbGciOiJIUzI1NiJ9.super_secret_payload";
        let encrypted = encrypt_stored_secret(secret)?;
        #[cfg(windows)]
        {
            assert!(encrypted.starts_with(DPAPI_PREFIX));
            assert_ne!(encrypted, secret);
        }
        assert_eq!(decrypt_stored_secret(&encrypted), secret);
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn credentials_encrypt_at_rest_and_omit_tokens_on_serialize()
    -> crate::Result<()> {
        let dir = tempfile::tempdir()?;
        let db_path = dir.path().join("app.db");
        let pool = SqlitePoolOptions::new()
            .max_connections(2)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(&db_path)
                    .create_if_missing(true),
            )
            .await?;

        sqlx::migrate!().run(&pool).await?;

        let msa_uuid = Uuid::from_u128(0xaaaaaaaa_bbbb_cccc_dddd_eeeeeeeeeeee);
        let msa_profile = MinecraftProfile {
            id: msa_uuid,
            name: "EncryptedUser".to_string(),
            fetch_time: Some(Instant::now()),
            ..MinecraftProfile::default()
        };
        PROFILE_CACHE.lock().await.insert(
            msa_uuid,
            ProfileCacheEntry::Hit(Arc::new(msa_profile.clone())),
        );

        let msa = Credentials {
            offline_profile: msa_profile,
            access_token: "live_access_secret".to_string(),
            refresh_token: "live_refresh_secret".to_string(),
            expires: Utc::now() + Duration::hours(24),
            active: true,
            is_offline: false,
        };
        msa.upsert(&pool).await?;

        let row = sqlx::query(
            "SELECT access_token, refresh_token FROM minecraft_users WHERE uuid = $1",
        )
        .bind(msa_uuid.as_hyphenated().to_string())
        .fetch_one(&pool)
        .await?;
        let stored_access: String = row.try_get("access_token")?;
        let stored_refresh: String = row.try_get("refresh_token")?;
        #[cfg(windows)]
        {
            assert!(stored_access.starts_with(DPAPI_PREFIX));
            assert!(stored_refresh.starts_with(DPAPI_PREFIX));
            assert!(!stored_access.contains("live_access_secret"));
            assert!(!stored_refresh.contains("live_refresh_secret"));
        }

        let active = Credentials::get_active(&pool).await?.unwrap();
        assert_eq!(active.access_token, "live_access_secret");
        assert_eq!(active.refresh_token, "live_refresh_secret");

        let json = serde_json::to_value(&active)?;
        assert!(json.get("access_token").is_none());
        assert!(json.get("refresh_token").is_none());

        PROFILE_CACHE.lock().await.remove(&msa_uuid);
        Ok(())
    }

    #[test]
    fn redacted_body_and_deserialize_error_hide_secret() {
        let secret = "super_secret_token";
        let redacted = RedactedBody(secret.to_string());
        let debug_str = format!("{redacted:?}");
        assert_eq!(debug_str, "[REDACTED]");
        assert!(!debug_str.contains(secret));

        let err = MinecraftAuthenticationError::DeserializeResponse {
            step: MinecraftAuthStep::GetOAuthToken,
            raw: redacted,
            source: serde_json::from_str::<serde_json::Value>(secret)
                .unwrap_err(),
            status_code: StatusCode::BAD_REQUEST,
        };
        assert!(!err.to_string().contains(secret));
        assert!(!format!("{err:?}").contains(secret));
    }
}
