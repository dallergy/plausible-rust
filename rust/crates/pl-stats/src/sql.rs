//! SQL builder for the v1 endpoints. Every value is a bind parameter.

use std::collections::HashMap;

use serde_json::{json, Map, Value};
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Postgres, QueryBuilder, Row};
use time::{Date, Duration};

use crate::query::{blank_label, property, Column, Filter, Metric, Query};

type Qb<'a> = QueryBuilder<'a, Postgres>;

fn push_utc_bounds(qb: &mut Qb<'_>, q: &Query, col: &str) {
    qb.push(format!(" AND {col} >= (("));
    qb.push_bind(q.range.from);
    qb.push("::date)::timestamp AT TIME ZONE ");
    qb.push_bind(q.timezone.clone());
    qb.push(") AT TIME ZONE 'UTC'");
    qb.push(format!(" AND {col} < (("));
    qb.push_bind(q.range.to + Duration::days(1));
    qb.push("::date)::timestamp AT TIME ZONE ");
    qb.push_bind(q.timezone.clone());
    qb.push(") AT TIME ZONE 'UTC'");
}

fn column_sql(c: &Column) -> String {
    match c {
        Column::Event("city_geoname_id") => "city_geoname_id::text".into(),
        Column::Event(c) | Column::SessionOnly(c) => (*c).into(),
        Column::Prop(_) => unreachable!("props handled separately"),
    }
}

fn push_value_expr(qb: &mut Qb<'_>, c: &Column) {
    match c {
        Column::Prop(k) => {
            qb.push("meta_values[array_position(meta_keys, ");
            qb.push_bind(k.clone());
            qb.push(")]");
        }
        c => {
            qb.push(column_sql(c));
        }
    }
}

fn push_filter(qb: &mut Qb<'_>, f: &Filter) {
    qb.push(if f.negate {
        " AND NOT coalesce(("
    } else {
        " AND ("
    });
    // Exact matches in one ANY(), wildcards as OR-ed LIKE patterns on the same expression.
    let (wild, exact): (Vec<String>, Vec<String>) =
        f.values.iter().cloned().partition(|v| v.contains('*'));
    push_value_expr(qb, &f.column);
    qb.push(" = ANY(");
    qb.push_bind(exact);
    qb.push(")");
    for w in wild {
        qb.push(" OR ");
        push_value_expr(qb, &f.column);
        let like = w
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
            .replace("**", "*")
            .replace('*', "%");
        qb.push(" LIKE ");
        qb.push_bind(like);
    }
    qb.push(if f.negate { "), false)" } else { ")" });
}

/// `FROM events WHERE ...` for the query, joining session-only filters through a subquery.
fn push_events_from(qb: &mut Qb<'_>, q: &Query) {
    qb.push(" FROM events WHERE site_id = ");
    qb.push_bind(q.site_id);
    qb.push(" AND name <> 'engagement'");
    push_utc_bounds(qb, q, "timestamp");
    let (session_only, event): (Vec<_>, Vec<_>) = q
        .filters
        .iter()
        .partition(|f| matches!(f.column, Column::SessionOnly(_)));
    for f in event {
        push_filter(qb, f);
    }
    if !session_only.is_empty() {
        qb.push(" AND session_id IN (SELECT session_id FROM sessions WHERE site_id = ");
        qb.push_bind(q.site_id);
        push_utc_bounds(qb, q, "start");
        for f in session_only {
            push_filter(qb, f);
        }
        qb.push(")");
    }
}

/// `FROM sessions WHERE ...`, joining event-only filters through a subquery.
fn push_sessions_from(qb: &mut Qb<'_>, q: &Query) {
    qb.push(" FROM sessions WHERE site_id = ");
    qb.push_bind(q.site_id);
    push_utc_bounds(qb, q, "start");
    let (event_only, session): (Vec<_>, Vec<_>) =
        q.filters.iter().partition(|f| f.column.is_event_only());
    for f in session {
        push_filter(qb, f);
    }
    if !event_only.is_empty() {
        qb.push(" AND session_id IN (SELECT session_id FROM events WHERE site_id = ");
        qb.push_bind(q.site_id);
        push_utc_bounds(qb, q, "timestamp");
        for f in event_only {
            push_filter(qb, f);
        }
        qb.push(")");
    }
}

const EVENT_SELECT: &str = "count(DISTINCT user_id)::bigint AS visitors, \
    (count(*) FILTER (WHERE name = 'pageview'))::bigint AS pageviews, count(*)::bigint AS events";
const SESSION_SELECT: &str = "count(*)::bigint AS visits, \
    coalesce(round(avg(is_bounce::int) * 100), 0)::bigint AS bounce_rate, \
    coalesce(round(avg(duration)), 0)::bigint AS visit_duration, \
    coalesce(round(avg(pageviews), 2), 0)::float8 AS views_per_visit";
/// Visit-level breakdowns read everything from sessions.
const SESSION_FULL_SELECT: &str = "count(DISTINCT user_id)::bigint AS visitors, \
    coalesce(sum(pageviews), 0)::bigint AS pageviews, coalesce(sum(events), 0)::bigint AS events, \
    count(*)::bigint AS visits, \
    coalesce(round(avg(is_bounce::int) * 100), 0)::bigint AS bounce_rate, \
    coalesce(round(avg(duration)), 0)::bigint AS visit_duration, \
    coalesce(round(avg(pageviews), 2), 0)::float8 AS views_per_visit";

fn metric_value(row: &PgRow, m: Metric) -> Value {
    match m {
        Metric::ViewsPerVisit => json!(row.try_get::<f64, _>("views_per_visit").unwrap_or(0.0)),
        m => json!(row.try_get::<i64, _>(m.name()).unwrap_or(0)),
    }
}

fn needs(metrics: &[Metric]) -> (bool, bool) {
    (
        metrics.iter().any(|m| !m.is_session()),
        metrics.iter().any(|m| m.is_session()),
    )
}

pub async fn today_in(pool: &PgPool, tz: &str) -> sqlx::Result<Date> {
    sqlx::query_scalar("SELECT (now() AT TIME ZONE $1)::date")
        .bind(tz)
        .fetch_one(pool)
        .await
}

/// `/api/v1/stats/aggregate` results: `{"visitors": {"value": 1}, ...}`.
pub async fn aggregate(pool: &PgPool, q: &Query, metrics: &[Metric]) -> sqlx::Result<Value> {
    let (ev, se) = needs(metrics);
    let mut out = Map::new();
    if ev {
        let mut qb = Qb::new(format!("SELECT {EVENT_SELECT}"));
        push_events_from(&mut qb, q);
        let row = qb.build().fetch_one(pool).await?;
        for m in metrics.iter().filter(|m| !m.is_session()) {
            out.insert(m.name().into(), json!({ "value": metric_value(&row, *m) }));
        }
    }
    if se {
        let mut qb = Qb::new(format!("SELECT {SESSION_SELECT}"));
        push_sessions_from(&mut qb, q);
        let row = qb.build().fetch_one(pool).await?;
        for m in metrics.iter().filter(|m| m.is_session()) {
            out.insert(m.name().into(), json!({ "value": metric_value(&row, *m) }));
        }
    }
    // Keep the caller's metric order.
    let mut ordered = Map::new();
    for m in metrics {
        if let Some(v) = out.remove(m.name()) {
            ordered.insert(m.name().into(), v);
        }
    }
    Ok(Value::Object(ordered))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Interval {
    Date,
    Month,
}

/// `/api/v1/stats/timeseries` results: `[{"date": "2026-01-01", "visitors": 1}, ...]`,
/// one row per bucket including empty ones.
pub async fn timeseries(
    pool: &PgPool,
    q: &Query,
    metrics: &[Metric],
    interval: Interval,
) -> sqlx::Result<Value> {
    let trunc = if interval == Interval::Month {
        "month"
    } else {
        "day"
    };
    let (ev, se) = needs(metrics);
    let mut rows: HashMap<Date, Map<String, Value>> = HashMap::new();
    let run = |sel: &str, events: bool| {
        let col = if events { "timestamp" } else { "start" };
        let mut qb = Qb::new(format!(
            "SELECT date_trunc('{trunc}', ({col} AT TIME ZONE 'UTC') AT TIME ZONE "
        ));
        qb.push_bind(q.timezone.clone());
        qb.push(format!(")::date AS bucket, {sel}"));
        if events {
            push_events_from(&mut qb, q)
        } else {
            push_sessions_from(&mut qb, q)
        }
        qb.push(" GROUP BY 1");
        qb
    };
    let mut queries = Vec::new();
    if ev {
        queries.push((run(EVENT_SELECT, true), false));
    }
    if se {
        queries.push((run(SESSION_SELECT, false), true));
    }
    for (mut qb, session) in queries {
        for row in qb.build().fetch_all(pool).await? {
            let bucket: Date = row.try_get("bucket")?;
            let entry = rows.entry(bucket).or_default();
            for m in metrics.iter().filter(|m| m.is_session() == session) {
                entry.insert(m.name().into(), metric_value(&row, *m));
            }
        }
    }
    let mut out = Vec::new();
    let mut d = q.range.from;
    if interval == Interval::Month {
        d = d.replace_day(1).unwrap();
    }
    while d <= q.range.to {
        let mut item = Map::new();
        item.insert("date".into(), json!(d.to_string()));
        let found = rows.remove(&d).unwrap_or_default();
        for m in metrics {
            let zero = if *m == Metric::ViewsPerVisit {
                json!(0.0)
            } else {
                json!(0)
            };
            item.insert(
                m.name().into(),
                found.get(m.name()).cloned().unwrap_or(zero),
            );
        }
        out.push(Value::Object(item));
        d = match interval {
            Interval::Date => d + Duration::days(1),
            Interval::Month => {
                let next = d + Duration::days(32);
                next.replace_day(1).unwrap()
            }
        };
    }
    Ok(Value::Array(out))
}

/// `/api/v1/stats/breakdown` results: `[{"<key>": "...", "visitors": 1}, ...]`.
pub async fn breakdown(
    pool: &PgPool,
    q: &Query,
    prop: &str,
    metrics: &[Metric],
    limit: i64,
    page: i64,
) -> Result<Value, crate::QueryError> {
    let (column, key) = property(prop)?;
    let event_level = column.is_event_only();
    if event_level && metrics.iter().any(|m| m.is_session()) {
        // NOT YET PORTED: upstream joins sessions for these (e.g. bounce rate per page).
        return Err(crate::QueryError(format!(
            "Session metrics are not yet supported for {prop} breakdowns in this build"
        )));
    }
    let dim = match &column {
        Column::Prop(k) => {
            let mut qb = Qb::new("SELECT coalesce(meta_values[array_position(meta_keys, ");
            qb.push_bind(k.clone());
            qb.push(")], '') AS dim, ");
            qb
        }
        c => Qb::new(format!("SELECT {}::text AS dim, ", column_sql(c))),
    };
    let mut qb = dim;
    if event_level {
        qb.push(EVENT_SELECT);
        push_events_from(&mut qb, q);
    } else {
        qb.push(SESSION_FULL_SELECT);
        push_sessions_from(&mut qb, q);
    }
    let order = metrics.first().copied().unwrap_or(Metric::Visitors).name();
    qb.push(format!(" GROUP BY 1 ORDER BY {order} DESC, 1 ASC LIMIT "));
    qb.push_bind(limit);
    qb.push(" OFFSET ");
    qb.push_bind((page - 1) * limit);
    let rows = qb
        .build()
        .fetch_all(pool)
        .await
        .map_err(|e| crate::QueryError(format!("query failed: {e}")))?;
    let blank = blank_label(prop);
    let out = rows
        .iter()
        .map(|row| {
            let mut item = Map::new();
            let v: String = row.try_get("dim").unwrap_or_default();
            let v = match (v.is_empty(), blank) {
                (true, Some(b)) => b.to_string(),
                _ => v,
            };
            item.insert(key.clone(), json!(v));
            for m in metrics {
                item.insert(m.name().into(), metric_value(row, *m));
            }
            Value::Object(item)
        })
        .collect();
    Ok(Value::Array(out))
}

/// `/api/v1/stats/realtime/visitors`: unique visitors in the last 5 minutes.
pub async fn current_visitors(pool: &PgPool, site_id: i64) -> sqlx::Result<i64> {
    sqlx::query_scalar(
        "SELECT count(DISTINCT user_id) FROM events WHERE site_id = $1
         AND timestamp >= (now() AT TIME ZONE 'UTC') - interval '5 minutes'",
    )
    .bind(site_id)
    .fetch_one(pool)
    .await
}
