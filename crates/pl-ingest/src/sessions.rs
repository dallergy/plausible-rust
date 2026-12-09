//! Port of `Plausible.Session.CacheStore`: in-memory sessions with a 30-minute idle cutoff.
//! Bounded by an LRU so memory cannot grow with traffic.

use std::num::NonZeroUsize;
use std::sync::Mutex;

use lru::LruCache;
use pl_core::{Event, Session};
use time::PrimitiveDateTime;

const IDLE_MINUTES: i64 = 30;

pub struct SessionStore {
    cache: Mutex<LruCache<(i64, i64), Session>>,
}

/// What happened to a session for one event.
pub enum Change {
    /// Snapshot to persist.
    Upsert(Session),
    /// Engagement event: session refreshed in memory, nothing to persist.
    Refreshed(Session),
    /// Engagement event with no live session: upstream drops the event.
    NoSessionForEngagement,
}

impl SessionStore {
    pub fn new(capacity: usize) -> Self {
        Self {
            cache: Mutex::new(LruCache::new(NonZeroUsize::new(capacity.max(1)).unwrap())),
        }
    }

    pub fn len(&self) -> usize {
        self.cache.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn find(
        cache: &mut LruCache<(i64, i64), Session>,
        site_id: i64,
        user_id: i64,
        now: PrimitiveDateTime,
    ) -> Option<Session> {
        let s = cache.get(&(site_id, user_id))?;
        ((now - s.timestamp).whole_minutes() <= IDLE_MINUTES).then(|| s.clone())
    }

    /// `event` carries the session attributes (source, UA, geo) computed for this request.
    pub fn on_event(&self, event: &Event, prev_user_id: Option<i64>) -> Change {
        let now = event.timestamp.expect("timestamp");
        let mut cache = self.cache.lock().unwrap();
        let found = Self::find(&mut cache, event.site_id, event.user_id, now)
            .or_else(|| prev_user_id.and_then(|p| Self::find(&mut cache, event.site_id, p, now)));
        if event.name == "engagement" {
            return match found {
                Some(mut s) => {
                    s.timestamp = now;
                    cache.put((s.site_id, s.user_id), s.clone());
                    Change::Refreshed(s)
                }
                None => Change::NoSessionForEngagement,
            };
        }
        let s = match found {
            Some(s) => update_session(s, event, now),
            None => new_session(event, now),
        };
        cache.put((s.site_id, s.user_id), s.clone());
        Change::Upsert(s)
    }

    /// Drops idle sessions; call periodically so RSS shrinks after traffic peaks.
    pub fn evict_idle(&self, now: PrimitiveDateTime) -> usize {
        let mut cache = self.cache.lock().unwrap();
        let stale: Vec<_> = cache
            .iter()
            .filter(|(_, s)| (now - s.timestamp).whole_minutes() > IDLE_MINUTES)
            .map(|(k, _)| *k)
            .collect();
        for k in &stale {
            cache.pop(k);
        }
        stale.len()
    }
}

fn update_session(mut s: Session, e: &Event, now: PrimitiveDateTime) -> Session {
    let pageview = e.name == "pageview";
    if pageview {
        s.pageviews += 1;
    }
    s.timestamp = now;
    if s.entry_page.is_empty() && pageview {
        s.entry_page = e.pathname.clone();
    }
    if pageview && s.hostname.is_empty() {
        s.hostname = e.hostname.clone();
    }
    if pageview {
        s.exit_page = e.pathname.clone();
        s.exit_page_hostname = e.hostname.clone();
    }
    if s.is_bounce {
        s.is_bounce = !(s.pageviews >= 2 || (e.interactive && !pageview));
    }
    s.duration = (now - s.start).whole_seconds().unsigned_abs() as i32;
    s.events += 1;
    s
}

fn new_session(e: &Event, now: PrimitiveDateTime) -> Session {
    let pageview = e.name == "pageview";
    let pv = |v: &String| if pageview { v.clone() } else { String::new() };
    Session {
        site_id: e.site_id,
        session_id: (rand::random::<u64>() >> 1) as i64,
        user_id: e.user_id,
        hostname: pv(&e.hostname),
        start: now,
        timestamp: now,
        duration: 0,
        is_bounce: pageview || !e.interactive,
        entry_page: pv(&e.pathname),
        exit_page: pv(&e.pathname),
        exit_page_hostname: pv(&e.hostname),
        pageviews: i32::from(pageview),
        events: 1,
        entry_meta_keys: e.meta_keys.clone(),
        entry_meta_values: e.meta_values.clone(),
        referrer: e.referrer.clone(),
        referrer_source: e.referrer_source.clone(),
        click_id_param: e.click_id_param.clone(),
        utm_medium: e.utm_medium.clone(),
        utm_source: e.utm_source.clone(),
        utm_campaign: e.utm_campaign.clone(),
        utm_content: e.utm_content.clone(),
        utm_term: e.utm_term.clone(),
        country_code: e.country_code.clone(),
        subdivision1_code: e.subdivision1_code.clone(),
        subdivision2_code: e.subdivision2_code.clone(),
        city_geoname_id: e.city_geoname_id,
        screen_size: e.screen_size.clone(),
        operating_system: e.operating_system.clone(),
        operating_system_version: e.operating_system_version.clone(),
        browser: e.browser.clone(),
        browser_version: e.browser_version.clone(),
        acquisition_channel: crate::channel::get_channel(
            &e.referrer_source,
            &e.utm_medium,
            &e.utm_campaign,
            &e.utm_source,
            &e.click_id_param,
        ),
    }
}
