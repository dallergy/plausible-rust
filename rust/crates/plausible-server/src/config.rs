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
    pub base_url: Option<String>,
    pub maxmind_license_key: Option<String>,
    pub maxmind_edition: String,
    pub ip_geolocation_db: Option<String>,
    pub persistent_cache_dir: std::path::PathBuf,
    pub admin_api_key: Option<String>,
    pub admin_email: Option<String>,
}

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

fn non_empty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Plausible CE variables that are accepted but have no effect yet, because the feature
/// is not ported. Logged once at start so nobody assumes they work.
pub const NOT_YET_USED: &[&str] = &[
    "TOTP_VAULT_KEY",
    "DISABLE_REGISTRATION",
    "ENABLE_EMAIL_VERIFICATION",
    "CLICKHOUSE_DATABASE_URL",
    "GOOGLE_CLIENT_ID",
    "GOOGLE_CLIENT_SECRET",
    "GEONAMES_SOURCE_FILE",
    "MAILER_ADAPTER",
    "MAILER_EMAIL",
    "MAILER_NAME",
    "SMTP_HOST_ADDR",
    "SMTP_HOST_PORT",
    "SMTP_USER_NAME",
    "SMTP_USER_PWD",
    "SMTP_HOST_SSL_ENABLED",
    "POSTMARK_API_KEY",
    "MAILGUN_API_KEY",
    "MAILGUN_DOMAIN",
    "MAILGUN_BASE_URI",
    "MANDRILL_API_KEY",
    "SENDGRID_API_KEY",
];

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
            base_url: non_empty("BASE_URL"),
            maxmind_license_key: non_empty("MAXMIND_LICENSE_KEY"),
            maxmind_edition: non_empty("MAXMIND_EDITION").unwrap_or_else(|| "GeoLite2-City".into()),
            ip_geolocation_db: non_empty("IP_GEOLOCATION_DB"),
            persistent_cache_dir: non_empty("PERSISTENT_CACHE_DIR")
                .unwrap_or_else(|| "/var/lib/plausible".into())
                .into(),
            admin_email: non_empty("ADMIN_EMAIL"),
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
