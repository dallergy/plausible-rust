//! Domain types shared by every crate. No I/O lives here.

use serde::Serialize;
use time::PrimitiveDateTime;

/// A site as the ingest path and stats engine need it.
#[derive(Debug, Clone, Serialize)]
pub struct Site {
    pub id: i64,
    pub domain: String,
    pub timezone: String,
}

/// One row of the `events` table. Field names mirror upstream `events_v2`.
#[derive(Debug, Clone, Default)]
pub struct Event {
    pub site_id: i64,
    pub timestamp: Option<PrimitiveDateTime>,
    pub name: String,
    pub hostname: String,
    pub pathname: String,
    pub user_id: i64,
    pub session_id: i64,
    pub referrer: String,
    pub referrer_source: String,
    pub click_id_param: String,
    pub utm_medium: String,
    pub utm_source: String,
    pub utm_campaign: String,
    pub utm_content: String,
    pub utm_term: String,
    pub country_code: String,
    pub subdivision1_code: String,
    pub subdivision2_code: String,
    pub city_geoname_id: i32,
    pub screen_size: String,
    pub operating_system: String,
    pub operating_system_version: String,
    pub browser: String,
    pub browser_version: String,
    pub meta_keys: Vec<String>,
    pub meta_values: Vec<String>,
    /// 255 = missing, as upstream.
    pub scroll_depth: i16,
    pub engagement_time: i64,
    pub interactive: bool,
}

/// One row of the `sessions` table. Mutable: updated in place on every event.
#[derive(Debug, Clone)]
pub struct Session {
    pub site_id: i64,
    pub session_id: i64,
    pub user_id: i64,
    pub hostname: String,
    pub start: PrimitiveDateTime,
    pub timestamp: PrimitiveDateTime,
    pub duration: i32,
    pub is_bounce: bool,
    pub entry_page: String,
    pub exit_page: String,
    pub exit_page_hostname: String,
    pub pageviews: i32,
    pub events: i32,
    pub entry_meta_keys: Vec<String>,
    pub entry_meta_values: Vec<String>,
    pub referrer: String,
    pub referrer_source: String,
    pub click_id_param: String,
    pub utm_medium: String,
    pub utm_source: String,
    pub utm_campaign: String,
    pub utm_content: String,
    pub utm_term: String,
    pub country_code: String,
    pub subdivision1_code: String,
    pub subdivision2_code: String,
    pub city_geoname_id: i32,
    pub screen_size: String,
    pub operating_system: String,
    pub operating_system_version: String,
    pub browser: String,
    pub browser_version: String,
}

/// Upstream `Plausible.Ingestion.Request.sanitize_hostname/1`: trim, drop a leading `www.`.
pub fn sanitize_hostname(host: &str) -> String {
    let h = host.trim();
    h.strip_prefix("www.").unwrap_or(h).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hostname() {
        assert_eq!(sanitize_hostname(" www.example.com "), "example.com");
        assert_eq!(sanitize_hostname("blog.example.com"), "blog.example.com");
    }
}
