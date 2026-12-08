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
| `Plausible.Ingestion.Geolocation`, `Plausible.Geo` | `pl-ingest/src/geo.rs`, `plausible-server/src/geoip.rs` |
| `PlausibleWeb.RemoteIP` | `plausible-server/src/remote_ip.rs` |
| `Auth.ApiKey.do_hash/1` | `plausible-server/src/auth.rs` |
| `Plausible.Exports`, `Workers.ExportAnalytics` | `pl-io/src/export.rs`, `pl-io/src/workers.rs` |
| `Imported.CSVImporter`, `Imported.Importer`, `Imported` (clamp_dates), `Purge` (imported) | `pl-io/src/import.rs`, `pl-io/src/names.rs` |
| `Imported.GoogleAnalytics4`, `Google.GA4.*` | `pl-io/src/ga4.rs` |
| ClickHouse `imported_*` tables | `pl-db/migrations/0010_imported_tables.sql` |

## Intended divergences

- Storage: Postgres replaces ClickHouse. Sessions are one mutable row (upsert) instead of
  VersionedCollapsingMergeTree `sign` pairs. Unknown country is `''` instead of `\0\0`.
- Unique visitors use exact `count(DISTINCT)`; ClickHouse `uniq` is approximate (under 2% off).
- UA parsing uses `woothee` instead of UAInspector (Matomo device detector). Browser and OS
  names are mapped to upstream spellings for common agents; rare agents will differ.
- Referrer matching in `referers.yml` walks parent domains; RefInspector has extra path rules.
- `u` must be an absolute URL (`url` crate); Elixir's `URI.parse` also accepts relative ones.

## Not yet ported (scaffold)

- Shields (IP/country/page/hostname), datacenter and threat IP lists, verification agent
- City overrides (`Plausible.Ingestion.CityOverrides`), `A1` for anonymous VPN IPs,
  acquisition channel, `path` prop sync for system events
- API keys are not scoped to an owner: any valid key reads any site (no accounts yet)
- Stats metrics: time_on_page, scroll_depth, conversion_rate, exit_rate, percentage;
  session metrics in event-level breakdowns; comparisons; imported data merge
- Query API v2, dashboard internal API, Sites API, accounts, UI, reports, import/export HTTP routes (library done: see docs/import-export.md)

## Verification

- 17 unit tests (`cargo test`): request parsing and errors, referrer sources, UA, user id,
  periods, filters, COPY escaping, remote IP.
- End-to-end on Postgres 16: about 130k events ingested; aggregate, timeseries, breakdown
  (source, page, props, entry page with event filter) and realtime checked by hand.
- Differential harness against upstream: not built yet; next milestone.
