use crate::api::Result;
use anyhow::Context;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;
use tauri::plugin::TauriPlugin;
use tauri::{Manager, Runtime, UserAttentionType};
use theseus::analytics::{self, AppEventType, MicrosoftSignInFailureReason};
use theseus::prelude::*;

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    tauri::plugin::Builder::<R>::new("auth")
        .invoke_handler(tauri::generate_handler![
            check_reachable,
            login,
            login_offline,
            remove_user,
            get_default_user,
            set_default_user,
            get_users,
        ])
        .build()
}

/// Checks if the authentication servers are reachable.
#[tauri::command]
pub async fn check_reachable() -> Result<()> {
    minecraft_auth::check_reachable().await?;
    Ok(())
}

/// Authenticate a user with Hydra - part 1
/// This begins the authentication flow quasi-synchronously, returning a URL to visit (that the user will sign in at)
#[tauri::command]
pub async fn login<R: Runtime>(
    app: tauri::AppHandle<R>,
) -> Result<Option<Credentials>> {
    let started_at = Instant::now();
    let result = sign_in(&app).await;
    let duration_ms = analytics::elapsed_ms(started_at);

    let (event, credentials) = match result {
        Ok(SignInOutcome::SignedIn {
            credentials,
            nth_account,
            is_new_account,
        }) => (
            AppEventType::MicrosoftSignIn {
                nth_account,
                is_new_account,
                duration_ms,
            },
            Some(credentials),
        ),
        Ok(SignInOutcome::Cancelled) => (
            AppEventType::MicrosoftSignInFailed {
                reason: MicrosoftSignInFailureReason::Cancelled,
                duration_ms,
            },
            None,
        ),
        Ok(SignInOutcome::TimedOut) => (
            AppEventType::MicrosoftSignInFailed {
                reason: MicrosoftSignInFailureReason::TimedOut,
                duration_ms,
            },
            None,
        ),
        Err(error) => {
            analytics::add_event(
                "Generic",
                AppEventType::MicrosoftSignInFailed {
                    reason: minecraft_auth::sign_in_failure_reason(&error),
                    duration_ms,
                },
            );
            return Err(error.into());
        }
    };

    analytics::add_event("Generic", event);
    Ok(credentials)
}

enum SignInOutcome {
    SignedIn {
        credentials: Credentials,
        nth_account: u32,
        is_new_account: bool,
    },
    Cancelled,
    TimedOut,
}

struct SigninWindowGuard<R: Runtime> {
    window: tauri::WebviewWindow<R>,
    armed: bool,
}

impl<R: Runtime> SigninWindowGuard<R> {
    fn new(window: tauri::WebviewWindow<R>) -> Self {
        Self {
            window,
            armed: true,
        }
    }

    fn close(&mut self) -> tauri::Result<()> {
        let result = self.window.close();
        if result.is_ok() {
            self.armed = false;
        }
        result
    }
}

impl<R: Runtime> Drop for SigninWindowGuard<R> {
    fn drop(&mut self) {
        if self.armed {
            let _ = self.window.close();
        }
    }
}

async fn sign_in<R: Runtime>(
    app: &tauri::AppHandle<R>,
) -> theseus::Result<SignInOutcome> {
    let flow = minecraft_auth::begin_login().await?;

    if let Some(window) = app.get_webview_window("signin") {
        window.close()?;
    }

    let (tx, rx) = tokio::sync::oneshot::channel::<Option<String>>();
    let tx = Arc::new(Mutex::new(Some(tx)));
    let nav_tx = Arc::clone(&tx);

    let window = tauri::WebviewWindowBuilder::new(
        app,
        "signin",
        tauri::WebviewUrl::External(
            flow.auth_request_uri
                .parse()
                .context("error parsing auth redirect URL")?,
        ),
    )
    .title("Sign in to CookieLauncher")
    .always_on_top(true)
    .min_inner_size(500.0, 500.0)
    .inner_size(1000.0, 700.0)
    .focused(true)
    .center()
    .on_navigation(move |url| {
        if url
            .as_str()
            .starts_with("https://login.live.com/oauth20_desktop.srf")
            && let Some((_, code)) =
                url.query_pairs().find(|(k, _)| k == "code")
        {
            if let Some(sender) = nav_tx
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take()
            {
                let _ = sender.send(Some(code.into_owned()));
            }
            return false;
        }
        true
    })
    .build()?;
    let mut window_guard = SigninWindowGuard::new(window);
    let close_tx = Arc::clone(&tx);
    window_guard.window.on_window_event(move |event| {
        if matches!(event, tauri::WindowEvent::Destroyed)
            && let Some(sender) = close_tx
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take()
        {
            let _ = sender.send(None);
        }
    });
    drop(tx);

    if window_guard.window.title().is_err() {
        window_guard.armed = false;
        return Ok(SignInOutcome::Cancelled);
    }

    window_guard
        .window
        .request_user_attention(Some(UserAttentionType::Critical))?;

    match tokio::time::timeout(std::time::Duration::from_secs(600), rx).await {
        Ok(Ok(Some(code))) => {
            let _ = window_guard.close();
            let previous_users = minecraft_auth::users().await?;
            let credentials =
                minecraft_auth::finish_login(&code, flow).await?;

            let is_new_account = !previous_users.iter().any(|user| {
                user.offline_profile.id == credentials.offline_profile.id
            });
            let nth_account = u32::try_from(previous_users.len())
                .unwrap_or(u32::MAX)
                .saturating_add(u32::from(is_new_account));

            Ok(SignInOutcome::SignedIn {
                credentials,
                nth_account,
                is_new_account,
            })
        }
        Ok(Ok(None) | Err(_)) => {
            window_guard.armed = false;
            Ok(SignInOutcome::Cancelled)
        }
        Err(_) => {
            let _ = window_guard.close();
            Ok(SignInOutcome::TimedOut)
        }
    }
}

#[tauri::command]
pub async fn login_offline(username: String) -> Result<Credentials> {
    Ok(minecraft_auth::login_offline(&username).await?)
}

#[tauri::command]
pub async fn remove_user(user: uuid::Uuid) -> Result<()> {
    Ok(minecraft_auth::remove_user(user).await?)
}

#[tauri::command]
pub async fn get_default_user() -> Result<Option<uuid::Uuid>> {
    Ok(minecraft_auth::get_default_user().await?)
}

#[tauri::command]
pub async fn set_default_user(user: uuid::Uuid) -> Result<()> {
    Ok(minecraft_auth::set_default_user(user).await?)
}

/// Get a copy of the list of all user credentials
#[tauri::command]
pub async fn get_users() -> Result<Vec<Credentials>> {
    Ok(minecraft_auth::users().await?)
}
