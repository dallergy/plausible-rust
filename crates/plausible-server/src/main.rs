//! plausible-rs: a lean Plausible CE server on Postgres only.
#![allow(clippy::type_complexity, clippy::too_many_arguments)]

mod access;
mod accounts;
mod api;
mod auth;
mod config;
mod crypto;
mod csv_export;
mod favicon;
mod geo_names;
mod geoip;
mod gsc;
mod io_routes;
mod plugins_api;
mod query_v2;
mod remote_ip;
mod reports;
mod segments;
mod share;
mod sites;
mod static_files;
mod teams;
mod web;

pub const PRODUCT_NAME: &str = "Plausible CE";

use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use pl_ingest::pipeline::{Ingestor, Salts};
use pl_ingest::sessions::SessionStore;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// mimalloc's `mi_option_purge_delay` (v2 enum value). 0 returns freed pages to the OS
/// at once, so RSS falls back to baseline after a traffic burst instead of plateauing.
const MI_OPTION_PURGE_DELAY: libmimalloc_sys::mi_option_t = 15;

fn main() -> anyhow::Result<()> {
    if std::env::var_os("MIMALLOC_PURGE_DELAY").is_none() {
        // SAFETY: plain option setter, no pointers involved.
        unsafe { libmimalloc_sys::mi_option_set(MI_OPTION_PURGE_DELAY, 0) };
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,sqlx=warn".into()),
        )
        .init();
    if std::env::args().nth(1).as_deref() == Some("password-strength") {
        return accounts::password_strength_cli();
    }
    if std::env::args().nth(1).as_deref() == Some("healthcheck") {
        return healthcheck();
    }
    let cfg = config::Config::from_env()?;
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(cfg.worker_threads)
        .thread_stack_size(256 * 1024)
        .max_blocking_threads(2)
        .enable_all()
        .build()?
        .block_on(run(cfg))
}

async fn run(cfg: config::Config) -> anyhow::Result<()> {
    let pool = pl_db::connect(&cfg.database_url, cfg.db_pool_size).await?;
    pl_db::migrate(&pool).await?;
    pl_db::ensure_partitions(&pool, 2).await?;
    {
        let (pool, file) = (pool.clone(), cfg.geonames_source_file.clone());
        tokio::spawn(async move {
            if let Err(e) = pl_db::locations::seed(&pool, file.as_deref()).await {
                tracing::warn!(error = %e, "location names not loaded");
            }
        });
    }

    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("create-site") => {
            let domain = args
                .get(1)
                .ok_or_else(|| anyhow::anyhow!("usage: create-site <domain> [timezone]"))?;
            let tz = args.get(2).map(String::as_str).unwrap_or("Etc/UTC");
            let (_, team_id) = bootstrap_owner(&pool, &cfg).await?;
            let site = pl_db::create_site(&pool, domain, tz, Some(team_id)).await?;
            println!("{}", serde_json::to_string(&site)?);
            return Ok(());
        }
        Some("create-api-key") => {
            let name = args.get(1).map(String::as_str).unwrap_or("default");
            let (user_id, _) = bootstrap_owner(&pool, &cfg).await?;
            let key =
                auth::create_api_key(&pool, &cfg.secret_key_base, user_id, None, name).await?;
            println!("{key}");
            return Ok(());
        }
        Some("migrate") => return Ok(()),
        Some(other) if other != "serve" => anyhow::bail!("unknown command {other}"),
        _ => {}
    }

    bootstrap(&pool, &cfg).await?;

    let sites: pl_ingest::SiteMap = Arc::new(RwLock::new(HashMap::new()));
    refresh_sites(&pool, &sites).await?;
    let (current, previous) = pl_db::rotate_and_fetch_salts(&pool, rand::random()).await?;

    if let Some(url) = &cfg.base_url {
        tracing::info!(base_url = %url, "starting");
    }
    let unused: Vec<&str> = config::NOT_YET_USED
        .iter()
        .copied()
        .filter(|k| std::env::var(k).is_ok_and(|v| !v.trim().is_empty()))
        .collect();
    if !unused.is_empty() {
        tracing::warn!(
            ?unused,
            "these Plausible CE settings are not supported yet and are ignored"
        );
    }
    let geo = pl_ingest::geo::Geo::default();
    geoip::start(&cfg, geo.clone());

    let (writer, writer_join) = pl_db::writer::spawn(pool.clone(), Default::default());
    let ingestor = Arc::new(Ingestor {
        sites: sites.clone(),
        salts: RwLock::new(Salts { current, previous }),
        sessions: SessionStore::new(cfg.session_cache_size),
        writer,
        geo,
        places_seen: Default::default(),
    });

    let base_url = cfg
        .base_url
        .clone()
        .unwrap_or_else(|| {
            format!(
                "http://localhost:{}",
                cfg.listen.rsplit(':').next().unwrap_or("8000")
            )
        })
        .trim_end_matches('/')
        .to_string();
    let base_host = url::Url::parse(&base_url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_else(|| "localhost".into());
    let mailer = std::sync::Arc::new(pl_mail::Mailer::from_env(&base_host)?);
    let web = std::sync::Arc::new(web::WebConfig {
        secure_cookies: base_url.starts_with("https://"),
        base_url,
        registration: cfg.registration,
        email_verification: cfg.email_verification,
        vault: crypto::Vault::from_env(&cfg.secret_key_base)?,
        mailer_configured: mailer.is_configured(),
        limiter: Default::default(),
    });

    let state = api::AppState {
        pool: pool.clone(),
        ingestor: ingestor.clone(),
        secret_key_base: cfg.secret_key_base.clone(),
        trust_cdn_country: cfg.trust_cdn_country,
        web,
        statics: std::sync::Arc::new(static_files::StaticConfig::from_env()),
    };

    let mut runner = pl_db::jobs::Runner::new(pool.clone());
    pl_mail::register_worker(&mut runner, mailer);
    sites::register_workers(&mut runner, pool.clone());
    pl_io::register_workers(
        &mut runner,
        pool.clone(),
        pl_io::workers::IoConfig::from_env(),
    );
    reports::register_workers(&mut runner, state.clone());
    let jobs = runner.spawn();
    let cron = {
        let st = state.clone();
        tokio::spawn(async move {
            let mut cron = reports::Cron::new();
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                cron.tick(&st).await;
            }
        })
    };

    let bg = spawn_background(pool.clone(), sites, ingestor.clone());

    let listener = tokio::net::TcpListener::bind(&cfg.listen).await?;
    tracing::info!(addr = %cfg.listen, "listening");
    axum::serve(
        listener,
        api::router(state).into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;

    tracing::info!("shutting down; flushing buffers");
    bg.abort();
    jobs.abort();
    cron.abort();
    // Dropping the last writer handle lets the writer flush and exit.
    drop(Arc::try_unwrap(ingestor).ok());
    let _ = tokio::time::timeout(Duration::from_secs(10), writer_join).await;
    pool.close().await;
    Ok(())
}

/// Container-friendly setup from env, idempotent on every start:
/// `SITES="a.com:Asia/Kolkata,b.org"` creates sites; `ADMIN_API_KEY` registers a Stats API key.
async fn bootstrap(pool: &pl_db::sqlx::PgPool, cfg: &config::Config) -> anyhow::Result<()> {
    let entries: Vec<&str> = cfg
        .sites
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if entries.is_empty() && cfg.admin_api_key.is_none() {
        return Ok(());
    }
    let (user_id, team_id) = bootstrap_owner(pool, cfg).await?;
    for entry in entries {
        let (domain, tz) = entry.split_once(':').unwrap_or((entry, "Etc/UTC"));
        pl_db::create_site(pool, domain.trim(), tz.trim(), Some(team_id)).await?;
        tracing::info!(domain, "site ready");
    }
    if let Some(key) = cfg.admin_api_key.as_deref() {
        auth::ensure_api_key(pool, &cfg.secret_key_base, user_id, None, "admin", key).await?;
    }
    Ok(())
}

/// Owner for sites and keys made from env vars or the CLI: `ADMIN_EMAIL`, or else the first
/// existing team owner, or else a passwordless `admin@localhost`. A passwordless owner can be
/// claimed on first launch by registering with the same email (see accounts).
async fn bootstrap_owner(
    pool: &pl_db::sqlx::PgPool,
    cfg: &config::Config,
) -> anyhow::Result<(i64, i64)> {
    if let Some(email) = cfg.admin_email.as_deref() {
        return pl_db::ensure_owner(pool, email, "Admin").await;
    }
    let existing: Option<(i64, i64)> = pl_db::sqlx::query_as(
        "SELECT user_id, team_id FROM team_memberships WHERE role = 'owner' ORDER BY id LIMIT 1",
    )
    .fetch_optional(pool)
    .await?;
    match existing {
        Some(x) => Ok(x),
        None => pl_db::ensure_owner(pool, "admin@localhost", "Admin").await,
    }
}

/// `plausible-rs healthcheck`: for container HEALTHCHECKs in images without curl.
fn healthcheck() -> anyhow::Result<()> {
    use std::io::{Read, Write};
    let port = std::env::var("PORT").unwrap_or_else(|_| "8000".into());
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port.parse::<u16>()?))?;
    s.set_read_timeout(Some(Duration::from_secs(3)))?;
    s.write_all(b"GET /api/system/health/ready HTTP/1.0\r\nHost: localhost\r\n\r\n")?;
    let mut buf = [0u8; 16];
    s.read_exact(&mut buf[..12])?;
    if &buf[9..12] == b"200" {
        Ok(())
    } else {
        anyhow::bail!("unhealthy")
    }
}

async fn refresh_sites(
    pool: &pl_db::sqlx::PgPool,
    sites: &pl_ingest::SiteMap,
) -> anyhow::Result<()> {
    let fresh: HashMap<_, _> = pl_db::load_sites(pool)
        .await?
        .into_iter()
        .map(|s| (s.domain.clone(), s))
        .collect();
    *sites.write().unwrap() = fresh;
    Ok(())
}

fn spawn_background(
    pool: pl_db::sqlx::PgPool,
    sites: pl_ingest::SiteMap,
    ingestor: Arc<Ingestor>,
) -> tokio::task::JoinHandle<()> {
    let (lpool, lsites) = (pool.clone(), sites.clone());
    tokio::spawn(async move {
        // Reload sites as soon as one is created (LISTEN/NOTIFY), not only every 30 s.
        loop {
            let res: anyhow::Result<()> = async {
                let mut l = pl_db::sqlx::postgres::PgListener::connect_with(&lpool).await?;
                l.listen(pl_db::SITES_CHANNEL).await?;
                loop {
                    l.recv().await?;
                    refresh_sites(&lpool, &lsites).await?;
                }
            }
            .await;
            if let Err(e) = res {
                tracing::warn!(error = %e, "site listener failed; retrying in 5 s");
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(30));
        let mut n: u64 = 0;
        loop {
            tick.tick().await;
            n += 1;
            if let Err(e) = refresh_sites(&pool, &sites).await {
                tracing::warn!(error = %e, "site refresh failed");
            }
            if n.is_multiple_of(10) {
                let evicted = ingestor.sessions.evict_idle(now_utc());
                tracing::debug!(evicted, "idle sessions evicted");
                match pl_db::rotate_and_fetch_salts(&pool, rand::random()).await {
                    Ok((current, previous)) => {
                        *ingestor.salts.write().unwrap() = Salts { current, previous };
                    }
                    Err(e) => tracing::warn!(error = %e, "salt rotation failed"),
                }
            }
            if n.is_multiple_of(120) {
                if let Err(e) = pl_db::ensure_partitions(&pool, 2).await {
                    tracing::warn!(error = %e, "partition maintenance failed");
                }
            }
        }
    })
}

fn now_utc() -> time::PrimitiveDateTime {
    let n = time::OffsetDateTime::now_utc();
    time::PrimitiveDateTime::new(n.date(), n.time())
}

async fn shutdown_signal() {
    let ctrl_c = tokio::signal::ctrl_c();
    #[cfg(unix)]
    let term = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("signal handler")
            .recv()
            .await;
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! { _ = ctrl_c => {}, _ = term => {} }
}
