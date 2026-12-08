//! SQL for stats queries on Postgres. Port of `Plausible.Stats.SQL.*` and the table split of
//! `Plausible.Stats.TableDecider`: every query is split into an `events` part and a `sessions`
//! part (plus "smeared" sessions for minute/hour buckets), joined on the dimensions. Special
//! metrics (conversion_rate, percentage, scroll_depth) are computed from extra grouped queries
//! as `SpecialMetrics` does. Every value is a bind parameter.

use std::collections::HashMap;

use serde_json::{json, Map, Value};
use sqlx::{PgPool, Postgres, QueryBuilder, Row};
use time::{Date, Duration, PrimitiveDateTime, Weekday};

use crate::period::DateRange;
use crate::query::{blank_label, property, Column, Filter, Goal, GoalKind, Metric, Query};
use crate::QueryError;

type Qb<'a> = QueryBuilder<'a, Postgres>;

fn db_err(e: sqlx::Error) -> QueryError {
    QueryError(format!("query failed: {e}"))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Interval {
    Minute,
    Hour,
    Date,
    Week,
    Month,
}

impl Interval {
    pub fn parse(s: &str) -> Option<Interval> {
        Some(match s {
            "minute" => Interval::Minute,
            "hour" => Interval::Hour,
            "date" | "day" => Interval::Date,
            "week" => Interval::Week,
            "month" => Interval::Month,
            _ => return None,
        })
    }
}

/// A query dimension: a time bucket or a v1 property (`event:page`, `visit:source`, ...).
#[derive(Clone, Debug, PartialEq)]
pub enum Dim {
    Time(Interval),
    Prop(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Part {
    Event,
    Session,
    Either,
}

fn column_part(c: &Column) -> Part {
    match c {
        Column::SessionOnly(_) => Part::Session,
        c if c.is_event_only() => Part::Event,
        _ => Part::Either,
    }
}

fn dim_column(d: &Dim) -> Result<Option<Column>, QueryError> {
    match d {
        Dim::Time(_) => Ok(None),
        Dim::Prop(p) => Ok(Some(property(p)?.0)),
    }
}

// ---------------------------------------------------------------------------------------------
// Time bounds

/// `(first, last)` as SQL expressions yielding naive UTC timestamps.
fn push_first(qb: &mut Qb<'_>, q: &Query) {
    match q.realtime_minutes {
        Some(m) => {
            qb.push("((now() AT TIME ZONE 'UTC') - make_interval(mins => ");
            qb.push_bind(m as i32);
            qb.push("))");
        }
        None => {
            qb.push("((");
            qb.push_bind(q.range.from);
            qb.push("::date)::timestamp AT TIME ZONE ");
            qb.push_bind(q.timezone.clone());
            qb.push(" AT TIME ZONE 'UTC')");
        }
    }
}

/// Exclusive upper bound.
fn push_end(qb: &mut Qb<'_>, q: &Query) {
    match q.realtime_minutes {
        Some(_) => {
            qb.push("((now() AT TIME ZONE 'UTC') + interval '1 second')");
        }
        None => {
            qb.push("((");
            qb.push_bind(q.range.to + Duration::days(1));
            qb.push("::date)::timestamp AT TIME ZONE ");
            qb.push_bind(q.timezone.clone());
            qb.push(" AT TIME ZONE 'UTC')");
        }
    }
}

fn push_event_bounds(qb: &mut Qb<'_>, q: &Query) {
    qb.push(" AND timestamp >= ");
    push_first(qb, q);
    qb.push(" AND timestamp < ");
    push_end(qb, q);
}

/// `WhereBuilder.filter_time_range(:sessions, _)`: sessions active in the range.
fn push_session_bounds(qb: &mut Qb<'_>, q: &Query) {
    qb.push(" AND start >= ");
    push_first(qb, q);
    qb.push(" - interval '7 days' AND timestamp >= ");
    push_first(qb, q);
    qb.push(" AND start < ");
    push_end(qb, q);
}

/// Local (site timezone) time of a naive UTC column.
fn push_local(qb: &mut Qb<'_>, q: &Query, col: &str) {
    qb.push(format!("(({col}) AT TIME ZONE 'UTC' AT TIME ZONE "));
    qb.push_bind(q.timezone.clone());
    qb.push(")");
}

// ---------------------------------------------------------------------------------------------
// Goals

/// `GoalMatching`: the condition under which an events row completes `g`.
fn push_goal_match(qb: &mut Qb<'_>, g: &Goal) {
    qb.push("(");
    match g.kind() {
        GoalKind::Event => {
            qb.push("name = ");
            qb.push_bind(g.event_name.clone().unwrap_or_default());
        }
        kind => {
            if kind == GoalKind::Scroll {
                qb.push("name = 'engagement' AND scroll_depth BETWEEN ");
                qb.push_bind(g.scroll_threshold);
                qb.push(" AND 100");
            } else {
                qb.push("name = 'pageview'");
            }
            let path = g.page_path.clone().unwrap_or_default();
            if path.contains('*') || path.contains('|') {
                qb.push(" AND pathname ~ ");
                qb.push_bind(crate::query::page_regex(&path));
            } else {
                qb.push(" AND pathname = ");
                qb.push_bind(path);
            }
        }
    }
    for (k, v) in &g.custom_props {
        qb.push(" AND meta_values[array_position(meta_keys, ");
        qb.push_bind(k.clone());
        qb.push(")] = ");
        qb.push_bind(v.clone());
    }
    qb.push(")");
}

/// Goals named by the top-level `event:goal` filters (all goals when there are none), as
/// `preloaded_goals.matching_toplevel_filters`.
fn matching_goals(q: &Query) -> Vec<&Goal> {
    let goal_filters: Vec<&Filter> = q
        .filters
        .iter()
        .filter(|f| f.column == Column::Goal && !f.negate)
        .collect();
    q.goals
        .iter()
        .filter(|g| {
            goal_filters
                .iter()
                .all(|f| f.values.iter().any(|v| v == &g.display_name))
        })
        .collect()
}

fn has_goal_filter(q: &Query) -> bool {
    q.filters.iter().any(|f| f.column == Column::Goal)
}

// ---------------------------------------------------------------------------------------------
// Filters

fn column_sql(c: &Column) -> String {
    match c {
        Column::Event("city_geoname_id") => "city_geoname_id::text".into(),
        Column::Event(c) | Column::SessionOnly(c) => (*c).into(),
        Column::Prop(_) | Column::Goal => unreachable!("handled separately"),
    }
}

fn push_value_expr(qb: &mut Qb<'_>, c: &Column) {
    match c {
        Column::Prop(k) => {
            qb.push("coalesce(meta_values[array_position(meta_keys, ");
            qb.push_bind(k.clone());
            qb.push(")], '')");
        }
        c => {
            qb.push(column_sql(c));
        }
    }
}

fn push_filter(qb: &mut Qb<'_>, q: &Query, f: &Filter) {
    qb.push(if f.negate {
        " AND NOT coalesce(("
    } else {
        " AND ("
    });
    if f.column == Column::Goal {
        let goals: Vec<&Goal> = q
            .goals
            .iter()
            .filter(|g| f.values.iter().any(|v| v == &g.display_name))
            .collect();
        if goals.is_empty() {
            qb.push("false");
        }
        for (i, g) in goals.iter().enumerate() {
            if i > 0 {
                qb.push(" OR ");
            }
            push_goal_match(qb, g);
        }
    } else if let Some(re) = &f.regex {
        push_value_expr(qb, &f.column);
        qb.push(" ~ ");
        qb.push_bind(re.clone());
    } else {
        push_value_expr(qb, &f.column);
        qb.push(" = ANY(");
        qb.push_bind(f.values.clone());
        qb.push(")");
        if let Column::Prop(k) = &f.column {
            if f.values.iter().any(|v| v == "(none)") {
                qb.push(" OR NOT (");
                qb.push_bind(k.clone());
                qb.push(" = ANY(meta_keys))");
            }
        }
    }
    qb.push(if f.negate { "), false)" } else { ")" });
}

/// `FROM events WHERE ...`; session-only filters go through a sessions subquery.
fn push_events_where(qb: &mut Qb<'_>, q: &Query, include_engagement: bool) {
    qb.push(" WHERE site_id = ");
    qb.push_bind(q.site_id);
    if !include_engagement && !has_goal_filter(q) {
        qb.push(" AND name <> 'engagement'");
    }
    push_event_bounds(qb, q);
    let (session_only, event): (Vec<&Filter>, Vec<&Filter>) = q
        .filters
        .iter()
        .partition(|f| matches!(f.column, Column::SessionOnly(_)));
    for f in event {
        push_filter(qb, q, f);
    }
    if !session_only.is_empty() {
        qb.push(" AND session_id IN (SELECT session_id FROM sessions WHERE site_id = ");
        qb.push_bind(q.site_id);
        push_session_bounds(qb, q);
        for f in session_only {
            push_filter(qb, q, f);
        }
        qb.push(")");
    }
}

/// `FROM sessions WHERE ...`; event-only filters go through an events subquery.
fn push_sessions_where(qb: &mut Qb<'_>, q: &Query) {
    qb.push(" WHERE site_id = ");
    qb.push_bind(q.site_id);
    push_session_bounds(qb, q);
    let (event_only, session): (Vec<&Filter>, Vec<&Filter>) =
        q.filters.iter().partition(|f| f.column.is_event_only());
    for f in session {
        push_filter(qb, q, f);
    }
    if !event_only.is_empty() {
        qb.push(" AND session_id IN (SELECT session_id FROM events WHERE site_id = ");
        qb.push_bind(q.site_id);
        push_event_bounds(qb, q);
        for f in event_only {
            push_filter(qb, q, f);
        }
        qb.push(")");
    }
}

// ---------------------------------------------------------------------------------------------
// Dimension expressions

#[derive(Clone, Copy, PartialEq, Eq)]
enum Table {
    Events,
    Sessions,
    SessionsSmeared,
}

fn push_time_dim(qb: &mut Qb<'_>, q: &Query, iv: Interval, table: Table) {
    // Sessions are bucketed by their last event, clamped to the range end (Expression.ex).
    let local = |qb: &mut Qb<'_>| match table {
        Table::Events => push_local(qb, q, "timestamp"),
        Table::Sessions => {
            qb.push("((least(timestamp, ");
            push_end(qb, q);
            qb.push(" - interval '1 second')) AT TIME ZONE 'UTC' AT TIME ZONE ");
            qb.push_bind(q.timezone.clone());
            qb.push(")");
        }
        Table::SessionsSmeared => {
            qb.push("slot");
        }
    };
    match iv {
        Interval::Minute => {
            qb.push("to_char(date_trunc('minute', ");
            local(qb);
            qb.push("), 'YYYY-MM-DD HH24:MI:SS')");
        }
        Interval::Hour => {
            qb.push("to_char(date_trunc('hour', ");
            local(qb);
            qb.push("), 'YYYY-MM-DD HH24:MI:SS')");
        }
        Interval::Date => {
            qb.push("to_char(");
            local(qb);
            qb.push(", 'YYYY-MM-DD')");
        }
        Interval::Week => {
            qb.push("to_char(greatest(date_trunc('week', ");
            local(qb);
            qb.push(")::date, ");
            qb.push_bind(q.range.from);
            qb.push("::date), 'YYYY-MM-DD')");
        }
        Interval::Month => {
            qb.push("to_char(date_trunc('month', ");
            local(qb);
            qb.push("), 'YYYY-MM-DD')");
        }
    }
}

fn push_dim(qb: &mut Qb<'_>, q: &Query, d: &Dim, table: Table) -> Result<(), QueryError> {
    match d {
        Dim::Time(iv) => push_time_dim(qb, q, *iv, table),
        Dim::Prop(p) => {
            let (col, _) = property(p)?;
            match (&col, table) {
                (Column::Goal, Table::Events) => {
                    qb.push("g.idx::text");
                }
                (Column::Prop(_), Table::Events) => push_value_expr(qb, &col),
                (Column::Event("pathname"), Table::Sessions) => {
                    // Optimizer.split_sessions_query: session metrics per page use the entry page.
                    qb.push("entry_page");
                }
                (Column::Event("name") | Column::Prop(_) | Column::Goal, _) => {
                    return Err(QueryError(format!(
                        "Session metric(s) cannot be queried along with event dimension(s) [\"{p}\"]"
                    )))
                }
                (Column::SessionOnly(_), Table::Events) => {
                    return Err(QueryError(format!(
                        "Event metric(s) cannot be queried along with session dimension(s) [\"{p}\"]"
                    )))
                }
                (c, _) => {
                    qb.push(column_sql(c));
                }
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Core

/// One result row: dimension values (raw, before labels) and metric values.
#[derive(Debug, Clone, Default)]
pub struct ResultRow {
    pub dims: Vec<String>,
    pub metrics: HashMap<&'static str, Value>,
}

#[derive(Default)]
struct Split {
    events: Vec<Metric>,
    sessions: Vec<Metric>,
    smeared: Vec<Metric>,
}

/// `TableDecider.metric_split/2` (with `legacy_breakdown: true`).
fn metric_split(q: &Query, dims: &[Dim], base: &[Metric]) -> Result<Split, QueryError> {
    let minute = dims.contains(&Dim::Time(Interval::Minute));
    let goal_filter = has_goal_filter(q);
    let mut m_event = vec![];
    let mut m_session = vec![];
    let mut m_either = vec![];
    for &m in base {
        let part = match m {
            Metric::Visitors | Metric::Visits if minute && !goal_filter => Part::Session,
            Metric::Visitors | Metric::Visits | Metric::Pageviews | Metric::Events => Part::Either,
            Metric::TimeOnPage => Part::Event,
            Metric::BounceRate | Metric::VisitDuration | Metric::ViewsPerVisit => Part::Session,
            _ => continue,
        };
        match part {
            Part::Event => m_event.push(m),
            Part::Session => m_session.push(m),
            Part::Either => m_either.push(m),
        }
    }
    let parts = |cols: Vec<Column>| -> (bool, bool) {
        (
            cols.iter().any(|c| column_part(c) == Part::Event),
            cols.iter().any(|c| column_part(c) == Part::Session),
        )
    };
    let (f_event, f_session) = parts(q.filters.iter().map(|f| f.column.clone()).collect());
    let mut dim_cols = vec![];
    for d in dims {
        if let Some(c) = dim_column(d)? {
            dim_cols.push(c);
        }
    }
    let (d_event, d_session) = parts(dim_cols);
    let all = |a: &[Metric], b: &[Metric]| [a, b].concat();
    let mut split = Split::default();
    if m_event.is_empty() && !f_event && !d_event {
        split.sessions = all(&m_session, &m_either);
    } else if m_session.is_empty() && !f_session && !d_session {
        split.events = all(&m_event, &m_either);
    } else if m_event.is_empty() && !d_event {
        split.sessions = all(&m_session, &m_either);
    } else if m_session.is_empty() && !d_session {
        split.events = all(&m_event, &m_either);
    } else {
        split.events = all(&m_event, &m_either);
        split.sessions = m_session;
    }
    let smear = dims
        .iter()
        .any(|d| matches!(d, Dim::Time(Interval::Minute | Interval::Hour)))
        && !goal_filter;
    if smear {
        let (s, rest): (Vec<Metric>, Vec<Metric>) = split
            .sessions
            .iter()
            .partition(|m| matches!(m, Metric::Visitors | Metric::Visits));
        split.smeared = s;
        split.sessions = rest;
    }
    Ok(split)
}

fn event_metric_sql(m: Metric) -> &'static str {
    match m {
        Metric::Visitors => "count(DISTINCT user_id)::bigint",
        Metric::Visits => "count(DISTINCT session_id)::bigint",
        Metric::Pageviews => "(count(*) FILTER (WHERE name = 'pageview'))::bigint",
        Metric::Events => "(count(*) FILTER (WHERE name <> 'engagement'))::bigint",
        Metric::TimeOnPage => {
            "(CASE WHEN count(DISTINCT session_id) FILTER (WHERE name = 'engagement') > 0 \
             THEN round(coalesce(sum(engagement_time) FILTER (WHERE name = 'engagement'), 0) / 1000.0 \
             / count(DISTINCT session_id) FILTER (WHERE name = 'engagement')) END)::bigint"
        }
        _ => unreachable!(),
    }
}

fn session_metric_sql(m: Metric) -> &'static str {
    match m {
        Metric::Visitors => "count(DISTINCT user_id)::bigint",
        Metric::Visits => "count(*)::bigint",
        Metric::Pageviews => "coalesce(sum(pageviews), 0)::bigint",
        Metric::Events => "coalesce(sum(events), 0)::bigint",
        Metric::VisitDuration => "coalesce(round(avg(duration)), 0)::bigint",
        Metric::ViewsPerVisit => "coalesce(round(avg(pageviews), 2), 0)::float8",
        _ => unreachable!(),
    }
}

/// The page filters of the query, used by bounce_rate (`session_metric(:bounce_rate, _)`):
/// only sessions that entered on a filtered page count.
fn push_bounce_rate(qb: &mut Qb<'_>, q: &Query) {
    let page_filters: Vec<Filter> = q
        .filters
        .iter()
        .filter(|f| f.column == Column::Event("pathname"))
        .map(|f| Filter {
            column: Column::SessionOnly("entry_page"),
            ..f.clone()
        })
        .collect();
    let cond = |qb: &mut Qb<'_>| {
        qb.push("true");
        for f in &page_filters {
            push_filter(qb, q, f);
        }
    };
    qb.push("coalesce(round(100.0 * count(*) FILTER (WHERE is_bounce AND ");
    cond(qb);
    qb.push(") / nullif(count(*) FILTER (WHERE ");
    cond(qb);
    qb.push("), 0)), 0)::bigint");
}

/// Builds `SELECT d0, d1, ..., metrics FROM <table> ... GROUP BY dims`.
fn push_part(
    qb: &mut Qb<'_>,
    q: &Query,
    dims: &[Dim],
    metrics: &[Metric],
    table: Table,
) -> Result<(), QueryError> {
    qb.push("SELECT ");
    for (i, d) in dims.iter().enumerate() {
        push_dim(qb, q, d, table)?;
        qb.push(format!(" AS d{i}, "));
    }
    for (i, m) in metrics.iter().enumerate() {
        if i > 0 {
            qb.push(", ");
        }
        match (table, m) {
            (Table::Events, m) => {
                qb.push(event_metric_sql(*m));
            }
            (_, Metric::BounceRate) => push_bounce_rate(qb, q),
            (Table::SessionsSmeared, Metric::Visits) => {
                qb.push("count(DISTINCT session_id)::bigint");
            }
            (_, m) => {
                qb.push(session_metric_sql(*m));
            }
        }
        qb.push(format!(" AS {}", m.name()));
    }
    if metrics.is_empty() {
        qb.push("1 AS _one");
    }
    match table {
        Table::Events => {
            qb.push(" FROM events");
            let goal_dim = dims
                .iter()
                .any(|d| matches!(d, Dim::Prop(p) if p == "event:goal"));
            if goal_dim {
                let goals = matching_goals(q);
                qb.push(" CROSS JOIN LATERAL unnest(ARRAY[NULL::int");
                for (i, g) in goals.iter().enumerate() {
                    qb.push(", CASE WHEN ");
                    push_goal_match(qb, g);
                    qb.push(format!(" THEN {} END", i + 1));
                }
                qb.push("]) AS g(idx)");
            }
            push_events_where(qb, q, metrics.contains(&Metric::TimeOnPage) || goal_dim);
            if goal_dim {
                qb.push(" AND g.idx IS NOT NULL");
            }
        }
        Table::Sessions => {
            qb.push(" FROM sessions");
            push_sessions_where(qb, q);
        }
        Table::SessionsSmeared => {
            let trunc = if dims.contains(&Dim::Time(Interval::Minute)) {
                "minute"
            } else {
                "hour"
            };
            qb.push(format!(
                " FROM sessions CROSS JOIN LATERAL generate_series(date_trunc('{trunc}', "
            ));
            qb.push("(greatest(start, ");
            push_first(qb, q);
            qb.push(")) AT TIME ZONE 'UTC' AT TIME ZONE ");
            qb.push_bind(q.timezone.clone());
            qb.push(format!("), date_trunc('{trunc}', "));
            qb.push("(least(timestamp, ");
            push_end(qb, q);
            qb.push(" - interval '1 second')) AT TIME ZONE 'UTC' AT TIME ZONE ");
            qb.push_bind(q.timezone.clone());
            qb.push(format!("), interval '1 {trunc}') AS slot"));
            push_sessions_where(qb, q);
        }
    }
    if !dims.is_empty() {
        qb.push(" GROUP BY ");
        for i in 0..dims.len() {
            if i > 0 {
                qb.push(", ");
            }
            qb.push(format!("d{i}"));
        }
    }
    Ok(())
}

/// Ordering and pagination for `run`.
#[derive(Clone, Copy, Debug)]
pub struct Page {
    pub order: Option<Metric>,
    pub limit: i64,
    pub offset: i64,
}

/// Base metrics (no special metrics) for the dimensions, in one SQL statement.
async fn run_base(
    pool: &PgPool,
    q: &Query,
    dims: &[Dim],
    metrics: &[Metric],
    page: Option<Page>,
) -> Result<Vec<ResultRow>, QueryError> {
    let split = metric_split(q, dims, metrics)?;
    let mut parts: Vec<(Table, Vec<Metric>)> = vec![];
    if !split.events.is_empty() {
        parts.push((Table::Events, split.events));
    }
    if !split.sessions.is_empty() {
        parts.push((Table::Sessions, split.sessions));
    }
    if !split.smeared.is_empty() {
        parts.push((Table::SessionsSmeared, split.smeared));
    }
    if parts.is_empty() {
        // Only special metrics: drive rows from visitors on events.
        parts.push((Table::Events, vec![Metric::Visitors]));
    }
    let event_dims = dims.iter().any(|d| {
        dim_column(d)
            .ok()
            .flatten()
            .is_some_and(|c| column_part(&c) == Part::Event)
    });
    let mut qb = Qb::new("WITH ");
    for (i, (table, ms)) in parts.iter().enumerate() {
        if i > 0 {
            qb.push(", ");
        }
        qb.push(format!("p{i} AS ("));
        push_part(&mut qb, q, dims, ms, *table)?;
        qb.push(")");
    }
    qb.push(" SELECT ");
    let dcols: Vec<String> = (0..dims.len()).map(|i| format!("d{i}")).collect();
    for c in &dcols {
        qb.push(format!("{c}, "));
    }
    let mut all_metrics = vec![];
    for (i, (_, ms)) in parts.iter().enumerate() {
        for m in ms {
            all_metrics.push(*m);
            qb.push(format!("p{i}.{} AS {}, ", m.name(), m.name()));
        }
    }
    qb.push("1 AS _one FROM p0");
    for i in 1..parts.len() {
        // Event dimensions drive the rows (pages without pageviews don't show up for their
        // entries alone); otherwise either side may have the row.
        let join = if event_dims { "LEFT" } else { "FULL" };
        if dcols.is_empty() {
            qb.push(format!(" CROSS JOIN p{i}"));
        } else {
            qb.push(format!(" {join} JOIN p{i} USING ({})", dcols.join(", ")));
        }
    }
    if let Some(p) = page {
        let order = p
            .order
            .filter(|m| all_metrics.contains(m))
            .or_else(|| all_metrics.first().copied());
        qb.push(" ORDER BY ");
        if let Some(m) = order {
            qb.push(format!("{} DESC NULLS LAST, ", m.name()));
        }
        qb.push(if dcols.is_empty() {
            "1".to_string()
        } else {
            dcols.join(" ASC, ") + " ASC"
        });
        qb.push(" LIMIT ");
        qb.push_bind(p.limit);
        qb.push(" OFFSET ");
        qb.push_bind(p.offset);
    }
    let rows = qb.build().fetch_all(pool).await.map_err(db_err)?;
    Ok(rows
        .iter()
        .map(|row| {
            let dims = (0..dims.len())
                .map(|i| {
                    row.try_get::<Option<String>, _>(i)
                        .ok()
                        .flatten()
                        .unwrap_or_default()
                })
                .collect();
            let mut metrics = HashMap::new();
            for m in &all_metrics {
                let v = match m {
                    Metric::ViewsPerVisit => row
                        .try_get::<Option<f64>, _>(m.name())
                        .ok()
                        .flatten()
                        .map(Value::from)
                        .unwrap_or(json!(0.0)),
                    Metric::TimeOnPage => row
                        .try_get::<Option<i64>, _>(m.name())
                        .ok()
                        .flatten()
                        .map(Value::from)
                        .unwrap_or(Value::Null),
                    _ => json!(row
                        .try_get::<Option<i64>, _>(m.name())
                        .ok()
                        .flatten()
                        .unwrap_or(0)),
                };
                metrics.insert(m.name(), v);
            }
            ResultRow { dims, metrics }
        })
        .collect())
}

/// `SpecialMetrics.add_special_metric(q, :scroll_depth, ...)`: per dimension, the average over
/// sessions of the deepest scroll.
async fn scroll_depth(
    pool: &PgPool,
    q: &Query,
    dims: &[Dim],
) -> Result<HashMap<Vec<String>, Value>, QueryError> {
    let mut qb = Qb::new("SELECT ");
    for i in 0..dims.len() {
        qb.push(format!("d{i}, "));
    }
    qb.push("round(avg(m))::bigint AS v FROM (SELECT ");
    for (i, d) in dims.iter().enumerate() {
        push_dim(&mut qb, q, d, Table::Events)?;
        qb.push(format!(" AS d{i}, "));
    }
    qb.push("session_id, max(scroll_depth) AS m FROM events");
    let goal_dim = dims
        .iter()
        .any(|d| matches!(d, Dim::Prop(p) if p == "event:goal"));
    if goal_dim {
        return Ok(HashMap::new());
    }
    push_events_where(&mut qb, q, true);
    qb.push(" AND name = 'engagement' AND scroll_depth <= 100 GROUP BY ");
    for i in 0..dims.len() {
        qb.push(format!("d{i}, "));
    }
    qb.push("session_id) x");
    if !dims.is_empty() {
        qb.push(" GROUP BY ");
        qb.push(
            (0..dims.len())
                .map(|i| format!("d{i}"))
                .collect::<Vec<_>>()
                .join(", "),
        );
    }
    let rows = qb.build().fetch_all(pool).await.map_err(db_err)?;
    Ok(rows
        .iter()
        .map(|row| {
            let key = (0..dims.len())
                .map(|i| {
                    row.try_get::<Option<String>, _>(i)
                        .ok()
                        .flatten()
                        .unwrap_or_default()
                })
                .collect();
            let v: Option<i64> = row.try_get("v").ok().flatten();
            (key, v.map(Value::from).unwrap_or(Value::Null))
        })
        .collect())
}

/// Visitors per dimension key.
async fn visitors_by(
    pool: &PgPool,
    q: &Query,
    dims: &[Dim],
) -> Result<HashMap<Vec<String>, i64>, QueryError> {
    Ok(run_base(pool, q, dims, &[Metric::Visitors], None)
        .await?
        .into_iter()
        .map(|r| {
            let v = r
                .metrics
                .get("visitors")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            (r.dims, v)
        })
        .collect())
}

fn without_goal_and_props(q: &Query) -> Query {
    let mut q = q.clone();
    q.filters
        .retain(|f| !matches!(f.column, Column::Goal | Column::Prop(_)));
    q
}

fn rate(part: i64, total: i64) -> Value {
    if total > 0 {
        json!(((part as f64 / total as f64) * 10000.0).round() / 100.0)
    } else {
        json!(0.0)
    }
}

/// Runs a query: base metrics in SQL, then special metrics, in the order asked for.
pub async fn run(
    pool: &PgPool,
    q: &Query,
    dims: &[Dim],
    metrics: &[Metric],
    page: Option<Page>,
) -> Result<Vec<ResultRow>, QueryError> {
    let special = |m: &Metric| {
        matches!(
            m,
            Metric::ConversionRate | Metric::Percentage | Metric::ScrollDepth
        )
    };
    let mut base: Vec<Metric> = metrics.iter().copied().filter(|m| !special(m)).collect();
    let needs_visitors = metrics
        .iter()
        .any(|m| matches!(m, Metric::ConversionRate | Metric::Percentage));
    if (needs_visitors || base.is_empty()) && !base.contains(&Metric::Visitors) {
        base.push(Metric::Visitors);
    }
    let page = page.map(|mut p| {
        if p.order
            .is_none_or(|m| special(&m) || m == Metric::TimeOnPage)
        {
            p.order = base
                .iter()
                .copied()
                .find(|m| *m != Metric::TimeOnPage)
                .or(Some(Metric::Visitors));
        }
        p
    });
    let mut rows = run_base(pool, q, dims, &base, page).await?;
    if metrics.contains(&Metric::ConversionRate) {
        let grouped_by_goal_or_prop = dims.iter().any(
            |d| matches!(d, Dim::Prop(p) if p == "event:goal" || p.starts_with("event:props:")),
        );
        let totals_q = without_goal_and_props(q);
        if dims.is_empty() || grouped_by_goal_or_prop {
            let total = visitors_by(pool, &totals_q, &[])
                .await?
                .into_values()
                .next()
                .unwrap_or(0);
            for r in &mut rows {
                let v = r.metrics["visitors"].as_i64().unwrap_or(0);
                r.metrics.insert("conversion_rate", rate(v, total));
            }
        } else {
            // group_conversion_rate
            let totals = visitors_by(pool, &totals_q, dims).await?;
            for r in &mut rows {
                let v = r.metrics["visitors"].as_i64().unwrap_or(0);
                let t = totals.get(&r.dims).copied().unwrap_or(0);
                r.metrics.insert("conversion_rate", rate(v, t));
            }
        }
    }
    if metrics.contains(&Metric::Percentage) {
        let total = visitors_by(pool, q, &[])
            .await?
            .into_values()
            .next()
            .unwrap_or(0);
        for r in &mut rows {
            let v = r.metrics["visitors"].as_i64().unwrap_or(0);
            let p = if total > 0 {
                rate(v, total)
            } else {
                Value::Null
            };
            r.metrics.insert("percentage", p);
        }
    }
    if metrics.contains(&Metric::ScrollDepth) {
        let sd = scroll_depth(pool, q, dims).await?;
        for r in &mut rows {
            r.metrics.insert(
                "scroll_depth",
                sd.get(&r.dims).cloned().unwrap_or(Value::Null),
            );
        }
    }
    if dims.is_empty() && rows.is_empty() {
        rows.push(ResultRow::default());
    }
    for r in &mut rows {
        for m in metrics {
            r.metrics.entry(m.name()).or_insert_with(|| zero(*m));
        }
    }
    Ok(rows)
}

fn zero(m: Metric) -> Value {
    match m {
        Metric::ViewsPerVisit | Metric::ConversionRate => json!(0.0),
        Metric::TimeOnPage | Metric::ScrollDepth | Metric::Percentage => Value::Null,
        _ => json!(0),
    }
}

// ---------------------------------------------------------------------------------------------
// Stats API v1 endpoints

pub async fn today_in(pool: &PgPool, tz: &str) -> sqlx::Result<Date> {
    sqlx::query_scalar("SELECT (now() AT TIME ZONE $1)::date")
        .bind(tz)
        .fetch_one(pool)
        .await
}

pub async fn now_in(pool: &PgPool, tz: &str) -> sqlx::Result<PrimitiveDateTime> {
    sqlx::query_scalar("SELECT date_trunc('minute', now() AT TIME ZONE $1)")
        .bind(tz)
        .fetch_one(pool)
        .await
}

/// `/api/v1/stats/aggregate` results: `{"visitors": {"value": 1}, ...}`.
pub async fn aggregate(pool: &PgPool, q: &Query, metrics: &[Metric]) -> sqlx::Result<Value> {
    aggregate_compare(pool, q, metrics, None)
        .await
        .map_err(|e| sqlx::Error::Protocol(e.0))
}

/// `Compare.calculate_change/3`.
pub fn change(m: Metric, old: &Value, new: &Value) -> Value {
    match m {
        Metric::ConversionRate => match (old.as_f64(), new.as_f64()) {
            (Some(o), Some(n)) => json!(((n - o) * 10.0).round() / 10.0),
            _ => Value::Null,
        },
        Metric::BounceRate => match (old.as_i64(), new.as_i64()) {
            (Some(o), Some(n)) if o > 0 => json!(n - o),
            _ => Value::Null,
        },
        _ => match (old.as_f64(), new.as_f64()) {
            (Some(o), Some(n)) => {
                if o == 0.0 {
                    json!(if n > 0.0 {
                        100
                    } else if n < 0.0 {
                        -100
                    } else {
                        0
                    })
                } else {
                    json!(((n - o) / o * 100.0).round() as i64)
                }
            }
            _ => Value::Null,
        },
    }
}

/// Aggregate with an optional comparison query (`compare=previous_period`): adds `change`.
pub async fn aggregate_compare(
    pool: &PgPool,
    q: &Query,
    metrics: &[Metric],
    compare: Option<&Query>,
) -> Result<Value, QueryError> {
    let cur = run(pool, q, &[], metrics, None).await?.remove(0);
    let prev = match compare {
        Some(cq) => Some(run(pool, cq, &[], metrics, None).await?.remove(0)),
        None => None,
    };
    let mut out = Map::new();
    for m in metrics {
        let v = cur.metrics.get(m.name()).cloned().unwrap_or(Value::Null);
        let mut item = Map::new();
        item.insert("value".into(), v.clone());
        if let Some(p) = &prev {
            let old = p.metrics.get(m.name()).cloned().unwrap_or(Value::Null);
            item.insert("change".into(), change(*m, &old, &v));
            item.insert("comparison_value".into(), old);
        }
        out.insert(m.name().into(), Value::Object(item));
    }
    Ok(Value::Object(out))
}

/// `Comparisons.get_comparison_date_range(_, :previous_period, false)`: the source range
/// trimmed to today, shifted back by its own length.
pub fn previous_period(range: DateRange, today: Date) -> DateRange {
    let last = range.to.min(today).max(range.from);
    let days = (last - range.from).whole_days() + 1;
    DateRange {
        from: range.from - Duration::days(days),
        to: last - Duration::days(days),
    }
}

/// Bucket labels for a timeseries, in order, as upstream fills them.
pub fn buckets(
    range: DateRange,
    interval: Interval,
    realtime: Option<(PrimitiveDateTime, i64)>,
) -> Vec<String> {
    let fmt_dt =
        |t: PrimitiveDateTime| format!("{} {:02}:{:02}:00", t.date(), t.hour(), t.minute());
    let mut out = vec![];
    if let Some((now, minutes)) = realtime {
        let step = if interval == Interval::Hour { 60 } else { 1 };
        let mut t = now - Duration::minutes(minutes - 1);
        if step == 60 {
            t = t.replace_minute(0).unwrap();
        }
        while t <= now {
            out.push(fmt_dt(t));
            t += Duration::minutes(step);
        }
        return out;
    }
    match interval {
        Interval::Date => {
            let mut d = range.from;
            while d <= range.to {
                out.push(d.to_string());
                d += Duration::days(1);
            }
        }
        Interval::Week => {
            let mut d = range.from;
            while d <= range.to {
                out.push(d.to_string());
                d += Duration::days(1);
                while d.weekday() != Weekday::Monday {
                    d += Duration::days(1);
                }
            }
        }
        Interval::Month => {
            let mut d = range.from.replace_day(1).unwrap();
            while d <= range.to {
                out.push(d.to_string());
                d = (d + Duration::days(32)).replace_day(1).unwrap();
            }
        }
        Interval::Hour | Interval::Minute => {
            let step = if interval == Interval::Hour { 60 } else { 1 };
            let mut t = range.from.midnight();
            let end = (range.to + Duration::days(1)).midnight();
            while t < end {
                out.push(fmt_dt(t));
                t += Duration::minutes(step);
            }
        }
    }
    out
}

/// `/api/v1/stats/timeseries` results: `[{"date": "2026-01-01", "visitors": 1}, ...]`,
/// one row per bucket including empty ones.
pub async fn timeseries(
    pool: &PgPool,
    q: &Query,
    metrics: &[Metric],
    interval: Interval,
) -> Result<Value, QueryError> {
    let realtime = match q.realtime_minutes {
        Some(m) => Some((now_in(pool, &q.timezone).await.map_err(db_err)?, m)),
        None => None,
    };
    let rows = run(pool, q, &[Dim::Time(interval)], metrics, None).await?;
    let mut by: HashMap<String, ResultRow> =
        rows.into_iter().map(|r| (r.dims[0].clone(), r)).collect();
    let out = buckets(q.range, interval, realtime)
        .into_iter()
        .map(|label| {
            let found = by.remove(&label);
            let mut item = Map::new();
            item.insert("date".into(), json!(label));
            for m in metrics {
                let v = found
                    .as_ref()
                    .and_then(|r| r.metrics.get(m.name()).cloned())
                    .unwrap_or_else(|| zero(*m));
                item.insert(m.name().into(), v);
            }
            Value::Object(item)
        })
        .collect();
    Ok(Value::Array(out))
}

/// `Legacy.Breakdown.transform_dimensions/1`.
pub fn v1_dims(prop: &str) -> Vec<String> {
    match prop {
        "visit:browser_version" => vec!["visit:browser".into(), prop.into()],
        "visit:os_version" => vec!["visit:os".into(), prop.into()],
        p => vec![p.into()],
    }
}

/// `Legacy.Breakdown.dimension_filters/1` (`@filter_dimensions_not`).
fn v1_dimension_filter(prop: &str) -> Option<Filter> {
    let values: Vec<&str> = match prop {
        "visit:city" => vec!["0"],
        "visit:country" => vec!["", "ZZ"],
        "visit:region" | "visit:utm_medium" | "visit:utm_source" | "visit:utm_campaign"
        | "visit:utm_content" | "visit:utm_term" | "visit:entry_page" | "visit:exit_page" => {
            vec![""]
        }
        _ => return None,
    };
    Some(Filter {
        column: property(prop).ok()?.0,
        negate: true,
        values: values.into_iter().map(String::from).collect(),
        regex: None,
    })
}

/// Result key of a dimension (`Legacy.Breakdown.result_key/1`).
pub fn result_key(prop: &str) -> String {
    match prop.strip_prefix("event:props:") {
        Some(k) => k.to_string(),
        None => prop.split(':').nth(1).unwrap_or(prop).to_string(),
    }
}

/// `/api/v1/stats/breakdown` results: `[{"<key>": "...", "visitors": 1}, ...]`.
pub async fn breakdown(
    pool: &PgPool,
    q: &Query,
    prop: &str,
    metrics: &[Metric],
    limit: i64,
    page: i64,
) -> Result<Value, QueryError> {
    property(prop)?;
    let mut q = q.clone();
    if let Some(f) = v1_dimension_filter(prop) {
        q.filters.push(f);
    }
    let props = v1_dims(prop);
    let dims: Vec<Dim> = props.iter().cloned().map(Dim::Prop).collect();
    let rows = run(
        pool,
        &q,
        &dims,
        metrics,
        Some(Page {
            order: metrics.first().copied(),
            limit,
            offset: (page - 1) * limit,
        }),
    )
    .await?;
    let goals = matching_goals(&q);
    let out = rows
        .into_iter()
        .map(|r| {
            let mut item = Map::new();
            for (p, v) in props.iter().zip(r.dims) {
                let v = if p == "event:goal" {
                    v.parse::<usize>()
                        .ok()
                        .and_then(|i| goals.get(i - 1))
                        .map(|g| g.display_name.clone())
                        .unwrap_or_default()
                } else {
                    match (v.is_empty(), blank_label(p)) {
                        (true, Some(b)) => b.to_string(),
                        _ => v,
                    }
                };
                item.insert(result_key(p), json!(v));
            }
            for m in metrics {
                item.insert(
                    m.name().into(),
                    r.metrics.get(m.name()).cloned().unwrap_or_else(|| zero(*m)),
                );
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

/// Most used custom property keys in the query (`FilterSuggestions` "prop_key"), limited to
/// the site's `allowed_event_props` when set.
pub async fn prop_key_suggestions(
    pool: &PgPool,
    q: &Query,
    search: &str,
) -> Result<Vec<String>, QueryError> {
    let mut qb = Qb::new("SELECT k FROM events CROSS JOIN LATERAL unnest(meta_keys) AS k");
    push_events_where(&mut qb, q, false);
    qb.push(" AND k ILIKE ");
    qb.push_bind(search.to_string());
    qb.push(" AND (SELECT allowed_event_props IS NULL OR k = ANY(allowed_event_props) FROM sites WHERE id = ");
    qb.push_bind(q.site_id);
    qb.push(") GROUP BY k ORDER BY count(*) DESC, k LIMIT 25");
    let rows = qb.build().fetch_all(pool).await.map_err(db_err)?;
    Ok(rows
        .iter()
        .filter_map(|r| r.try_get::<String, _>(0).ok())
        .collect())
}

/// The site's goals, ordered as upstream lists them.
pub async fn load_goals(pool: &PgPool, site_id: i64) -> sqlx::Result<Vec<Goal>> {
    type GoalRow = (i64, String, Option<String>, Option<String>, i16, Value);
    let rows: Vec<GoalRow> = sqlx::query_as(
        "SELECT id, display_name, event_name, page_path, scroll_threshold, custom_props
         FROM goals WHERE site_id = $1 ORDER BY id",
    )
    .bind(site_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(id, display_name, event_name, page_path, scroll_threshold, props)| {
                let mut custom_props: Vec<(String, String)> = props
                    .as_object()
                    .map(|o| {
                        o.iter()
                            .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
                            .collect()
                    })
                    .unwrap_or_default();
                custom_props.sort();
                Goal {
                    id,
                    display_name,
                    event_name,
                    page_path,
                    scroll_threshold,
                    custom_props,
                }
            },
        )
        .collect())
}

// ---------------------------------------------------------------------------------------------
// Funnels

/// Visitors (sessions) reaching each step, in order, within 24 hours of the first step, as
/// ClickHouse's `windowFunnel(86400)` per session in `Plausible.Stats.Funnel`.
pub async fn funnel_steps(
    pool: &PgPool,
    q: &Query,
    steps: &[Goal],
) -> Result<Vec<i64>, QueryError> {
    if steps.is_empty() {
        return Ok(vec![]);
    }
    let mut qb = Qb::new("WITH base AS (SELECT session_id, timestamp, name, pathname, scroll_depth, meta_keys, meta_values FROM events");
    let mut fq = q.clone();
    fq.filters.retain(|f| f.column != Column::Goal);
    push_events_where(&mut qb, &fq, true);
    qb.push(")");
    for (i, g) in steps.iter().enumerate() {
        qb.push(format!(
            ", s{i} AS (SELECT b.session_id, min(b.timestamp) AS ts"
        ));
        if i == 0 {
            qb.push(", min(b.timestamp) AS t0 FROM base b WHERE ");
            push_goal_match_aliased(&mut qb, g);
        } else {
            qb.push(format!(
                ", min(p.t0) AS t0 FROM base b JOIN s{} p ON p.session_id = b.session_id \
                 AND b.timestamp >= p.ts AND b.timestamp <= p.t0 + interval '1 day' WHERE ",
                i - 1
            ));
            push_goal_match_aliased(&mut qb, g);
        }
        qb.push(" GROUP BY b.session_id)");
    }
    qb.push(" SELECT ");
    for i in 0..steps.len() {
        if i > 0 {
            qb.push(", ");
        }
        qb.push(format!("(SELECT count(*) FROM s{i})::bigint"));
    }
    let row = qb.build().fetch_one(pool).await.map_err(db_err)?;
    Ok((0..steps.len())
        .map(|i| row.try_get::<i64, _>(i).unwrap_or(0))
        .collect())
}

fn push_goal_match_aliased(qb: &mut Qb<'_>, g: &Goal) {
    // Column names are unique in `base`, so the unqualified match works on `b`.
    push_goal_match(qb, g);
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::{date, datetime};

    #[test]
    fn comparison_range() {
        let r = DateRange {
            from: date!(2026 - 03 - 01),
            to: date!(2026 - 03 - 31),
        };
        assert_eq!(
            previous_period(r, date!(2026 - 03 - 10)),
            DateRange {
                from: date!(2026 - 02 - 19),
                to: date!(2026 - 02 - 28)
            }
        );
        let d = DateRange {
            from: date!(2026 - 03 - 10),
            to: date!(2026 - 03 - 10),
        };
        assert_eq!(
            previous_period(d, date!(2026 - 03 - 10)),
            DateRange {
                from: date!(2026 - 03 - 09),
                to: date!(2026 - 03 - 09)
            }
        );
    }

    #[test]
    fn changes() {
        assert_eq!(change(Metric::Visitors, &json!(10), &json!(15)), json!(50));
        assert_eq!(change(Metric::Visitors, &json!(0), &json!(5)), json!(100));
        assert_eq!(
            change(Metric::BounceRate, &json!(40), &json!(35)),
            json!(-5)
        );
        assert_eq!(
            change(Metric::BounceRate, &json!(0), &json!(35)),
            Value::Null
        );
    }

    #[test]
    fn bucket_labels() {
        let r = DateRange {
            from: date!(2026 - 03 - 04),
            to: date!(2026 - 03 - 17),
        };
        assert_eq!(
            buckets(r, Interval::Week, None),
            vec!["2026-03-04", "2026-03-09", "2026-03-16"]
        );
        let d = DateRange {
            from: date!(2026 - 03 - 04),
            to: date!(2026 - 03 - 04),
        };
        let h = buckets(d, Interval::Hour, None);
        assert_eq!(h.len(), 24);
        assert_eq!(h[13], "2026-03-04 13:00:00");
        let rt = buckets(d, Interval::Minute, Some((datetime!(2026-03-04 10:05), 30)));
        assert_eq!(rt.len(), 30);
        assert_eq!(rt[0], "2026-03-04 09:36:00");
        assert_eq!(rt[29], "2026-03-04 10:05:00");
    }
}
