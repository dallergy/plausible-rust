//! Postgres access: pool, migrations, partitions, salts, site cache and the batched writer.

pub mod copy;
pub mod jobs;
pub mod locations;
pub mod writer;

use std::time::Duration;

use pl_core::Site;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{ConnectOptions, PgPool};

pub use sqlx;

/// Opens a small pool. Few connections keep both our RSS and Postgres' low.
pub async fn connect(url: &str, max_connections: u32) -> anyhow::Result<PgPool> {
    let opts: PgConnectOptions = url
        .parse::<PgConnectOptions>()
        .map_err(|e| {
            anyhow::anyhow!(
                "DATABASE_URL is not a valid Postgres URL ({e}); expected \
                 postgres://user:password@host:5432/dbname, with special characters in the \
                 password percent-encoded"
            )
        })?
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

/// Oldest Postgres the schema works on: partitioned tables with ON CONFLICT and
/// `EXECUTE FUNCTION` triggers need PG 11; 12 is the oldest still tested here and by CE.
pub const MIN_POSTGRES: i32 = 120000;

/// Runs our migrations. Migration 0001 is Plausible CE's own Postgres schema; when we start
/// on a database that CE already created (it has `users` but no `_sqlx_migrations` row 1),
/// 0001 is recorded as applied without running, so CE data is adopted in place.
pub async fn migrate(pool: &PgPool) -> anyhow::Result<()> {
    let version: String = sqlx::query_scalar("SHOW server_version_num")
        .fetch_one(pool)
        .await?;
    let num: i32 = version.trim().parse().unwrap_or(0);
    if num < MIN_POSTGRES {
        let full: String = sqlx::query_scalar("SHOW server_version")
            .fetch_one(pool)
            .await
            .unwrap_or_default();
        anyhow::bail!(
            "Postgres {full} is too old: plausible-rs needs Postgres 12 or newer \
             (16 or 17 recommended, e.g. the postgres:17-alpine image)"
        );
    }
    let migrator = sqlx::migrate!("./migrations");
    adopt_ce_database(pool, &migrator).await?;
    migrator.run(pool).await?;
    Ok(())
}

async fn adopt_ce_database(
    pool: &PgPool,
    migrator: &sqlx::migrate::Migrator,
) -> anyhow::Result<()> {
    let has_users: bool = sqlx::query_scalar("SELECT to_regclass('public.users') IS NOT NULL")
        .fetch_one(pool)
        .await?;
    if !has_users {
        return Ok(());
    }
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS _sqlx_migrations (
            version BIGINT PRIMARY KEY,
            description TEXT NOT NULL,
            installed_on TIMESTAMPTZ NOT NULL DEFAULT now(),
            success BOOLEAN NOT NULL,
            checksum BYTEA NOT NULL,
            execution_time BIGINT NOT NULL)",
    )
    .execute(pool)
    .await?;
    let Some(m) = migrator.iter().find(|m| m.version == 1) else {
        return Ok(());
    };
    let res = sqlx::query(
        "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time)
         VALUES ($1, $2, true, $3, 0) ON CONFLICT (version) DO NOTHING",
    )
    .bind(m.version)
    .bind(&*m.description)
    .bind(&*m.checksum)
    .execute(pool)
    .await?;
    if res.rows_affected() == 1 {
        let ce_version: Option<i64> =
            sqlx::query_scalar("SELECT max(version) FROM schema_migrations")
                .fetch_one(pool)
                .await?;
        tracing::info!(?ce_version, "adopted an existing Plausible CE database");
        if ce_version.unwrap_or(0) < CE_SCHEMA_VERSION {
            tracing::warn!(
                ?ce_version,
                expected = CE_SCHEMA_VERSION,
                "this CE database is older than the schema we target; upgrade CE first or expect missing columns"
            );
        }
    }
    Ok(())
}

/// Newest CE (Ecto) migration that migration 0001 corresponds to.
pub const CE_SCHEMA_VERSION: i64 = 20251211110619;

/// Ensures partitions exist for last month through `months_ahead` months ahead.
pub async fn ensure_partitions(pool: &PgPool, months_ahead: i32) -> anyhow::Result<()> {
    sqlx::query("SELECT pl_ensure_partitions((now() - interval '1 month')::date, $1)")
        .bind(months_ahead)
        .execute(pool)
        .await?;
    Ok(())
}

/// Loads every site with its Shields rules (one query per rule table).
pub async fn load_sites(pool: &PgPool) -> anyhow::Result<Vec<Site>> {
    use std::collections::HashMap;
    let rows: Vec<(i64, String, String)> = sqlx::query_as("SELECT id, domain, timezone FROM sites")
        .fetch_all(pool)
        .await?;
    let mut shields: HashMap<i64, pl_core::Shields> = HashMap::new();
    let ips: Vec<(i64, String)> = sqlx::query_as(
        "SELECT site_id, host(inet) FROM shield_rules_ip WHERE action = 'deny' AND inet IS NOT NULL",
    )
    .fetch_all(pool)
    .await?;
    for (sid, ip) in ips {
        if let Ok(a) = ip.parse() {
            shields.entry(sid).or_default().ips.push(a);
        }
    }
    let countries: Vec<(i64, String)> = sqlx::query_as(
        "SELECT site_id, upper(country_code) FROM shield_rules_country WHERE action = 'deny'",
    )
    .fetch_all(pool)
    .await?;
    for (sid, cc) in countries {
        shields.entry(sid).or_default().countries.push(cc);
    }
    let pages: Vec<(i64, String)> = sqlx::query_as(
        "SELECT site_id, page_path_pattern FROM shield_rules_page WHERE action = 'deny'",
    )
    .fetch_all(pool)
    .await?;
    for (sid, re) in pages {
        shields
            .entry(sid)
            .or_default()
            .pages
            .push(pl_core::Glob::from_ce_regex(&re));
    }
    let hosts: Vec<(i64, String)> = sqlx::query_as(
        "SELECT site_id, hostname_pattern FROM shield_rules_hostname WHERE action = 'allow'",
    )
    .fetch_all(pool)
    .await?;
    for (sid, re) in hosts {
        shields
            .entry(sid)
            .or_default()
            .hostnames
            .get_or_insert_with(Vec::new)
            .push(pl_core::Glob::from_ce_regex(&re));
    }
    Ok(rows
        .into_iter()
        .map(|(id, domain, timezone)| {
            let mut s = Site::new(id, domain, timezone);
            if let Some(sh) = shields.remove(&id) {
                s.shields = std::sync::Arc::new(sh);
            }
            s
        })
        .collect())
}

/// Creates a site (or updates its timezone), owned by `team_id` when given.
pub async fn create_site(
    pool: &PgPool,
    domain: &str,
    timezone: &str,
    team_id: Option<i64>,
) -> anyhow::Result<Site> {
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO sites (domain, timezone, team_id, inserted_at, updated_at)
         VALUES ($1, $2, $3, now() AT TIME ZONE 'UTC', now() AT TIME ZONE 'UTC')
         ON CONFLICT (domain) DO UPDATE SET timezone = EXCLUDED.timezone,
           team_id = COALESCE(sites.team_id, EXCLUDED.team_id), updated_at = EXCLUDED.updated_at
         RETURNING id",
    )
    .bind(domain)
    .bind(timezone)
    .bind(team_id)
    .fetch_one(pool)
    .await?;
    notify_sites_changed(pool).await?;
    Ok(Site::new(id, domain.into(), timezone.into()))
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

/// Finds or creates a user with this email plus their personal team (CE: "My Personal Sites",
/// role owner). Returns (user_id, team_id). The user has no password until they set one.
pub async fn ensure_owner(pool: &PgPool, email: &str, name: &str) -> anyhow::Result<(i64, i64)> {
    let mut tx = pool.begin().await?;
    let user_id: i64 = sqlx::query_scalar(
        "INSERT INTO users (email, name, inserted_at, updated_at, email_verified)
         VALUES ($1, $2, now() AT TIME ZONE 'UTC', now() AT TIME ZONE 'UTC', true)
         ON CONFLICT (email) DO UPDATE SET email = EXCLUDED.email RETURNING id",
    )
    .bind(email)
    .bind(name)
    .fetch_one(&mut *tx)
    .await?;
    let team_id: Option<i64> = sqlx::query_scalar(
        "SELECT team_id FROM team_memberships WHERE user_id = $1 AND role = 'owner'
         ORDER BY id LIMIT 1",
    )
    .bind(user_id)
    .fetch_optional(&mut *tx)
    .await?;
    let team_id = match team_id {
        Some(t) => t,
        None => {
            let t: i64 = sqlx::query_scalar(
                "INSERT INTO teams (name, inserted_at, updated_at)
                 VALUES ('My Personal Sites', now() AT TIME ZONE 'UTC', now() AT TIME ZONE 'UTC')
                 RETURNING id",
            )
            .fetch_one(&mut *tx)
            .await?;
            sqlx::query(
                "INSERT INTO team_memberships (role, user_id, team_id, inserted_at, updated_at)
                 VALUES ('owner', $1, $2, now() AT TIME ZONE 'UTC', now() AT TIME ZONE 'UTC')",
            )
            .bind(user_id)
            .bind(t)
            .execute(&mut *tx)
            .await?;
            t
        }
    };
    tx.commit().await?;
    Ok((user_id, team_id))
}
