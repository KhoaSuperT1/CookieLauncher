use modrinth_app_analytics_sdk::AppAnalytics;
use sqlx::SqlitePool;
use uuid::Uuid;

pub(crate) async fn init(
    pool: &SqlitePool,
    _telemetry: bool,
) -> Option<AppAnalytics> {
    if let Err(error) = delete_installation_id(pool).await {
        tracing::warn!("Failed to clear stored analytics ID: {error}");
    }
    None
}

pub(crate) async fn reset_installation_id(
    pool: &SqlitePool,
) -> crate::Result<Uuid> {
    delete_installation_id(pool).await?;
    Ok(Uuid::nil())
}

pub(crate) async fn sync_installation_id(
    pool: &SqlitePool,
    _telemetry: bool,
) -> crate::Result<Option<Uuid>> {
    delete_installation_id(pool).await?;
    Ok(None)
}

async fn delete_installation_id(pool: &SqlitePool) -> crate::Result<()> {
    sqlx::query!(
        "
        DELETE FROM app_analytics
        WHERE id = 0
        ",
    )
    .execute(pool)
    .await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

    #[tokio::test]
    async fn analytics_disabled_and_clears_installation_id() -> crate::Result<()>
    {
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
            "INSERT INTO app_analytics (id, installation_id) VALUES (0, '11111111-1111-4111-8111-111111111111')",
        )
        .execute(&pool)
        .await?;

        assert!(init(&pool, true).await.is_none());
        let remaining: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM app_analytics")
                .fetch_one(&pool)
                .await?;
        assert_eq!(remaining, 0);

        sqlx::query(
            "INSERT INTO app_analytics (id, installation_id) VALUES (0, '22222222-2222-4222-8222-222222222222')",
        )
        .execute(&pool)
        .await?;

        assert_eq!(sync_installation_id(&pool, true).await?, None);
        let remaining: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM app_analytics")
                .fetch_one(&pool)
                .await?;
        assert_eq!(remaining, 0);

        Ok(())
    }

    #[test]
    fn core_api_endpoints_remain_intact() {
        assert_eq!(env!("MODRINTH_API_URL"), "https://api.modrinth.com/v2/");
        assert_eq!(
            env!("MODRINTH_LAUNCHER_META_URL"),
            "https://launcher-meta.modrinth.com/"
        );
    }
}
