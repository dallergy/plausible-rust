# Porting notes

Upstream reference: plausible/analytics at `602db3a` (the `master` branch of this repo).
Method: characterise upstream behaviour, port it, then prove parity with a differential
harness that replays the same requests against upstream and this server.

## Item correspondence

| Upstream (Elixir) | Rust |
| --- | --- |
| `Plausible.Ingestion.Request` | `pl-ingest/src/request.rs` |
| `Plausible.Ingestion.Event` (pipeline) | `pl-ingest/src/pipeline.rs` |
| `Plausible.Ingestion.Source` | `pl-ingest/src/source.rs` |
| `Plausible.Session.CacheStore` | `pl-ingest/src/sessions.rs` |
| `generate_user_id/4`, `Plausible.Session.Salts` | `pl-ingest/src/user_id.rs`, `pl-db::rotate_and_fetch_salts` |
| `Ingestion.WriteBuffer`, `Session.WriteBuffer` | `pl-db/src/writer.rs` |
| `ClickhouseEventV2.merge_session/2` | `pipeline::merge_session` |
| `Stats.Legacy.LegacyQueryBuilder` (periods) | `pl-stats/src/period.rs` |
| `Stats.SQL.Expression` (dimension labels) | `pl-stats::query::blank_label` |
| `ExternalStatsController` | `plausible-server/src/api.rs` |
| `Stats.TableDecider`, `SQL.QueryBuilder`, `SQL.Expression`, `SQL.WhereBuilder`, `SQL.SpecialMetrics`, `SQL.GoalMatching`, `Legacy.Breakdown` | `pl-stats/src/sql.rs` |
| `Stats.Compare`, `Stats.Comparisons` (previous_period) | `pl-stats::sql::{change, previous_period}` |
| `Filters.LegacyStatsAPIFilterParser`, `Filters.Utils.page_regex/1` | `pl-stats/src/query.rs` |
| `Plausible.Ingestion.Acquisition`, ClickHouse `acquisition_channel` function | `pl-ingest/src/channel.rs`, `pl-db/migrations/0003_acquisition_channel.sql` |
| `Plausible.Stats.Funnel` (EE upstream) | `pl-stats::sql::funnel_steps`, `sites.rs::get_funnel` |
| `Plausible.Ingestion.Geolocation`, `Plausible.Geo` | `pl-ingest/src/geo.rs`, `plausible-server/src/geoip.rs` |
| `PlausibleWeb.RemoteIP` | `plausible-server/src/remote_ip.rs` |
| `Auth.ApiKey.do_hash/1`, `AuthorizePublicAPI` | `plausible-server/src/auth.rs` |
| CE Ecto migrations (Postgres schema) | `pl-db/migrations/0001_ce_schema.sql` |
| Oban (`oban_jobs`) | `pl-db/src/jobs.rs` |
| `Plausible.Mailer`, `PlausibleWeb.Email` + templates | `pl-mail` |
| `Plausible.Auth.*`, `UserAuth`, `UserSession(s)`, `EmailVerification`, `TOTP` (+ Vault) | `plausible-server/src/accounts.rs`, `crypto.rs`, `web.rs` |
| `Plausible.Teams.*` (memberships, invitations, site transfer, TeamRolePermissions) | `plausible-server/src/teams.rs`, `access.rs` |
| Team force 2FA (`Teams.force_2fa`, `Auth.TOTP` enforcement), `AvatarController` (Gravatar proxy) | `teams.rs` force-2fa routes, `web.rs` CurrentUser 403, `accounts.rs` `/avatar/{hash}` |
| `Plausible.Google.API` Search Console (`SearchConsole.Filters`, `google_search_terms`, integrations settings) | `plausible-server/src/gsc.rs`, OAuth callback in `io_routes.rs`, `pl-core/src/countries.rs` |
| `SpecialMetrics :exit_rate`, `Comparisons` (previous_period, year_over_year, custom, match_day_of_week) | `pl-stats/src/sql.rs` `run`, `comparison_range`; dashboard params on `/api/v1/stats/aggregate` |
| `Plausible.Site`, `Goals`, `Funnels`, `Shields`, shared links, reports, plugin tokens | `plausible-server/src/sites.rs`, `pl-core::Shields` |
| `ScheduleEmailReports`, `SendEmailReport`, `TrafficChangeNotifier`, `CleanUserSessions`, `CleanInvitations` | `plausible-server/src/reports.rs` |
| `PlausibleWeb.TrackerPlug`, `PlausibleWeb.Tracker.build_script` | `plausible-server/src/static_files.rs` |
| `Plausible.Exports`, `Workers.ExportAnalytics` | `pl-io/src/export.rs`, `pl-io/src/workers.rs` |
| `Imported.CSVImporter`, `Imported.Importer`, `Imported` (clamp_dates), `Purge` (imported) | `pl-io/src/import.rs`, `pl-io/src/names.rs` |
| `Imported.GoogleAnalytics4`, `Google.GA4.*` | `pl-io/src/ga4.rs` |
| ClickHouse `imported_*` tables | `pl-db/migrations/0010_imported_tables.sql` |
| `ExternalQueryApiController`, `ApiQueryParser`, `QueryBuilder` validations, `QueryResult` (`POST /api/v2/query`, `/api/docs/query/schema.json`) | `plausible-server/src/query_v2.rs` |
| `StatsController.csv_export` (`GET /:domain/export`) | `plausible-server/src/csv_export.rs` (stored zip; CE deflates) |
| `FilterSuggestions` (`/api/stats/:domain/suggestions/*`) | `pl-stats/src/sql.rs` (`filter_suggestions`, `custom_prop_value_suggestions`) |
| `Plausible.Segments`, `Api.Internal.SegmentsController` (+ `GET /api/:domain/segments` list, `segment==id` in dashboard filters) | `plausible-server/src/segments.rs`, `query_v2::segment_filters` |
| Plugins API v1 (`PlausibleWeb.Plugins.API.*`, `Plausible.Plugins.API.*`; tokens `plausible-plugin-selfhost-…`) | `plausible-server/src/plugins_api.rs` (no OpenAPI spec/Swagger routes) |
| `Stats.Imported`, `Imported.Base` (merge with `with_imported=true`) | `pl-stats/src/sql.rs` (`import_plan`, `push_imported_part`) |

## Intended divergences

- Storage: Postgres replaces ClickHouse. Sessions are one mutable row (upsert) instead of
  VersionedCollapsingMergeTree `sign` pairs. Unknown country is `''` instead of `\0\0`.
- Unique visitors use exact `count(DISTINCT)`; ClickHouse `uniq` is approximate (under 2% off).
- UA parsing (`pl-ingest/src/ua.rs`) ports UAInspector over CE v3.2.2's own database
  (Matomo device-detector 6.3.2, compiled by `scripts/gen_ua_db.py`). All 33,387 Matomo
  fixture agents give the same bot flag, browser, browser version, OS, OS version and
  screen size as CE's `put_user_agent`. Patterns run per agent behind a literal prefilter;
  agents are cached (2,000) and new ones parsed one at a time to bound memory.
- Referrer matching in `referers.yml` walks parent domains; RefInspector has extra path rules.
- `u` must be an absolute URL (`url` crate); Elixir's `URI.parse` also accepts relative ones.
- The web app is a JSON API (`docs/app-api.md`) plus the new UI instead of Phoenix
  LiveView pages; rules, roles, tables and email wording follow CE.
- Password reset links are HMAC-signed and single use (CE: Phoenix.Token, reusable for
  30 minutes). Login sessions use a `_plausible_session` cookie holding the CE
  `user_sessions` token (CE stores it inside the signed Phoenix session cookie).
- Weekly/monthly report emails carry the same numbers as CE but a simpler HTML layout.
- Country, region and city names come from CE's own `location` data (plausible/location
  @ a89bf79, the commit v3.2.2 pins), bundled in `crates/pl-db/data/locations.tsv.gz` and
  copied into `location_names` once per version at startup (`GEONAMES_SOURCE_FILE` adds a
  bigger city list, as in CE). A city missing from that data keeps the GeoIP name seen at
  ingestion, where CE shows "N/A".
- Stats: `visitors` is exact; time_on_page uses only the engagement-based metric (no legacy
  pre-engagement fallback); `period=realtime` is the last 30 minutes with minute buckets;
  timeseries also accepts `minute`, `hour` and `week` intervals (the dashboard's).

## Not yet ported (scaffold)

- Verification agent (EE only)
- (done) City overrides, `A1` for anonymous VPN IPs, dc_ip/threat_ip drops via `x-plausible-ip-type`,
  `path` prop sync for system events: ported 2026-12-09
- Stats: revenue metrics (EE only)
- Dashboard internal API, Sites API (EE only upstream)
- Query API v2 gaps: `include.compare` (internal-only in CE v3.2.2, not in the public schema), revenue metrics; segment filters resolve site segments only (not personal ones); `query.filters` echoes the input as given
- SSO (EE only)

## Verification

- 17 unit tests (`cargo test`): request parsing and errors, referrer sources, UA, user id,
  periods, filters, COPY escaping, remote IP.
- End-to-end on Postgres 16: about 130k events ingested; aggregate, timeseries, breakdown
  (source, page, props, entry page with event filter) and realtime checked by hand.
- Stage 3 stats: a seeded site (4 visitors, goals, funnel, GeoIP test DB) checked for every
  metric, channel/goal/props/city breakdowns, goal filters with group conversion rates,
  hour/minute/week buckets, previous-period change and funnel steps.
- Differential harness against upstream: not built yet; next milestone.
