//! Environment configuration. Names follow Plausible CE where an equivalent exists.

pub struct Config {
    pub database_url: String,
    pub listen: String,
    pub secret_key_base: String,
    pub db_pool_size: u32,
    pub worker_threads: usize,
    pub session_cache_size: usize,
    pub trust_cdn_country: bool,
    pub sites: String,
    pub admin_api_key: Option<String>,
}

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        let secret_key_base = std::env::var("SECRET_KEY_BASE")
            .map_err(|_| anyhow::anyhow!("SECRET_KEY_BASE is required (same value as your CE install to keep API keys valid)"))?;
        if secret_key_base.len() < 64 {
            anyhow::bail!("SECRET_KEY_BASE must be at least 64 bytes");
        }
        let port = env_or("PORT", "8000");
        Ok(Self {
            database_url: env_or(
                "DATABASE_URL",
                "postgres://postgres:postgres@localhost:5432/plausible",
            ),
            listen: env_or(
                "LISTEN_ADDR",
                &format!("{}:{port}", env_or("LISTEN_IP", "0.0.0.0")),
            ),
            secret_key_base,
            db_pool_size: env_or("DATABASE_POOL_SIZE", "8").parse()?,
            worker_threads: env_or("WORKER_THREADS", "2").parse()?,
            session_cache_size: env_or("SESSION_CACHE_SIZE", "60000").parse()?,
            sites: env_or("SITES", ""),
            admin_api_key: std::env::var("ADMIN_API_KEY")
                .ok()
                .filter(|k| k.len() >= 32),
            trust_cdn_country: matches!(
                env_or("TRUST_CDN_COUNTRY_HEADER", "false").as_str(),
                "true" | "1"
            ),
        })
    }
}
