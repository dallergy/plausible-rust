//! Port of `Plausible.Ingestion.Acquisition.get_channel/5`: the acquisition channel stored
//! with every event and session (ClickHouse computes the same thing as a materialized
//! `acquisition_channel` column; where the Elixir and ClickHouse versions differ in order
//! (Display), the ClickHouse one is followed since that is what the dashboards show). Source categories come from upstream's own
//! `data/ga4-source-categories.csv` (vendored from CE's priv/) plus the custom list below.

use std::collections::HashMap;
use std::sync::OnceLock;

static GA4_CATEGORIES_CSV: &str = include_str!("../data/ga4-source-categories.csv");
static CUSTOM_SOURCES_JSON: &str = include_str!("../data/custom_sources.json");

/// `@custom_source_categories` in acquisition.ex (these win over the CSV).
pub const CUSTOM_SOURCE_CATEGORIES: &[(&str, &str)] = &[
    ("hacker news", "SOURCE_CATEGORY_SOCIAL"),
    ("yahoo!", "SOURCE_CATEGORY_SEARCH"),
    ("gmail", "SOURCE_CATEGORY_EMAIL"),
    ("telegram", "SOURCE_CATEGORY_SOCIAL"),
    ("slack", "SOURCE_CATEGORY_SOCIAL"),
    ("producthunt", "SOURCE_CATEGORY_SOCIAL"),
    ("github", "SOURCE_CATEGORY_SOCIAL"),
    ("steamcommunity.com", "SOURCE_CATEGORY_SOCIAL"),
    ("statics.teams.cdn.office.net", "SOURCE_CATEGORY_SOCIAL"),
    ("vkontakte", "SOURCE_CATEGORY_SOCIAL"),
    ("threads", "SOURCE_CATEGORY_SOCIAL"),
    ("ecosia", "SOURCE_CATEGORY_SEARCH"),
    ("kagi", "SOURCE_CATEGORY_SEARCH"),
    ("brave", "SOURCE_CATEGORY_SEARCH"),
    ("temu.com", "SOURCE_CATEGORY_SHOPPING"),
    ("discord", "SOURCE_CATEGORY_SOCIAL"),
    ("sogou", "SOURCE_CATEGORY_SEARCH"),
    ("microsoft teams", "SOURCE_CATEGORY_SOCIAL"),
    ("bluesky", "SOURCE_CATEGORY_SOCIAL"),
    ("mastodon", "SOURCE_CATEGORY_SOCIAL"),
    ("chatgpt", "SOURCE_CATEGORY_AI_ASSISTANTS"),
    ("claude", "SOURCE_CATEGORY_AI_ASSISTANTS"),
    ("phind", "SOURCE_CATEGORY_AI_ASSISTANTS"),
    ("deepseek", "SOURCE_CATEGORY_AI_ASSISTANTS"),
    ("microsoft copilot", "SOURCE_CATEGORY_AI_ASSISTANTS"),
    ("grok", "SOURCE_CATEGORY_AI_ASSISTANTS"),
    ("google gemini", "SOURCE_CATEGORY_AI_ASSISTANTS"),
    ("perplexity", "SOURCE_CATEGORY_AI_ASSISTANTS"),
    ("x (twitter)", "SOURCE_CATEGORY_SOCIAL"),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Cat {
    Search,
    Shopping,
    Social,
    Video,
    Email,
    Ai,
}

struct Db {
    categories: HashMap<Box<str>, Cat>,
    paid_sources: Vec<String>,
}

fn cat(s: &str) -> Option<Cat> {
    Some(match s {
        "SOURCE_CATEGORY_SEARCH" => Cat::Search,
        "SOURCE_CATEGORY_SHOPPING" => Cat::Shopping,
        "SOURCE_CATEGORY_SOCIAL" => Cat::Social,
        "SOURCE_CATEGORY_VIDEO" => Cat::Video,
        "SOURCE_CATEGORY_EMAIL" => Cat::Email,
        "SOURCE_CATEGORY_AI_ASSISTANTS" => Cat::Ai,
        _ => return None,
    })
}

/// `(source, category)` pairs as upstream's `@source_categories` map holds them.
pub fn source_categories() -> Vec<(String, &'static str)> {
    let mut map: HashMap<String, &'static str> = HashMap::new();
    for line in GA4_CATEGORIES_CSV.lines() {
        if let Some((s, c)) = line.split_once(',') {
            map.insert(s.to_string(), c.trim());
        }
    }
    for (s, c) in CUSTOM_SOURCE_CATEGORIES {
        map.insert((*s).to_string(), c);
    }
    let mut v: Vec<_> = map.into_iter().filter(|(_, c)| cat(c).is_some()).collect();
    v.sort();
    v
}

/// `Plausible.Ingestion.Source.paid_sources/0`.
pub fn paid_sources() -> Vec<String> {
    let custom: HashMap<String, String> =
        serde_json::from_str(CUSTOM_SOURCES_JSON).expect("valid custom_sources.json");
    let mut v: Vec<String> = custom
        .into_keys()
        .filter(|k| k.ends_with("ads") || k.ends_with("ad"))
        .collect();
    v.push("adwords".into());
    v.sort();
    v.dedup();
    v
}

fn db() -> &'static Db {
    static DB: OnceLock<Db> = OnceLock::new();
    DB.get_or_init(|| Db {
        categories: source_categories()
            .into_iter()
            .filter_map(|(s, c)| Some((s.into_boxed_str(), cat(c)?)))
            .collect(),
        paid_sources: paid_sources(),
    })
}

fn paid_medium(m: &str) -> bool {
    // match(utm_medium, '^(.*cp.*|ppc|retargeting|paid.*)$')
    m.contains("cp") || m == "ppc" || m == "retargeting" || m.starts_with("paid")
}

fn shopping_campaign(c: &str) -> bool {
    // '^(.*(([^a-df-z]|^)shop|shopping).*)$'
    if c.contains("shopping") {
        return true;
    }
    let b = c.as_bytes();
    let mut i = 0;
    while let Some(pos) = c[i..].find("shop") {
        let at = i + pos;
        if at == 0 {
            return true;
        }
        let prev = b[at - 1];
        if !(prev.is_ascii_lowercase() && prev != b'e') {
            return true;
        }
        i = at + 1;
    }
    false
}

/// Channel name for a session's acquisition attributes.
pub fn get_channel(
    source: &str,
    utm_medium: &str,
    utm_campaign: &str,
    utm_source: &str,
    click_id_param: &str,
) -> &'static str {
    let source = source.to_lowercase();
    let medium = utm_medium.to_lowercase();
    let campaign = utm_campaign.to_lowercase();
    let usource = utm_source.to_lowercase();
    let db = db();
    let category = db.categories.get(source.as_str()).copied();
    let is = |c: Cat| category == Some(c);
    let paid_source = db.paid_sources.binary_search(&usource).is_ok();
    let email_tag = |s: &str| {
        ["email", "e-mail", "e_mail", "e mail", "newsletter"]
            .iter()
            .any(|t| s.contains(t))
    };
    let pm = paid_medium(&medium);
    if campaign.contains("cross-network") {
        "Cross-network"
    } else if ["display", "banner", "expandable", "interstitial", "cpm"].contains(&medium.as_str())
    {
        "Display"
    } else if (is(Cat::Shopping) || shopping_campaign(&campaign)) && pm {
        "Paid Shopping"
    } else if (is(Cat::Search) && (pm || paid_source))
        || (source == "google" && click_id_param == "gclid")
        || (source == "bing" && click_id_param == "msclkid")
    {
        "Paid Search"
    } else if is(Cat::Social) && (pm || paid_source) {
        "Paid Social"
    } else if is(Cat::Video) && (pm || paid_source) {
        "Paid Video"
    } else if pm {
        "Paid Other"
    } else if is(Cat::Shopping) || shopping_campaign(&campaign) {
        "Organic Shopping"
    } else if is(Cat::Social)
        || [
            "social",
            "social-network",
            "social-media",
            "sm",
            "social network",
            "social media",
        ]
        .contains(&medium.as_str())
    {
        "Organic Social"
    } else if is(Cat::Video) || medium.contains("video") {
        "Organic Video"
    } else if is(Cat::Ai) {
        "AI Assistants"
    } else if is(Cat::Search) {
        "Organic Search"
    } else if is(Cat::Email) || email_tag(&usource) || email_tag(&medium) {
        "Email"
    } else if medium == "affiliate" {
        "Affiliates"
    } else if medium == "audio" {
        "Audio"
    } else if usource == "sms" || medium == "sms" {
        "SMS"
    } else if medium.ends_with("push")
        || medium.contains("mobile")
        || medium.contains("notification")
        || source == "firebase"
    {
        "Mobile Push Notifications"
    } else if ["referral", "app", "link"].contains(&medium.as_str()) || !source.is_empty() {
        "Referral"
    } else {
        "Direct"
    }
}

#[cfg(test)]
mod tests {
    use super::get_channel as ch;
    #[test]
    fn channels() {
        assert_eq!(ch("", "", "", "", ""), "Direct");
        assert_eq!(ch("Google", "", "", "", ""), "Organic Search");
        assert_eq!(ch("Google", "", "", "", "gclid"), "Paid Search");
        assert_eq!(ch("Google", "cpc", "", "", ""), "Paid Search");
        assert_eq!(ch("Facebook", "", "", "", ""), "Organic Social");
        assert_eq!(ch("Facebook", "", "", "facebook_ad", ""), "Paid Social");
        assert_eq!(ch("ChatGPT", "", "", "", ""), "AI Assistants");
        assert_eq!(ch("", "email", "", "", ""), "Email");
        assert_eq!(ch("", "", "spring-shop", "", ""), "Organic Shopping");
        assert_eq!(ch("", "", "workshop", "", ""), "Direct");
        assert_eq!(ch("", "", "", "", ""), "Direct");
        assert_eq!(ch("example.com", "", "", "", ""), "Referral");
        assert_eq!(ch("YouTube", "", "", "", ""), "Organic Video");
        assert_eq!(ch("", "display", "", "", ""), "Display");
        assert_eq!(ch("", "", "x-cross-network", "", ""), "Cross-network");
    }
}
