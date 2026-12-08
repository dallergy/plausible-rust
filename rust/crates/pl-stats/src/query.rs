//! Parsed v1 query: metrics, filters, property.

use crate::period::DateRange;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryError(pub String);

impl std::fmt::Display for QueryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metric {
    Visitors,
    Visits,
    Pageviews,
    Events,
    ViewsPerVisit,
    BounceRate,
    VisitDuration,
}

impl Metric {
    pub fn parse(s: &str) -> Result<Metric, QueryError> {
        Ok(match s {
            "visitors" => Metric::Visitors,
            "visits" => Metric::Visits,
            "pageviews" => Metric::Pageviews,
            "events" => Metric::Events,
            "views_per_visit" => Metric::ViewsPerVisit,
            "bounce_rate" => Metric::BounceRate,
            "visit_duration" => Metric::VisitDuration,
            // Not yet ported: time_on_page, scroll_depth, conversion_rate, exit_rate, percentage.
            other => return Err(QueryError(format!("The metric `{other}` is not recognized. Find valid metrics from the documentation: https://plausible.io/docs/stats-api#metrics"))),
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Metric::Visitors => "visitors",
            Metric::Visits => "visits",
            Metric::Pageviews => "pageviews",
            Metric::Events => "events",
            Metric::ViewsPerVisit => "views_per_visit",
            Metric::BounceRate => "bounce_rate",
            Metric::VisitDuration => "visit_duration",
        }
    }
    pub fn is_session(self) -> bool {
        matches!(
            self,
            Metric::Visits | Metric::ViewsPerVisit | Metric::BounceRate | Metric::VisitDuration
        )
    }
}

/// Where a property lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Column {
    /// A column present on `events` (event props or merged session props).
    Event(&'static str),
    /// A column present only on `sessions`.
    SessionOnly(&'static str),
    /// `event:props:<key>`
    Prop(String),
}

impl Column {
    pub fn is_event_only(&self) -> bool {
        matches!(
            self,
            Column::Event("name" | "pathname" | "hostname") | Column::Prop(_)
        )
    }
}

/// Maps a v1 property to its column and to the key used in breakdown results.
pub fn property(p: &str) -> Result<(Column, String), QueryError> {
    if let Some(k) = p.strip_prefix("event:props:") {
        return Ok((Column::Prop(k.to_string()), k.to_string()));
    }
    let col = match p {
        "event:page" => Column::Event("pathname"),
        "event:name" => Column::Event("name"),
        "event:hostname" => Column::Event("hostname"),
        "visit:source" => Column::Event("referrer_source"),
        "visit:referrer" => Column::Event("referrer"),
        "visit:utm_medium" => Column::Event("utm_medium"),
        "visit:utm_source" => Column::Event("utm_source"),
        "visit:utm_campaign" => Column::Event("utm_campaign"),
        "visit:utm_content" => Column::Event("utm_content"),
        "visit:utm_term" => Column::Event("utm_term"),
        "visit:device" => Column::Event("screen_size"),
        "visit:browser" => Column::Event("browser"),
        "visit:browser_version" => Column::Event("browser_version"),
        "visit:os" => Column::Event("operating_system"),
        "visit:os_version" => Column::Event("operating_system_version"),
        "visit:country" => Column::Event("country_code"),
        "visit:region" => Column::Event("subdivision1_code"),
        "visit:city" => Column::Event("city_geoname_id"),
        "visit:entry_page" => Column::SessionOnly("entry_page"),
        "visit:exit_page" => Column::SessionOnly("exit_page"),
        _ => {
            return Err(QueryError(format!(
                "Invalid property '{p}'. Please provide a valid property for the breakdown endpoint: https://plausible.io/docs/stats-api#properties"
            )))
        }
    };
    let key = p.split(':').nth(1).unwrap_or(p).to_string();
    Ok((col, key))
}

/// Label upstream shows for an empty value in a breakdown (`Stats.SQL.Expression`).
pub fn blank_label(p: &str) -> Option<&'static str> {
    match p {
        "visit:source" | "visit:referrer" => Some("Direct / None"),
        "visit:utm_medium"
        | "visit:utm_source"
        | "visit:utm_campaign"
        | "visit:utm_content"
        | "visit:utm_term"
        | "visit:device"
        | "visit:os"
        | "visit:os_version"
        | "visit:browser"
        | "visit:browser_version" => Some("(not set)"),
        p if p.starts_with("event:props:") => Some("(none)"),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    pub column: Column,
    pub negate: bool,
    /// OR-ed values; `*` is a wildcard.
    pub values: Vec<String>,
}

/// v1 filter syntax: `event:page==/blog/**;visit:source!=Google|Bing`.
pub fn parse_filters(s: &str) -> Result<Vec<Filter>, QueryError> {
    s.split(';')
        .filter(|p| !p.trim().is_empty())
        .map(|part| {
            let (prop, negate, val) = if let Some((a, b)) = part.split_once("!=") {
                (a, true, b)
            } else if let Some((a, b)) = part.split_once("==") {
                (a, false, b)
            } else {
                return Err(QueryError(format!("Invalid filter expression: {part}")));
            };
            let (column, _) = property(prop.trim())?;
            let values = val.split('|').map(|v| v.trim().to_string()).collect();
            Ok(Filter {
                column,
                negate,
                values,
            })
        })
        .collect()
}

#[derive(Debug, Clone)]
pub struct Query {
    pub site_id: i64,
    pub timezone: String,
    pub range: DateRange,
    pub filters: Vec<Filter>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filters() {
        let f = parse_filters("event:page==/blog/*;visit:source!=Google|Bing").unwrap();
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].column, Column::Event("pathname"));
        assert!(f[1].negate);
        assert_eq!(f[1].values, vec!["Google", "Bing"]);
        assert!(parse_filters("visit:nope==x").is_err());
    }
}
