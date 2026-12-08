-- Plausible Rust: Postgres-only schema.
-- Config tables use IF NOT EXISTS so an existing Plausible CE database can be adopted:
-- CE already has `sites`, `salts` and `api_keys` with these columns (plus more).

CREATE TABLE IF NOT EXISTS sites (
    id          bigserial PRIMARY KEY,
    domain      text NOT NULL UNIQUE,
    timezone    text NOT NULL DEFAULT 'Etc/UTC',
    inserted_at timestamp NOT NULL DEFAULT now(),
    updated_at  timestamp NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS salts (
    id          bigserial PRIMARY KEY,
    salt        bytea NOT NULL,
    inserted_at timestamp NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS api_keys (
    id          bigserial PRIMARY KEY,
    name        text NOT NULL,
    key_prefix  text NOT NULL,
    key_hash    text NOT NULL UNIQUE,
    inserted_at timestamp NOT NULL DEFAULT now(),
    updated_at  timestamp NOT NULL DEFAULT now()
);

-- Raw events, monthly range partitions on `timestamp` (UTC, naive like upstream).
CREATE TABLE events (
    site_id                  bigint   NOT NULL,
    timestamp                timestamp NOT NULL,
    name                     text     NOT NULL,
    hostname                 text     NOT NULL,
    pathname                 text     NOT NULL,
    user_id                  bigint   NOT NULL,
    session_id               bigint   NOT NULL,
    referrer                 text     NOT NULL DEFAULT '',
    referrer_source          text     NOT NULL DEFAULT '',
    click_id_param           text     NOT NULL DEFAULT '',
    utm_medium               text     NOT NULL DEFAULT '',
    utm_source               text     NOT NULL DEFAULT '',
    utm_campaign             text     NOT NULL DEFAULT '',
    utm_content              text     NOT NULL DEFAULT '',
    utm_term                 text     NOT NULL DEFAULT '',
    country_code             text     NOT NULL DEFAULT '', -- '' = unknown (ClickHouse used \0\0)
    subdivision1_code        text     NOT NULL DEFAULT '',
    subdivision2_code        text     NOT NULL DEFAULT '',
    city_geoname_id          integer  NOT NULL DEFAULT 0,
    screen_size              text     NOT NULL DEFAULT '',
    operating_system         text     NOT NULL DEFAULT '',
    operating_system_version text     NOT NULL DEFAULT '',
    browser                  text     NOT NULL DEFAULT '',
    browser_version          text     NOT NULL DEFAULT '',
    meta_keys                text[]   NOT NULL DEFAULT '{}',
    meta_values              text[]   NOT NULL DEFAULT '{}',
    scroll_depth             smallint NOT NULL DEFAULT 255,
    engagement_time          bigint   NOT NULL DEFAULT 0
) PARTITION BY RANGE (timestamp);

CREATE INDEX events_site_ts ON events (site_id, timestamp);
CREATE INDEX events_ts_brin ON events USING brin (timestamp);

-- One mutable row per session, monthly partitions on `start`.
-- Replaces ClickHouse's VersionedCollapsingMergeTree (`sign` column) with an upsert.
CREATE TABLE sessions (
    site_id                  bigint   NOT NULL,
    session_id               bigint   NOT NULL,
    user_id                  bigint   NOT NULL,
    hostname                 text     NOT NULL,
    start                    timestamp NOT NULL,
    timestamp                timestamp NOT NULL,
    duration                 integer  NOT NULL DEFAULT 0,
    is_bounce                boolean  NOT NULL DEFAULT true,
    entry_page               text     NOT NULL DEFAULT '',
    exit_page                text     NOT NULL DEFAULT '',
    exit_page_hostname       text     NOT NULL DEFAULT '',
    pageviews                integer  NOT NULL DEFAULT 0,
    events                   integer  NOT NULL DEFAULT 0,
    entry_meta_keys          text[]   NOT NULL DEFAULT '{}',
    entry_meta_values        text[]   NOT NULL DEFAULT '{}',
    referrer                 text     NOT NULL DEFAULT '',
    referrer_source          text     NOT NULL DEFAULT '',
    click_id_param           text     NOT NULL DEFAULT '',
    utm_medium               text     NOT NULL DEFAULT '',
    utm_source               text     NOT NULL DEFAULT '',
    utm_campaign             text     NOT NULL DEFAULT '',
    utm_content              text     NOT NULL DEFAULT '',
    utm_term                 text     NOT NULL DEFAULT '',
    country_code             text     NOT NULL DEFAULT '', -- '' = unknown (ClickHouse used \0\0)
    subdivision1_code        text     NOT NULL DEFAULT '',
    subdivision2_code        text     NOT NULL DEFAULT '',
    city_geoname_id          integer  NOT NULL DEFAULT 0,
    screen_size              text     NOT NULL DEFAULT '',
    operating_system         text     NOT NULL DEFAULT '',
    operating_system_version text     NOT NULL DEFAULT '',
    browser                  text     NOT NULL DEFAULT '',
    browser_version          text     NOT NULL DEFAULT '',
    PRIMARY KEY (site_id, session_id, start)
) PARTITION BY RANGE (start);

CREATE INDEX sessions_site_start ON sessions (site_id, start);

-- Creates monthly partitions for both tables from `from_month` through `months_ahead` months
-- after the current month. Idempotent.
CREATE OR REPLACE FUNCTION pl_ensure_partitions(from_month date, months_ahead int)
RETURNS void LANGUAGE plpgsql AS $$
DECLARE
    m date := date_trunc('month', from_month)::date;
    last date := (date_trunc('month', now()) + make_interval(months => months_ahead))::date;
    tbl text;
BEGIN
    WHILE m <= last LOOP
        FOREACH tbl IN ARRAY ARRAY['events', 'sessions'] LOOP
            EXECUTE format(
                'CREATE TABLE IF NOT EXISTS %I PARTITION OF %I FOR VALUES FROM (%L) TO (%L)',
                tbl || '_' || to_char(m, 'YYYY_MM'), tbl, m, (m + interval '1 month')::date);
        END LOOP;
        m := (m + interval '1 month')::date;
    END LOOP;
END $$;

SELECT pl_ensure_partitions((now() - interval '1 month')::date, 2);
