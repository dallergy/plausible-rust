//! Port of `Plausible.Ingestion.Event.build_and_buffer/1` (CE pipeline).
//! IP classification comes from the `x-plausible-ip-type` header, as CE reads it.
//! The verification agent drop is EE only upstream.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use pl_core::{Event, Site};
use pl_db::writer::{WriteOp, WriterHandle};
use time::{OffsetDateTime, PrimitiveDateTime};

use crate::request::Request;
use crate::sessions::{Change, SessionStore};
use crate::{source, ua, user_id};

pub type SiteMap = Arc<RwLock<HashMap<String, Site>>>;

#[derive(Debug, PartialEq, Eq)]
pub enum DropReason {
    NotFound,
    Bot,
    NoSessionForEngagement,
    /// CE drop reasons from Shields.
    SiteHostnameAllowlist,
    SitePageBlocklist,
    SiteIpBlocklist,
    SiteCountryBlocklist,
    /// `x-plausible-ip-type: dc_ip` / `threat_ip` (CE's `drop_datacenter_ip`, `drop_threat_ip`).
    DcIp,
    ThreatIp,
}

#[derive(Debug, Default)]
pub struct Outcome {
    pub buffered: usize,
    pub dropped: Vec<DropReason>,
}

pub struct Salts {
    pub current: Vec<u8>,
    pub previous: Option<Vec<u8>>,
}

pub struct Ingestor {
    pub sites: SiteMap,
    pub salts: RwLock<Salts>,
    pub sessions: SessionStore,
    pub writer: WriterHandle,
    pub geo: crate::geo::Geo,
    /// Region codes and city ids whose names were already sent to `location_names`.
    pub places_seen: std::sync::Mutex<std::collections::HashSet<String>>,
}

const CLICK_ID_PARAMS: &[&str] = &["gclid", "gbraid", "wbraid", "msclkid", "fbclid", "twclid"];

fn now_utc() -> PrimitiveDateTime {
    let n = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    PrimitiveDateTime::new(n.date(), n.time())
}

impl Ingestor {
    fn note_places(&self, loc: &crate::geo::Location) {
        let places = [
            (loc.country_code.clone(), &loc.country_name),
            (loc.subdivision1_code.clone(), &loc.region_name),
            (loc.city_geoname_id.to_string(), &loc.city_name),
        ];
        for (code, name) in places {
            if code.is_empty() || code == "0" || name.is_empty() {
                continue;
            }
            let mut seen = self.places_seen.lock().unwrap();
            if seen.len() > 50_000 {
                seen.clear();
            }
            if seen.insert(code.clone()) {
                drop(seen);
                self.writer.send(WriteOp::Place(Box::new((
                    code,
                    name.clone(),
                    loc.country_code.clone(),
                ))));
            }
        }
    }

    /// `country` is an ISO 3166-1 alpha-2 code from a trusted CDN header, when enabled.
    /// DIVERGENCE: upstream only uses its GeoIP database; GeoIP is not ported yet.
    pub fn ingest(
        &self,
        req: &Request,
        user_agent: &str,
        remote_ip: &str,
        country: Option<&str>,
        ip_type: Option<&str>,
    ) -> Outcome {
        self.ingest_at(req, user_agent, remote_ip, country, ip_type, now_utc())
    }

    pub fn ingest_at(
        &self,
        req: &Request,
        user_agent: &str,
        remote_ip: &str,
        country: Option<&str>,
        ip_type: Option<&str>,
        now: PrimitiveDateTime,
    ) -> Outcome {
        // GeoIP database first (as upstream); the CDN country header only fills gaps.
        // An anonymous VPN address is recorded as country "A1" without a lookup (CE).
        let vpn = ip_type == Some("anonymous_vpn_ip");
        let loc = if vpn {
            Some(crate::geo::Location {
                country_code: "A1".into(),
                ..Default::default()
            })
        } else {
            self.geo.lookup(remote_ip)
        };
        let loc = loc.unwrap_or_else(|| crate::geo::Location {
            country_code: country
                .filter(|c| c.len() == 2 && c.bytes().all(|b| b.is_ascii_alphabetic()))
                .map(|c| c.to_ascii_uppercase())
                .unwrap_or_default(),
            ..Default::default()
        });
        self.note_places(&loc);
        let mut out = Outcome::default();
        // UA, source and UTM are per request, not per domain.
        let ua = ua::parse(user_agent);
        let referrer_source = source::resolve(req);
        let referrer = source::format_referrer(req);
        let click_id = CLICK_ID_PARAMS
            .iter()
            .find(|p| req.query_param(p).is_some())
            .map(|p| p.to_string())
            .unwrap_or_default();
        let q = |k: &str| req.query_param(k).unwrap_or("").to_string();
        let utm_source = req
            .query_param("utm_source")
            .or_else(|| req.query_param("source"))
            .or_else(|| req.query_param("ref"))
            .unwrap_or("")
            .to_string();
        let mut utm_medium = q("utm_medium");
        if req.query_param("utm_medium").is_none() {
            utm_medium = match (referrer_source.as_str(), click_id.as_str()) {
                ("Google", "gclid") => "(gclid)".into(),
                ("Bing", "msclkid") => "(msclkid)".into(),
                _ => String::new(),
            };
        }
        let (meta_keys, meta_values): (Vec<String>, Vec<String>) = req
            .props
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .unzip();

        for domain in &req.domains {
            let site = match self.sites.read().unwrap().get(domain) {
                Some(s) => s.clone(),
                None => {
                    out.dropped.push(DropReason::NotFound);
                    continue;
                }
            };
            match ip_type {
                Some("dc_ip") => {
                    out.dropped.push(DropReason::DcIp);
                    continue;
                }
                Some("threat_ip") => {
                    out.dropped.push(DropReason::ThreatIp);
                    continue;
                }
                _ => {}
            }
            if ua.is_bot {
                out.dropped.push(DropReason::Bot);
                continue;
            }
            // CE pipeline order: hostname allowlist, page, IP, then country after geolocation.
            let sh = &site.shields;
            if !sh.is_empty() {
                let reason = if !sh.hostname_allowed(&req.hostname) {
                    Some(DropReason::SiteHostnameAllowlist)
                } else if sh.page_blocked(&req.pathname) {
                    Some(DropReason::SitePageBlocklist)
                } else if sh.ip_blocked(remote_ip) {
                    Some(DropReason::SiteIpBlocklist)
                } else if sh.country_blocked(&loc.country_code) {
                    Some(DropReason::SiteCountryBlocklist)
                } else {
                    None
                };
                if let Some(r) = reason {
                    out.dropped.push(r);
                    continue;
                }
            }
            let (uid, prev_uid) = {
                let salts = self.salts.read().unwrap();
                let gen =
                    |s: &[u8]| user_id::generate(s, user_agent, remote_ip, domain, &req.hostname);
                (gen(&salts.current), salts.previous.as_deref().map(gen))
            };
            let mut ev = Event {
                site_id: site.id,
                timestamp: Some(now),
                name: req.event_name.clone(),
                hostname: req.hostname.clone(),
                pathname: req.pathname.clone(),
                user_id: uid,
                session_id: 0,
                referrer: referrer.clone(),
                referrer_source: referrer_source.clone(),
                click_id_param: click_id.clone(),
                utm_medium: utm_medium.clone(),
                utm_source: utm_source.clone(),
                utm_campaign: q("utm_campaign"),
                utm_content: q("utm_content"),
                utm_term: q("utm_term"),
                screen_size: ua.screen_size.clone(),
                operating_system: ua.os.clone(),
                operating_system_version: ua.os_version.clone(),
                browser: ua.browser.clone(),
                browser_version: ua.browser_version.clone(),
                acquisition_channel: "",
                meta_keys: meta_keys.clone(),
                meta_values: meta_values.clone(),
                scroll_depth: req.scroll_depth,
                engagement_time: req.engagement_time,
                interactive: req.interactive,
                country_code: loc.country_code.clone(),
                subdivision1_code: loc.subdivision1_code.clone(),
                subdivision2_code: loc.subdivision2_code.clone(),
                city_geoname_id: loc.city_geoname_id,
            };
            match self.sessions.on_event(&ev, prev_uid) {
                Change::Upsert(s) => {
                    merge_session(&mut ev, &s);
                    self.writer.send(WriteOp::Session(Box::new(s)));
                }
                Change::Refreshed(s) => merge_session(&mut ev, &s),
                Change::NoSessionForEngagement => {
                    out.dropped.push(DropReason::NoSessionForEngagement);
                    continue;
                }
            }
            self.writer.send(WriteOp::Event(Box::new(ev)));
            out.buffered += 1;
        }
        out
    }
}

/// Port of `ClickhouseEventV2.merge_session/2`: events carry their session's attributes.
fn merge_session(e: &mut Event, s: &pl_core::Session) {
    e.session_id = s.session_id;
    e.user_id = s.user_id;
    e.referrer.clone_from(&s.referrer);
    e.referrer_source.clone_from(&s.referrer_source);
    e.click_id_param.clone_from(&s.click_id_param);
    e.utm_medium.clone_from(&s.utm_medium);
    e.utm_source.clone_from(&s.utm_source);
    e.utm_campaign.clone_from(&s.utm_campaign);
    e.utm_content.clone_from(&s.utm_content);
    e.utm_term.clone_from(&s.utm_term);
    e.country_code.clone_from(&s.country_code);
    e.subdivision1_code.clone_from(&s.subdivision1_code);
    e.subdivision2_code.clone_from(&s.subdivision2_code);
    e.city_geoname_id = s.city_geoname_id;
    e.screen_size.clone_from(&s.screen_size);
    e.operating_system.clone_from(&s.operating_system);
    e.operating_system_version
        .clone_from(&s.operating_system_version);
    e.browser.clone_from(&s.browser);
    e.browser_version.clone_from(&s.browser_version);
    e.acquisition_channel = s.acquisition_channel;
}
