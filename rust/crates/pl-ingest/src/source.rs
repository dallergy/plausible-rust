//! Port of `Plausible.Ingestion.Source`: referrer source names.
//! Uses upstream's own `priv/ref_inspector/referers.yml` and `priv/custom_sources.json`.

use std::collections::HashMap;
use std::sync::OnceLock;

use url::Url;

use crate::request::Request;

static REFERERS_YML: &str = include_str!("../../../../priv/ref_inspector/referers.yml");
static CUSTOM_SOURCES_JSON: &str = include_str!("../../../../priv/custom_sources.json");

const CUSTOM_SOURCE_SUFFIXES: &[(&str, &str)] = &[
    ("officeapps.live.com", "Microsoft 365"),
    ("wikipedia.org", "Wikipedia"),
];

struct Db {
    /// lowercase domain (may include a path, as in referers.yml) -> source name
    domains: HashMap<String, String>,
    /// lowercase alias -> canonical name (custom sources + all referer names)
    canonical: HashMap<String, String>,
}

fn db() -> &'static Db {
    static DB: OnceLock<Db> = OnceLock::new();
    DB.get_or_init(|| {
        let domains = parse_referers_yml(REFERERS_YML);
        let mut canonical: HashMap<String, String> = HashMap::new();
        for name in domains.values() {
            canonical.insert(name.to_lowercase(), name.clone());
        }
        let custom: HashMap<String, String> =
            serde_json::from_str(CUSTOM_SOURCES_JSON).expect("valid custom_sources.json");
        for (k, v) in custom {
            canonical.insert(v.to_lowercase(), v.clone());
            canonical.insert(k, v);
        }
        Db { domains, canonical }
    })
}

/// Minimal reader for the fixed layout of referers.yml:
/// `medium:` / `  Name:` / `    domains:` / `      - host`.
fn parse_referers_yml(src: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut name: Option<String> = None;
    let mut in_domains = false;
    for line in src.lines() {
        if line.trim_start().starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let t = line.trim();
        match indent {
            0 => {
                name = None;
                in_domains = false;
            }
            2 if t.ends_with(':') => {
                name = Some(t.trim_end_matches(':').trim_matches('"').to_string());
                in_domains = false;
            }
            4 => in_domains = t == "domains:",
            _ if in_domains && t.starts_with("- ") => {
                if let Some(n) = &name {
                    let d = t[2..].trim().trim_matches('"').to_lowercase();
                    out.entry(d).or_insert_with(|| n.clone());
                }
            }
            _ => {}
        }
    }
    out
}

fn canonical(source: &str) -> String {
    db().canonical
        .get(&source.to_lowercase())
        .cloned()
        .unwrap_or_else(|| source.to_string())
}

fn format_referrer_host(u: &Url) -> String {
    let host = u.host_str().unwrap_or("");
    let host = host.strip_prefix("www.").unwrap_or(host);
    if u.scheme() == "android-app" {
        format!("android-app://{host}")
    } else {
        host.to_string()
    }
}

fn valid_referral(req: &Request) -> Option<Url> {
    let r = Url::parse(req.referrer.as_deref()?).ok()?;
    let host = r.host_str().filter(|h| !h.is_empty())?;
    if !matches!(r.scheme(), "http" | "https" | "android-app") || host == "localhost" {
        return None;
    }
    let page_host = req.uri.as_ref().and_then(|u| u.host_str()).unwrap_or("");
    if pl_core::sanitize_hostname(host) == pl_core::sanitize_hostname(page_host) {
        return None;
    }
    Some(r)
}

/// Looks a host (and path) up in referers.yml, trying parent domains as RefInspector does.
/// APPROXIMATION: RefInspector's matching has more rules (e.g. path prefixes); verify with the
/// differential harness.
fn lookup_ref_inspector(u: &Url) -> Option<String> {
    let host = u.host_str()?.to_lowercase();
    let path = u.path().trim_end_matches('/');
    let mut h: &str = &host;
    loop {
        if !path.is_empty() {
            if let Some(n) = db().domains.get(&format!("{h}{path}")) {
                return Some(n.clone());
            }
        }
        if let Some(n) = db().domains.get(h) {
            return Some(n.clone());
        }
        match h.split_once('.') {
            Some((_, rest)) if rest.contains('.') => h = rest,
            _ => return None,
        }
    }
}

pub fn from_referrer(referrer: &str) -> Option<String> {
    let u = Url::parse(referrer.trim()).ok()?;
    let host = format_referrer_host(&u);
    let lower = host.to_lowercase();
    if let Some(n) = db().canonical.get(&lower) {
        return Some(n.clone());
    }
    for (suffix, name) in CUSTOM_SOURCE_SUFFIXES {
        if lower == *suffix || lower.ends_with(&format!(".{suffix}")) {
            return Some((*name).to_string());
        }
    }
    Some(match lookup_ref_inspector(&u) {
        Some(n) => canonical(&n),
        None => host,
    })
}

/// `referrer_source` session attribute.
pub fn resolve(req: &Request) -> String {
    let tagged = req
        .query_param("utm_source")
        .or_else(|| req.query_param("source"))
        .or_else(|| req.query_param("ref"));
    if let Some(t) = tagged {
        return canonical(t);
    }
    valid_referral(req)
        .and_then(|r| from_referrer(r.as_str()))
        .unwrap_or_default()
}

/// `referrer` session attribute: host without `www.` plus path without trailing slash.
pub fn format_referrer(req: &Request) -> String {
    match valid_referral(req) {
        Some(r) => format!(
            "{}{}",
            format_referrer_host(&r),
            r.path().trim_end_matches('/')
        ),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request::parse_request;

    fn req(r: &str, u: &str) -> Request {
        let body = format!(r#"{{"n":"pageview","u":"{u}","d":"e.com","r":"{r}"}}"#);
        parse_request(body.as_bytes()).unwrap()
    }

    #[test]
    fn known_sources() {
        assert_eq!(
            resolve(&req("https://www.google.com/search?q=x", "https://e.com/")),
            "Google"
        );
        assert_eq!(
            resolve(&req("https://chatgpt.com/", "https://e.com/")),
            "ChatGPT"
        );
        assert_eq!(
            resolve(&req("https://en.wikipedia.org/wiki/X", "https://e.com/")),
            "Wikipedia"
        );
        assert_eq!(
            resolve(&req("https://blog.unknown.dev/post/", "https://e.com/")),
            "blog.unknown.dev"
        );
    }

    #[test]
    fn utm_and_self_referral() {
        assert_eq!(
            resolve(&req("", "https://e.com/?utm_source=newsletter")),
            "newsletter"
        );
        assert_eq!(resolve(&req("https://e.com/other", "https://e.com/")), "");
        assert_eq!(
            format_referrer(&req("https://www.news.com/a/", "https://e.com/")),
            "news.com/a"
        );
    }
}
