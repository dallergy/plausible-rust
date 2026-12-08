//! Postgres access: pool, migrations, partitions, salts, site cache and the batched writer.

pub mod copy;
pub mod writer;

use std::time::Duration;

use pl_core::Site;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{ConnectOptions, PgPool};

pub use sqlx;

/// Opens a small pool. Few connections keep both our RSS and Postgres' low.
pub async fn connect(url: &str, max_connections: u32) -> anyhow::Result<PgPool> {
    let opts: PgConnectOptions = url
        .parse::<PgConnectOptions>()?
        .statement_cache_capacity(64)
        .log_statements(tracing::log::LevelFilter::Trace);
    // Retry for up to a minute: in containers the database often starts after us.
    let mut attempt = 0;
    let pool = loop {
        let res = PgPoolOptions::new()
            .max_connections(max_connections)
            .min_connections(1)
            .idle_timeout(Duration::from_secs(300))
            .connect_with(opts.clone())
            .await;
        match res {
            Ok(p) => break p,
            Err(e) if attempt < 30 => {
                attempt += 1;
                tracing::warn!(error = %e, attempt, "database not ready; retrying in 2 s");
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            Err(e) => return Err(e.into()),
        }
    };
    Ok(pool)
}

pub async fn migrate(pool: &PgPool) -> anyhow::Result<()> {
    sqlx::migrate!("./migrations").run(pool).await?;
    Ok(())
}

/// Ensures partitions exist for last month through `months_ahead` months ahead.
pub async fn ensure_partitions(pool: &PgPool, months_ahead: i32) -> anyhow::Result<()> {
    sqlx::query("SELECT pl_ensure_partitions((now() - interval '1 month')::date, $1)")
        .bind(months_ahead)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn load_sites(pool: &PgPool) -> anyhow::Result<Vec<Site>> {
    let rows: Vec<(i64, String, String)> = sqlx::query_as("SELECT id, domain, timezone FROM sites")
        .fetch_all(pool)
        .await?;
    Ok(rows
        .into_iter()
        .map(|(id, domain, timezone)| Site {
            id,
            domain,
            timezone,
        })
        .collect())
}

pub async fn create_site(pool: &PgPool, domain: &str, timezone: &str) -> anyhow::Result<Site> {
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO sites (domain, timezone) VALUES ($1, $2)
         ON CONFLICT (domain) DO UPDATE SET timezone = EXCLUDED.timezone RETURNING id",
    )
    .bind(domain)
    .bind(timezone)
    .fetch_one(pool)
    .await?;
    notify_sites_changed(pool).await?;
    Ok(Site {
        id,
        domain: domain.into(),
        timezone: timezone.into(),
    })
}

pub const SITES_CHANNEL: &str = "plausible_sites";

/// Tells running servers to reload their site cache now instead of at the next 30 s refresh.
pub async fn notify_sites_changed(pool: &PgPool) -> anyhow::Result<()> {
    sqlx::query("SELECT pg_notify($1, '')")
        .bind(SITES_CHANNEL)
        .execute(pool)
        .await?;
    Ok(())
}

/// Returns the newest salts (current, previous), creating today's if it is missing.
/// Upstream keeps two salts so sessions spanning midnight stay joined.
pub async fn rotate_and_fetch_salts(
    pool: &PgPool,
    fresh: [u8; 16],
) -> anyhow::Result<(Vec<u8>, Option<Vec<u8>>)> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(4242)")
        .execute(&mut *tx)
        .await?;
    let today: Option<(i64,)> = sqlx::query_as(
        "SELECT id FROM salts WHERE inserted_at >= date_trunc('day', now() AT TIME ZONE 'UTC') LIMIT 1",
    )
    .fetch_optional(&mut *tx)
    .await?;
    if today.is_none() {
        sqlx::query("INSERT INTO salts (salt, inserted_at) VALUES ($1, now() AT TIME ZONE 'UTC')")
            .bind(&fresh[..])
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "DELETE FROM salts WHERE id NOT IN (SELECT id FROM salts ORDER BY inserted_at DESC LIMIT 2)",
        )
        .execute(&mut *tx)
        .await?;
    }
    let rows: Vec<(Vec<u8>,)> =
        sqlx::query_as("SELECT salt FROM salts ORDER BY inserted_at DESC LIMIT 2")
            .fetch_all(&mut *tx)
            .await?;
    tx.commit().await?;
    let mut it = rows.into_iter().map(|r| r.0);
    let current = it.next().expect("salt inserted above");
    Ok((current, it.next()))
}
