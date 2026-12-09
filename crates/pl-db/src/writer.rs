//! Batched writer: events go in with COPY, session snapshots are upserted.
//! Mirrors upstream's `Plausible.Ingestion.WriteBuffer` + `Plausible.Session.WriteBuffer`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use pl_core::{Event, Session};
use sqlx::PgPool;
use time::format_description::FormatItem;
use time::macros::format_description;
use time::PrimitiveDateTime;
use tokio::sync::mpsc;

use crate::copy::{push_display, push_text, push_text_array};

pub enum WriteOp {
    Event(Box<Event>),
    Session(Box<Session>),
    /// A region code or city geoname id with its English name (`location_names`).
    Place(Box<(String, String, String)>),
}

#[derive(Default)]
pub struct WriterStats {
    pub dropped: AtomicU64,
    pub written_events: AtomicU64,
    pub flush_errors: AtomicU64,
}

#[derive(Clone)]
pub struct WriterHandle {
    tx: mpsc::Sender<WriteOp>,
    pub stats: Arc<WriterStats>,
}

impl WriterHandle {
    /// Never blocks the request. A full buffer drops the op and counts it.
    pub fn send(&self, op: WriteOp) {
        if self.tx.try_send(op).is_err() {
            self.stats.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

pub struct WriterConfig {
    pub capacity: usize,
    pub max_batch: usize,
    pub flush_every: Duration,
}

impl Default for WriterConfig {
    fn default() -> Self {
        Self {
            capacity: 4_000,
            max_batch: 1_000,
            flush_every: Duration::from_secs(1),
        }
    }
}

/// Spawns the writer task. Dropping every `WriterHandle` flushes and ends it;
/// await the returned handle on shutdown.
pub fn spawn(pool: PgPool, cfg: WriterConfig) -> (WriterHandle, tokio::task::JoinHandle<()>) {
    let (tx, mut rx) = mpsc::channel::<WriteOp>(cfg.capacity);
    let stats = Arc::new(WriterStats::default());
    let st = stats.clone();
    let join = tokio::spawn(async move {
        let mut events: Vec<Event> = Vec::new();
        let mut sessions: HashMap<(i64, i64), Session> = HashMap::new();
        let mut tick = tokio::time::interval(cfg.flush_every);
        loop {
            let closed = tokio::select! {
                op = rx.recv() => match op {
                    Some(WriteOp::Event(e)) => { events.push(*e); false }
                    Some(WriteOp::Session(s)) => { sessions.insert((s.site_id, s.session_id), *s); false }
                    Some(WriteOp::Place(p)) => {
                        let (code, name, country) = *p;
                        // CE's names (seeded by `locations::seed`) win; GeoIP fills gaps and countries.
                        if let Err(e) = sqlx::query("INSERT INTO location_names (code, name, country) VALUES ($1, $2, $3) ON CONFLICT (code) DO UPDATE SET country = EXCLUDED.country WHERE location_names.country = '' AND EXCLUDED.country <> ''")
                            .bind(code).bind(name).bind(country).execute(&pool).await {
                            tracing::warn!(error = %e, "location name not saved");
                        }
                        false
                    }
                    None => true,
                },
                _ = tick.tick() => {
                    flush(&pool, &mut events, &mut sessions, &st).await;
                    false
                }
            };
            if closed {
                flush(&pool, &mut events, &mut sessions, &st).await;
                break;
            }
            if events.len() >= cfg.max_batch {
                flush(&pool, &mut events, &mut sessions, &st).await;
            }
        }
    });
    (WriterHandle { tx, stats }, join)
}

async fn flush(
    pool: &PgPool,
    events: &mut Vec<Event>,
    sessions: &mut HashMap<(i64, i64), Session>,
    st: &WriterStats,
) {
    if events.is_empty() && sessions.is_empty() {
        return;
    }
    let n = events.len() as u64;
    let res = write_batch(pool, events, sessions).await;
    events.clear();
    sessions.clear();
    // Release batch capacity after spikes so RSS returns to baseline.
    events.shrink_to(256);
    sessions.shrink_to(256);
    match res {
        Ok(()) => {
            st.written_events.fetch_add(n, Ordering::Relaxed);
        }
        Err(e) => {
            st.flush_errors.fetch_add(1, Ordering::Relaxed);
            tracing::error!(error = %e, "flush failed; batch dropped");
        }
    }
}

const TS: &[FormatItem<'static>] =
    format_description!("[year]-[month]-[day] [hour]:[minute]:[second]");

fn ts(t: PrimitiveDateTime) -> String {
    t.format(TS).expect("valid timestamp")
}

const EVENT_COLS: &str = "site_id, timestamp, name, hostname, pathname, user_id, session_id, \
    referrer, referrer_source, click_id_param, utm_medium, utm_source, utm_campaign, utm_content, utm_term, \
    country_code, subdivision1_code, subdivision2_code, city_geoname_id, screen_size, \
    operating_system, operating_system_version, browser, browser_version, meta_keys, meta_values, \
    scroll_depth, engagement_time, acquisition_channel";

const SESSION_COLS: &str = "site_id, session_id, user_id, hostname, start, timestamp, duration, is_bounce, \
    entry_page, exit_page, exit_page_hostname, pageviews, events, entry_meta_keys, entry_meta_values, \
    referrer, referrer_source, click_id_param, utm_medium, utm_source, utm_campaign, utm_content, utm_term, \
    country_code, subdivision1_code, subdivision2_code, city_geoname_id, screen_size, \
    operating_system, operating_system_version, browser, browser_version, acquisition_channel";

fn country(buf: &mut Vec<u8>, c: &str) {
    if c.len() == 2 {
        push_text(buf, c)
    }
}

fn encode_event(buf: &mut Vec<u8>, e: &Event) {
    let t = b'\t';
    push_display(buf, e.site_id);
    buf.push(t);
    push_text(buf, &ts(e.timestamp.expect("timestamp set by ingest")));
    buf.push(t);
    for s in [&e.name, &e.hostname, &e.pathname] {
        push_text(buf, s);
        buf.push(t);
    }
    push_display(buf, e.user_id);
    buf.push(t);
    push_display(buf, e.session_id);
    buf.push(t);
    for s in [
        &e.referrer,
        &e.referrer_source,
        &e.click_id_param,
        &e.utm_medium,
        &e.utm_source,
        &e.utm_campaign,
        &e.utm_content,
        &e.utm_term,
    ] {
        push_text(buf, s);
        buf.push(t);
    }
    country(buf, &e.country_code);
    buf.push(t);
    push_text(buf, &e.subdivision1_code);
    buf.push(t);
    push_text(buf, &e.subdivision2_code);
    buf.push(t);
    push_display(buf, e.city_geoname_id);
    buf.push(t);
    for s in [
        &e.screen_size,
        &e.operating_system,
        &e.operating_system_version,
        &e.browser,
        &e.browser_version,
    ] {
        push_text(buf, s);
        buf.push(t);
    }
    push_text_array(buf, &e.meta_keys);
    buf.push(t);
    push_text_array(buf, &e.meta_values);
    buf.push(t);
    push_display(buf, e.scroll_depth);
    buf.push(t);
    push_display(buf, e.engagement_time);
    buf.push(t);
    push_text(buf, e.acquisition_channel);
    buf.push(b'\n');
}

fn encode_session(buf: &mut Vec<u8>, s: &Session) {
    let t = b'\t';
    push_display(buf, s.site_id);
    buf.push(t);
    push_display(buf, s.session_id);
    buf.push(t);
    push_display(buf, s.user_id);
    buf.push(t);
    push_text(buf, &s.hostname);
    buf.push(t);
    push_text(buf, &ts(s.start));
    buf.push(t);
    push_text(buf, &ts(s.timestamp));
    buf.push(t);
    push_display(buf, s.duration);
    buf.push(t);
    buf.extend_from_slice(if s.is_bounce { b"t" } else { b"f" });
    buf.push(t);
    for v in [&s.entry_page, &s.exit_page, &s.exit_page_hostname] {
        push_text(buf, v);
        buf.push(t);
    }
    push_display(buf, s.pageviews);
    buf.push(t);
    push_display(buf, s.events);
    buf.push(t);
    push_text_array(buf, &s.entry_meta_keys);
    buf.push(t);
    push_text_array(buf, &s.entry_meta_values);
    buf.push(t);
    for v in [
        &s.referrer,
        &s.referrer_source,
        &s.click_id_param,
        &s.utm_medium,
        &s.utm_source,
        &s.utm_campaign,
        &s.utm_content,
        &s.utm_term,
    ] {
        push_text(buf, v);
        buf.push(t);
    }
    country(buf, &s.country_code);
    buf.push(t);
    push_text(buf, &s.subdivision1_code);
    buf.push(t);
    push_text(buf, &s.subdivision2_code);
    buf.push(t);
    push_display(buf, s.city_geoname_id);
    buf.push(t);
    for v in [
        &s.screen_size,
        &s.operating_system,
        &s.operating_system_version,
        &s.browser,
    ] {
        push_text(buf, v);
        buf.push(t);
    }
    push_text(buf, &s.browser_version);
    buf.push(t);
    push_text(buf, s.acquisition_channel);
    buf.push(b'\n');
}

async fn write_batch(
    pool: &PgPool,
    events: &[Event],
    sessions: &HashMap<(i64, i64), Session>,
) -> anyhow::Result<()> {
    let mut tx = pool.begin().await?;
    if !sessions.is_empty() {
        sqlx::query(
            "CREATE TEMP TABLE IF NOT EXISTS sessions_stage (LIKE sessions) ON COMMIT DELETE ROWS",
        )
        .execute(&mut *tx)
        .await?;
        let mut buf = Vec::with_capacity(sessions.len() * 256);
        for s in sessions.values() {
            encode_session(&mut buf, s);
        }
        let mut copy = tx
            .copy_in_raw(&format!("COPY sessions_stage ({SESSION_COLS}) FROM STDIN"))
            .await?;
        copy.send(buf).await?;
        copy.finish().await?;
        sqlx::query(&format!(
            "INSERT INTO sessions ({SESSION_COLS}) SELECT {SESSION_COLS} FROM sessions_stage
             ON CONFLICT (site_id, session_id, start) DO UPDATE SET
               timestamp = EXCLUDED.timestamp, duration = EXCLUDED.duration,
               is_bounce = EXCLUDED.is_bounce, exit_page = EXCLUDED.exit_page,
               exit_page_hostname = EXCLUDED.exit_page_hostname,
               pageviews = EXCLUDED.pageviews, events = EXCLUDED.events"
        ))
        .execute(&mut *tx)
        .await?;
    }
    if !events.is_empty() {
        let mut buf = Vec::with_capacity(events.len() * 256);
        for e in events {
            encode_event(&mut buf, e);
        }
        let mut copy = tx
            .copy_in_raw(&format!("COPY events ({EVENT_COLS}) FROM STDIN"))
            .await?;
        copy.send(buf).await?;
        copy.finish().await?;
    }
    tx.commit().await?;
    Ok(())
}
