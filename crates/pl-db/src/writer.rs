//! Direct-to-COPY streaming byte writer for `events_v2_raw` and `sessions_v2_raw`.
//!
//! Zero intermediate `Box<Event>` / `Box<Session>` heap allocations:
//! - Ingestion writes COPY TSV rows directly into compact reusable byte buffers.
//! - COPY streams in 32 KB chunks so `sqlx`'s per-connection write buffer never balloons to
//!   multi-MB capacities inside `PgPool`.
//! - Dirty sessions stream shard-by-shard (16 tiny ~64 KB chunks) instead of one 4 MB buffer,
//!   coalesced over a 2s window to minimize Postgres upsert CPU.
//! - When idle, all staging/work buffers immediately shrink to 0 bytes and the task parks
//!   on `Notify` with zero periodic wakeups.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sqlx::PgPool;
use tokio::sync::Notify;

const COPY_CHUNK_BYTES: usize = 32 * 1024;
const MAX_RETAINED_EV_CAP: usize = 768 * 1024;
const MAX_RETAINED_SHARD_CAP: usize = 128 * 1024;

pub const EVENT_COLS: &str = "\
site_id, timestamp, user_id, session_id, city_geoname_id, engagement_time, scroll_depth, \
name, hostname, pathname, referrer, referrer_source, click_id_param, utm_medium, utm_source, \
utm_campaign, utm_content, utm_term, country_code, subdivision1_code, subdivision2_code, \
screen_size, operating_system, operating_system_version, browser, browser_version, \
acquisition_channel, \"meta.key\", \"meta.value\"";

pub const SESSION_COLS: &str = "\
site_id, session_id, start, timestamp, user_id, duration, pageviews, events, \
city_geoname_id, sign, is_bounce, hostname, entry_page, exit_page, exit_page_hostname, \
referrer, referrer_source, click_id_param, utm_medium, utm_source, utm_campaign, \
utm_content, utm_term, country_code, subdivision1_code, subdivision2_code, screen_size, \
operating_system, operating_system_version, browser, browser_version, acquisition_channel, \
\"entry_meta.key\", \"entry_meta.value\"";

#[derive(Default)]
pub struct WriterStats {
    pub dropped: AtomicU64,
    pub written_events: AtomicU64,
    pub flush_errors: AtomicU64,
}

pub struct WriterConfig {
    pub max_batch_rows: usize,
    pub max_buffer_bytes: usize,
    pub flush_every: Duration,
    pub session_flush_every: Duration,
}

impl Default for WriterConfig {
    fn default() -> Self {
        let flush_ms: u64 = std::env::var("INGEST_FLUSH_INTERVAL_MS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1500);
        let max_rows: usize = std::env::var("INGEST_MAX_BUFFER_ROWS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(2_500);
        let flush = Duration::from_millis(flush_ms.clamp(100, 30_000));
        Self {
            max_batch_rows: max_rows.clamp(100, 50_000),
            max_buffer_bytes: 2 * 1024 * 1024, // Hard 2 MB cap prevents OOM under Postgres stall
            flush_every: flush,
            session_flush_every: flush.max(Duration::from_millis(2_000)),
        }
    }
}

/// Shard-by-shard session drainer implemented by `pl_ingest::sessions::SessionStore`.
pub trait SessionDrainer: Send + Sync {
    fn shard_count(&self) -> usize;
    fn has_dirty(&self) -> bool;
    fn take_dirty(&self) -> bool;
    fn drain_shard(&self, shard_idx: usize, buf: &mut Vec<u8>) -> usize;
}

#[derive(Default)]
struct Staging {
    events_buf: Vec<u8>,
    events_rows: usize,
    sessions_buf: Vec<u8>,
    sessions_rows: usize,
    places: Vec<(String, String, String)>,
}

struct Inner {
    staging: Mutex<Staging>,
    notify: Notify,
    parked: AtomicBool,
    closed: AtomicBool,
    max_batch_rows: usize,
    max_buffer_bytes: usize,
    session_drainer: Mutex<Option<Arc<dyn SessionDrainer>>>,
    stats: Arc<WriterStats>,
}

#[derive(Clone)]
pub struct WriterHandle {
    inner: Arc<Inner>,
    pub stats: Arc<WriterStats>,
}

impl WriterHandle {
    /// Registers the sharded `SessionStore` drainer so dirty sessions stream directly into COPY.
    pub fn set_session_drainer(&self, d: Arc<dyn SessionDrainer>) {
        *self.inner.session_drainer.lock().unwrap() = Some(d);
    }

    /// Formats one `events_v2_raw` COPY TSV row directly into the staging buffer.
    /// Drops the event (and increments `dropped`) only if the hard byte cap is reached.
    #[inline]
    pub fn push_event_with(&self, f: impl FnOnce(&mut Vec<u8>)) -> bool {
        let should_notify = {
            let mut st = self.inner.staging.lock().unwrap();
            if st.events_buf.len() >= self.inner.max_buffer_bytes {
                self.stats.dropped.fetch_add(1, Ordering::Relaxed);
                return false;
            }
            f(&mut st.events_buf);
            st.events_rows += 1;
            (st.events_rows == 1 && self.inner.parked.load(Ordering::Acquire))
                || st.events_rows >= self.inner.max_batch_rows
        };
        if should_notify {
            self.inner.notify.notify_one();
        }
        true
    }

    /// Formats one `sessions_v2_raw` COPY TSV row directly (e.g. when a dirty session is evicted
    /// from the slab before the periodic sweep runs).
    #[inline]
    pub fn push_session_with(&self, f: impl FnOnce(&mut Vec<u8>)) {
        let should_notify = {
            let mut st = self.inner.staging.lock().unwrap();
            if st.sessions_buf.len() >= self.inner.max_buffer_bytes {
                return;
            }
            f(&mut st.sessions_buf);
            st.sessions_rows += 1;
            (st.sessions_rows == 1 && self.inner.parked.load(Ordering::Acquire))
                || st.sessions_rows >= self.inner.max_batch_rows
        };
        if should_notify {
            self.inner.notify.notify_one();
        }
    }

    /// Queues an unknown GeoIP location name to upsert into `location_data`.
    pub fn push_place(&self, loc_type: &str, id: String, name: String) {
        let should_notify = {
            let mut st = self.inner.staging.lock().unwrap();
            if st.places.len() >= 1024 {
                return;
            }
            st.places.push((loc_type.to_string(), id, name));
            st.places.len() == 1 && self.inner.parked.load(Ordering::Acquire)
        };
        if should_notify {
            self.inner.notify.notify_one();
        }
    }

    /// Triggers an immediate flush without closing the writer.
    pub fn trigger_flush(&self) {
        self.inner.notify.notify_one();
    }

    /// Signals graceful shutdown (flushes remaining buffered data and ends the task).
    pub fn close(&self) {
        self.inner.closed.store(true, Ordering::Release);
        self.inner.notify.notify_one();
    }
}

fn is_idle(inner: &Inner) -> bool {
    let st = inner.staging.lock().unwrap();
    if !st.events_buf.is_empty() || !st.sessions_buf.is_empty() || !st.places.is_empty() {
        return false;
    }
    drop(st);
    !inner
        .session_drainer
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|d| d.has_dirty())
}

fn batch_ready(inner: &Inner) -> bool {
    let st = inner.staging.lock().unwrap();
    st.events_rows >= inner.max_batch_rows || st.sessions_rows >= inner.max_batch_rows
}

fn shrink_all(
    inner: &Inner,
    ev_work: &mut Vec<u8>,
    sess_evicted: &mut Vec<u8>,
    shard_buf: &mut Vec<u8>,
    places_work: &mut Vec<(String, String, String)>,
) {
    *ev_work = Vec::new();
    *sess_evicted = Vec::new();
    *shard_buf = Vec::new();
    *places_work = Vec::new();
    let mut st = inner.staging.lock().unwrap();
    if st.events_buf.is_empty() && st.events_buf.capacity() > 0 {
        st.events_buf = Vec::new();
    }
    if st.sessions_buf.is_empty() && st.sessions_buf.capacity() > 0 {
        st.sessions_buf = Vec::new();
    }
    if st.places.is_empty() && st.places.capacity() > 0 {
        st.places = Vec::new();
    }
}

/// Spawns the background COPY flusher. Call `writer.close()` and await `JoinHandle` on shutdown.
pub fn spawn(pool: PgPool, cfg: WriterConfig) -> (WriterHandle, tokio::task::JoinHandle<()>) {
    let stats = Arc::new(WriterStats::default());
    let inner = Arc::new(Inner {
        staging: Mutex::new(Staging::default()),
        notify: Notify::new(),
        parked: AtomicBool::new(false),
        closed: AtomicBool::new(false),
        max_batch_rows: cfg.max_batch_rows,
        max_buffer_bytes: cfg.max_buffer_bytes,
        session_drainer: Mutex::new(None),
        stats: stats.clone(),
    });
    let handle = WriterHandle {
        inner: inner.clone(),
        stats,
    };
    let flush_every = cfg.flush_every;
    let session_flush_every = cfg.session_flush_every;
    let join = tokio::spawn(async move {
        let mut ev_work = Vec::<u8>::new();
        let mut sess_evicted = Vec::<u8>::new();
        let mut shard_buf = Vec::<u8>::new();
        let mut places_work = Vec::<(String, String, String)>::new();
        let mut last_session_flush = Instant::now();

        loop {
            let closing = inner.closed.load(Ordering::Acquire);
            if !closing && is_idle(&inner) {
                // Free every buffer back to the OS and park with zero timer wakeups!
                shrink_all(
                    &inner,
                    &mut ev_work,
                    &mut sess_evicted,
                    &mut shard_buf,
                    &mut places_work,
                );
                let notified = inner.notify.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                inner.parked.store(true, Ordering::SeqCst);
                if !inner.closed.load(Ordering::Acquire) && is_idle(&inner) {
                    notified.await;
                }
                inner.parked.store(false, Ordering::SeqCst);
                if !inner.closed.load(Ordering::Acquire) && !batch_ready(&inner) {
                    let _ = tokio::time::timeout(flush_every, inner.notify.notified()).await;
                }
            } else if !closing && !batch_ready(&inner) {
                let _ = tokio::time::timeout(flush_every, inner.notify.notified()).await;
            }

            let closing = inner.closed.load(Ordering::Acquire);
            let ev_rows = {
                let mut st = inner.staging.lock().unwrap();
                std::mem::swap(&mut ev_work, &mut st.events_buf);
                std::mem::swap(&mut sess_evicted, &mut st.sessions_buf);
                std::mem::swap(&mut places_work, &mut st.places);
                let er = st.events_rows;
                st.events_rows = 0;
                st.sessions_rows = 0;
                er
            };

            let ev_had_work = !ev_work.is_empty();
            if ev_had_work {
                flush_events(&pool, &mut ev_work, ev_rows, &inner.stats).await;
                if ev_work.capacity() > MAX_RETAINED_EV_CAP {
                    ev_work = Vec::new();
                }
            }

            let drainer = inner.session_drainer.lock().unwrap().clone();
            let sessions_due = closing
                || !sess_evicted.is_empty()
                || last_session_flush.elapsed() >= session_flush_every
                || ev_rows < inner.max_batch_rows;
            if sessions_due {
                let drained = flush_sessions_streaming(
                    &pool,
                    &mut sess_evicted,
                    drainer.as_deref(),
                    &mut shard_buf,
                    &inner.stats,
                )
                .await;
                if drained {
                    last_session_flush = Instant::now();
                }
                if sess_evicted.capacity() > MAX_RETAINED_SHARD_CAP {
                    sess_evicted = Vec::new();
                }
                if shard_buf.capacity() > MAX_RETAINED_SHARD_CAP {
                    shard_buf = Vec::new();
                }
            }

            if !places_work.is_empty() {
                for (loc_type, id, name) in places_work.drain(..) {
                    let _ = sqlx::query(
                        "INSERT INTO location_data (type, id, name) VALUES ($1, $2, $3)
                         ON CONFLICT (type, id) DO NOTHING",
                    )
                    .bind(loc_type)
                    .bind(id)
                    .bind(name)
                    .execute(&pool)
                    .await;
                }
            }

            if closing {
                // One final drain in case events arrived concurrently with close().
                if !is_idle(&inner) {
                    continue;
                }
                break;
            }
        }
    });
    (handle, join)
}

async fn flush_events(pool: &PgPool, ev_buf: &mut Vec<u8>, ev_rows: usize, stats: &WriterStats) {
    let mut res = copy_events(pool, ev_buf).await;
    if res.is_err() {
        let _ = crate::ensure_partitions(pool, 3).await;
        res = copy_events(pool, ev_buf).await;
    }
    match res {
        Ok(_) => {
            stats
                .written_events
                .fetch_add(ev_rows as u64, Ordering::Relaxed);
        }
        Err(e) => {
            stats.flush_errors.fetch_add(1, Ordering::Relaxed);
            tracing::error!(error = %e, rows = ev_rows, "events_v2_raw COPY failed");
        }
    }
    ev_buf.clear();
}

async fn copy_events(pool: &PgPool, data: &[u8]) -> anyhow::Result<u64> {
    let mut conn = pool.acquire().await?;
    let mut copy = conn
        .copy_in_raw(&format!("COPY events_v2_raw ({EVENT_COLS}) FROM STDIN"))
        .await?;
    for chunk in data.chunks(COPY_CHUNK_BYTES) {
        copy.send(chunk).await?;
    }
    let n = copy.finish().await?;
    Ok(n)
}

const SESSION_UPSERT_SQL: &str = "\
INSERT INTO sessions_v2_raw AS s (
  site_id, session_id, start, timestamp, user_id, duration, pageviews, events,
  city_geoname_id, sign, is_bounce, hostname, entry_page, exit_page, exit_page_hostname,
  referrer, referrer_source, click_id_param, utm_medium, utm_source, utm_campaign,
  utm_content, utm_term, country_code, subdivision1_code, subdivision2_code, screen_size,
  operating_system, operating_system_version, browser, browser_version, acquisition_channel,
  \"entry_meta.key\", \"entry_meta.value\"
)
SELECT DISTINCT ON (site_id, session_id, start)
  site_id, session_id, start, timestamp, user_id, duration, pageviews, events,
  city_geoname_id, sign, is_bounce, hostname, entry_page, exit_page, exit_page_hostname,
  referrer, referrer_source, click_id_param, utm_medium, utm_source, utm_campaign,
  utm_content, utm_term, country_code, subdivision1_code, subdivision2_code, screen_size,
  operating_system, operating_system_version, browser, browser_version, acquisition_channel,
  \"entry_meta.key\", \"entry_meta.value\"
FROM sessions_v2_staging
ORDER BY site_id, session_id, start, events DESC
ON CONFLICT (site_id, session_id, start) DO UPDATE SET
  timestamp = EXCLUDED.timestamp,
  duration = EXCLUDED.duration,
  pageviews = EXCLUDED.pageviews,
  events = EXCLUDED.events,
  is_bounce = EXCLUDED.is_bounce,
  hostname = CASE WHEN s.hostname = '' THEN EXCLUDED.hostname ELSE s.hostname END,
  entry_page = CASE WHEN s.entry_page = '' THEN EXCLUDED.entry_page ELSE s.entry_page END,
  exit_page = EXCLUDED.exit_page,
  exit_page_hostname = EXCLUDED.exit_page_hostname
WHERE s.events <= EXCLUDED.events";

async fn flush_sessions_streaming(
    pool: &PgPool,
    evicted_buf: &mut Vec<u8>,
    drainer: Option<&dyn SessionDrainer>,
    shard_buf: &mut Vec<u8>,
    stats: &WriterStats,
) -> bool {
    let has_evicted = !evicted_buf.is_empty();
    let has_dirty = drainer.is_some_and(|d| d.take_dirty());
    if !has_evicted && !has_dirty {
        return false;
    }

    let res: anyhow::Result<usize> = async {
        let mut tx = pool.begin().await?;
        sqlx::query(
            "CREATE TEMP TABLE IF NOT EXISTS sessions_v2_staging
             (LIKE sessions_v2_raw INCLUDING DEFAULTS) ON COMMIT DELETE ROWS",
        )
        .execute(&mut *tx)
        .await?;
        let mut copy = tx
            .copy_in_raw(&format!("COPY sessions_v2_staging ({SESSION_COLS}) FROM STDIN"))
            .await?;
        let mut total_rows = 0usize;
        if !evicted_buf.is_empty() {
            for chunk in evicted_buf.chunks(COPY_CHUNK_BYTES) {
                copy.send(chunk).await?;
            }
            total_rows += 1;
            evicted_buf.clear();
        }
        if has_dirty {
            if let Some(d) = drainer {
                for shard in 0..d.shard_count() {
                    shard_buf.clear();
                    let n = d.drain_shard(shard, shard_buf);
                    if !shard_buf.is_empty() {
                        for chunk in shard_buf.chunks(COPY_CHUNK_BYTES) {
                            copy.send(chunk).await?;
                        }
                        total_rows += n;
                    }
                }
                shard_buf.clear();
            }
        }
        copy.finish().await?;
        if total_rows > 0 {
            sqlx::query(SESSION_UPSERT_SQL).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(total_rows)
    }
    .await;

    evicted_buf.clear();
    shard_buf.clear();
    if let Err(e) = res {
        stats.flush_errors.fetch_add(1, Ordering::Relaxed);
        tracing::error!(error = %e, "sessions_v2_raw streaming upsert failed");
    }
    true
}
