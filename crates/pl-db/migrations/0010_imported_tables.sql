-- Imported stats (CSV, Google Analytics), Postgres versions of CE's ClickHouse
-- imported_* tables. Same columns; UInt64/UInt32 become bigint. Rows are written once per
-- import and deleted by (site_id, import_id), so plain tables with one btree each suffice.
-- import_id 0 holds legacy (pre site_imports) Universal Analytics data.

CREATE TABLE IF NOT EXISTS imported_visitors (
    site_id bigint NOT NULL, import_id bigint NOT NULL, date date NOT NULL,
    visitors bigint NOT NULL DEFAULT 0, pageviews bigint NOT NULL DEFAULT 0,
    bounces bigint NOT NULL DEFAULT 0, visits bigint NOT NULL DEFAULT 0,
    visit_duration bigint NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS imported_visitors_site_date ON imported_visitors (site_id, date, import_id);

CREATE TABLE IF NOT EXISTS imported_sources (
    site_id bigint NOT NULL, import_id bigint NOT NULL, date date NOT NULL,
    source text NOT NULL DEFAULT '', channel text NOT NULL DEFAULT '', referrer text NOT NULL DEFAULT '',
    utm_source text NOT NULL DEFAULT '', utm_medium text NOT NULL DEFAULT '',
    utm_campaign text NOT NULL DEFAULT '', utm_content text NOT NULL DEFAULT '',
    utm_term text NOT NULL DEFAULT '',
    visitors bigint NOT NULL DEFAULT 0, visits bigint NOT NULL DEFAULT 0,
    visit_duration bigint NOT NULL DEFAULT 0, pageviews bigint NOT NULL DEFAULT 0,
    bounces bigint NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS imported_sources_site_date ON imported_sources (site_id, date, import_id);

CREATE TABLE IF NOT EXISTS imported_pages (
    site_id bigint NOT NULL, import_id bigint NOT NULL, date date NOT NULL,
    hostname text NOT NULL DEFAULT '', page text NOT NULL DEFAULT '',
    visits bigint NOT NULL DEFAULT 0, visitors bigint NOT NULL DEFAULT 0,
    pageviews bigint NOT NULL DEFAULT 0, exits bigint NOT NULL DEFAULT 0,
    total_scroll_depth bigint NOT NULL DEFAULT 0, total_scroll_depth_visits bigint NOT NULL DEFAULT 0,
    total_time_on_page bigint NOT NULL DEFAULT 0, total_time_on_page_visits bigint NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS imported_pages_site_date ON imported_pages (site_id, date, import_id);

CREATE TABLE IF NOT EXISTS imported_entry_pages (
    site_id bigint NOT NULL, import_id bigint NOT NULL, date date NOT NULL,
    entry_page text NOT NULL DEFAULT '',
    visitors bigint NOT NULL DEFAULT 0, entrances bigint NOT NULL DEFAULT 0,
    visit_duration bigint NOT NULL DEFAULT 0, bounces bigint NOT NULL DEFAULT 0,
    pageviews bigint NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS imported_entry_pages_site_date ON imported_entry_pages (site_id, date, import_id);

CREATE TABLE IF NOT EXISTS imported_exit_pages (
    site_id bigint NOT NULL, import_id bigint NOT NULL, date date NOT NULL,
    exit_page text NOT NULL DEFAULT '',
    visitors bigint NOT NULL DEFAULT 0, visit_duration bigint NOT NULL DEFAULT 0,
    exits bigint NOT NULL DEFAULT 0, bounces bigint NOT NULL DEFAULT 0,
    pageviews bigint NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS imported_exit_pages_site_date ON imported_exit_pages (site_id, date, import_id);

CREATE TABLE IF NOT EXISTS imported_custom_events (
    site_id bigint NOT NULL, import_id bigint NOT NULL, date date NOT NULL,
    name text NOT NULL DEFAULT '', link_url text NOT NULL DEFAULT '', path text NOT NULL DEFAULT '',
    visitors bigint NOT NULL DEFAULT 0, events bigint NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS imported_custom_events_site_date ON imported_custom_events (site_id, date, import_id);

CREATE TABLE IF NOT EXISTS imported_locations (
    site_id bigint NOT NULL, import_id bigint NOT NULL, date date NOT NULL,
    country text NOT NULL DEFAULT '', region text NOT NULL DEFAULT '', city bigint NOT NULL DEFAULT 0,
    visitors bigint NOT NULL DEFAULT 0, visits bigint NOT NULL DEFAULT 0,
    visit_duration bigint NOT NULL DEFAULT 0, bounces bigint NOT NULL DEFAULT 0,
    pageviews bigint NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS imported_locations_site_date ON imported_locations (site_id, date, import_id);

CREATE TABLE IF NOT EXISTS imported_devices (
    site_id bigint NOT NULL, import_id bigint NOT NULL, date date NOT NULL,
    device text NOT NULL DEFAULT '',
    visitors bigint NOT NULL DEFAULT 0, visits bigint NOT NULL DEFAULT 0,
    visit_duration bigint NOT NULL DEFAULT 0, bounces bigint NOT NULL DEFAULT 0,
    pageviews bigint NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS imported_devices_site_date ON imported_devices (site_id, date, import_id);

CREATE TABLE IF NOT EXISTS imported_browsers (
    site_id bigint NOT NULL, import_id bigint NOT NULL, date date NOT NULL,
    browser text NOT NULL DEFAULT '', browser_version text NOT NULL DEFAULT '',
    visitors bigint NOT NULL DEFAULT 0, visits bigint NOT NULL DEFAULT 0,
    visit_duration bigint NOT NULL DEFAULT 0, bounces bigint NOT NULL DEFAULT 0,
    pageviews bigint NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS imported_browsers_site_date ON imported_browsers (site_id, date, import_id);

CREATE TABLE IF NOT EXISTS imported_operating_systems (
    site_id bigint NOT NULL, import_id bigint NOT NULL, date date NOT NULL,
    operating_system text NOT NULL DEFAULT '', operating_system_version text NOT NULL DEFAULT '',
    visitors bigint NOT NULL DEFAULT 0, visits bigint NOT NULL DEFAULT 0,
    visit_duration bigint NOT NULL DEFAULT 0, bounces bigint NOT NULL DEFAULT 0,
    pageviews bigint NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS imported_operating_systems_site_date ON imported_operating_systems (site_id, date, import_id);
