use crate::util::fetch::{FetchSemaphore, fetch_advanced};
use chrono::{DateTime, Duration, Utc};
use reqwest::Method;
use serde::{Deserialize, Serialize};
#[cfg(test)]
use sqlx::SqlitePool;

static ACTIVE_CREDENTIALS_CACHE: parking_lot::RwLock<
    Option<Option<ModrinthCredentials>>,
> = parking_lot::RwLock::new(None);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ModrinthCredentials {
    pub session: String,
    pub expires: DateTime<Utc>,
    pub user_id: String,
    pub active: bool,
}

impl ModrinthCredentials {
    pub async fn get_and_refresh(
        _exec: impl sqlx::Executor<'_, Database = sqlx::Sqlite> + Copy,
        _semaphore: &FetchSemaphore,
    ) -> crate::Result<Option<Self>> {
        Ok(None)
    }

    pub async fn get_active(
        _exec: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    ) -> crate::Result<Option<Self>> {
        Ok(None)
    }

    pub async fn get_active_user_id(
        _exec: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    ) -> crate::Result<Option<String>> {
        Ok(None)
    }

    pub async fn get_all(
        _exec: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    ) -> crate::Result<Vec<Self>> {
        Ok(Vec::new())
    }

    pub async fn upsert(
        &self,
        exec: impl sqlx::Executor<'_, Database = sqlx::Sqlite> + Copy,
    ) -> crate::Result<()> {
        let expires = self.expires.timestamp();

        if self.active {
            Self::deactivate_all(exec).await?;
        }

        sqlx::query!(
            "
            INSERT INTO modrinth_users (id, active, session_id, expires)
            VALUES ($1, $2, $3, $4)
            ON CONFLICT (id) DO UPDATE SET
                active = $2,
                session_id = $3,
                expires = $4
            ",
            self.user_id,
            self.active,
            self.session,
            expires,
        )
        .execute(exec)
        .await?;

        *ACTIVE_CREDENTIALS_CACHE.write() = None;

        Ok(())
    }

    pub async fn deactivate_all(
        exec: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    ) -> crate::Result<()> {
        sqlx::query!(
            "
                UPDATE modrinth_users
                SET active = FALSE
                "
        )
        .execute(exec)
        .await?;

        *ACTIVE_CREDENTIALS_CACHE.write() = None;

        Ok(())
    }

    pub async fn remove(
        user_id: &str,
        exec: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    ) -> crate::Result<()> {
        sqlx::query!(
            "
            DELETE FROM modrinth_users WHERE id = $1
            ",
            user_id,
        )
        .execute(exec)
        .await?;

        *ACTIVE_CREDENTIALS_CACHE.write() = None;

        Ok(())
    }

    #[cfg(test)]
    pub(crate) async fn refresh_all(
        _pool: &SqlitePool,
        _fetch_semaphore: &FetchSemaphore,
    ) -> crate::Result<()> {
        Ok(())
    }
}

pub const fn get_login_url() -> &'static str {
    concat!(env!("MODRINTH_URL"), "auth/sign-in")
}

pub const fn get_signup_url() -> &'static str {
    concat!(env!("MODRINTH_URL"), "auth/sign-up")
}

pub async fn finish_login_flow(
    code: &str,
    semaphore: &FetchSemaphore,
    exec: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
) -> crate::Result<ModrinthCredentials> {
    // The authorization code actually is the access token, since labrinth doesn't
    // issue separate authorization codes. Therefore, this is equivalent to an
    // implicit OAuth grant flow, and no additional exchanging or finalization is
    // needed. TODO not do this for the reasons outlined at
    // https://oauth.net/2/grant-types/implicit/

    let info = fetch_info(code, semaphore, exec).await?;

    Ok(ModrinthCredentials {
        session: code.to_string(),
        expires: Utc::now() + Duration::weeks(2),
        user_id: info.id,
        active: true,
    })
}

async fn fetch_info(
    token: &str,
    semaphore: &FetchSemaphore,
    exec: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
) -> crate::Result<crate::state::cache::User> {
    let result = fetch_advanced(
        Method::GET,
        concat!(env!("MODRINTH_API_URL"), "user"),
        None,
        None,
        Some(("Authorization", token)),
        None,
        None,
        Some("/v2/user"),
        semaphore,
        exec,
    )
    .await?;
    let value = serde_json::from_slice(&result)?;

    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

    #[tokio::test]
    async fn active_credentials_cache_lifecycle() -> crate::Result<()> {
        *ACTIVE_CREDENTIALS_CACHE.write() = None;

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

        assert!(ModrinthCredentials::get_active(&pool).await?.is_none());
        assert!(ModrinthCredentials::get_active_user_id(&pool).await?.is_none());
        assert!(ModrinthCredentials::get_all(&pool).await?.is_empty());

        let semaphore = FetchSemaphore(tokio::sync::Semaphore::new(1));
        assert!(
            ModrinthCredentials::get_and_refresh(&pool, &semaphore)
                .await?
                .is_none()
        );
        ModrinthCredentials::refresh_all(&pool, &semaphore).await?;

        let creds = ModrinthCredentials {
            session: "sess_test_1".to_string(),
            expires: Utc::now() + Duration::days(7),
            user_id: "mr_user_1".to_string(),
            active: true,
        };
        creds.upsert(&pool).await?;

        assert!(ModrinthCredentials::get_active(&pool).await?.is_none());
        assert!(ModrinthCredentials::get_all(&pool).await?.is_empty());

        ModrinthCredentials::deactivate_all(&pool).await?;
        assert!(ModrinthCredentials::get_active(&pool).await?.is_none());

        ModrinthCredentials::remove(&creds.user_id, &pool).await?;
        assert!(ModrinthCredentials::get_active(&pool).await?.is_none());

        Ok(())
    }
}
