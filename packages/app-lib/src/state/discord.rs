use std::sync::{Arc, Mutex, atomic::AtomicBool};

use discord_rich_presence::{
    DiscordIpc, DiscordIpcClient,
    activity::{Activity, Assets},
};
use sqlx::SqlitePool;

use crate::state::ProcessManager;

pub struct DiscordGuard {
    client: Arc<Mutex<DiscordIpcClient>>,
    connected: Arc<AtomicBool>,
}

impl DiscordGuard {
    /// Initialize discord IPC client, and attempt to connect to it
    /// If it fails, it will still return a DiscordGuard, but the client will be unconnected
    pub fn init() -> crate::Result<DiscordGuard> {
        let dipc = DiscordIpcClient::new("1123683254248148992");

        Ok(DiscordGuard {
            client: Arc::new(Mutex::new(dipc)),
            connected: Arc::new(AtomicBool::new(false)),
        })
    }

    /// If the client failed connecting during init(), this will check for connection and attempt to reconnect
    /// This MUST be called first in any client method that requires a connection, because those can PANIC if the client is not connected
    /// (No connection is different than a failed connection, the latter will not panic and can be retried)
    pub async fn retry_if_not_ready(&self) -> bool {
        if self.connected.load(std::sync::atomic::Ordering::Relaxed) {
            return true;
        }
        let client = Arc::clone(&self.client);
        let connected = Arc::clone(&self.connected);
        tokio::task::spawn_blocking(move || {
            let Ok(mut client) = client.lock() else {
                return false;
            };
            if connected.load(std::sync::atomic::Ordering::Relaxed) {
                return true;
            }
            if client.connect().is_ok() {
                connected.store(true, std::sync::atomic::Ordering::Relaxed);
                return true;
            }
            false
        })
        .await
        .unwrap_or(false)
    }

    /// Set the activity to the given message
    /// First checks if discord is disabled, and if so, clear the activity instead
    pub async fn set_activity(
        &self,
        msg: &str,
        reconnect_if_fail: bool,
        pool: &SqlitePool,
    ) -> crate::Result<()> {
        // Check if discord is disabled, and if so, clear the activity instead
        let settings = crate::state::Settings::get(pool).await?;
        if !settings.discord_rpc {
            Ok(self.clear_activity(true).await?)
        } else {
            Ok(self.force_set_activity(msg, reconnect_if_fail).await?)
        }
    }

    /// Sets the activity to the given message, regardless of if discord is disabled or offline
    /// Should not be used except for in the above method, or if it is already known that discord is enabled (specifically for state initialization) and we are connected to the internet
    pub async fn force_set_activity(
        &self,
        msg: &str,
        reconnect_if_fail: bool,
    ) -> crate::Result<()> {
        // Attempt to connect if not connected. Do not continue if it fails, as the client.set_activity can panic if it never was connected
        if !self.retry_if_not_ready().await {
            return Ok(());
        }

        let client = Arc::clone(&self.client);
        let msg = msg.to_owned();
        tokio::task::spawn_blocking(move || -> crate::Result<()> {
            let activity = Activity::new().state(&msg).assets(
                Assets::new()
                    .large_image("modrinth_simple")
                    .large_text("CookieLauncher"),
            );

            let mut client = client
                .lock()
                .map_err(|e| anyhow::anyhow!("Discord IPC mutex poisoned: {e}"))?;
            let res = client.set_activity(activity.clone());

            if reconnect_if_fail {
                if let Err(_e) = res {
                    client.reconnect()?;
                    client.set_activity(activity)?;
                }
            } else {
                res?;
            }

            Ok(())
        })
        .await??;

        Ok(())
    }

    /// Clear the activity entirely ('disabling' the RPC until the next set_activity)
    pub async fn clear_activity(
        &self,
        reconnect_if_fail: bool,
    ) -> crate::Result<()> {
        // Attempt to connect if not connected. Do not continue if it fails, as the client.clear_activity can panic if it never was connected
        if !self.retry_if_not_ready().await {
            return Ok(());
        }

        let client = Arc::clone(&self.client);
        tokio::task::spawn_blocking(move || -> crate::Result<()> {
            let mut client = client
                .lock()
                .map_err(|e| anyhow::anyhow!("Discord IPC mutex poisoned: {e}"))?;
            let res = client.clear_activity();

            if reconnect_if_fail {
                if res.is_err() {
                    client.reconnect()?;
                    client.clear_activity()?;
                }
            } else {
                res?;
            }

            Ok(())
        })
        .await??;

        Ok(())
    }

    /// Clear the activity, but if there is a running profile, set the activity to that instead
    pub async fn clear_to_default(
        &self,
        reconnect_if_fail: bool,
        pool: &SqlitePool,
        process_manager: &ProcessManager,
    ) -> crate::Result<()> {
        let settings = crate::state::Settings::get(pool).await?;
        if !settings.discord_rpc {
            println!("Discord is disabled, clearing activity");
            return self.clear_activity(true).await;
        }

        let running_instances = process_manager.get_all();
        if let Some(existing_child) = running_instances.first() {
            self.set_activity(
                &format!("Playing {}", existing_child.instance_name),
                reconnect_if_fail,
                pool,
            )
            .await?;
        } else {
            self.set_activity("Idling...", reconnect_if_fail, pool)
                .await?;
        }
        Ok(())
    }
}
