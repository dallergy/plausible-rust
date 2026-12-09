<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/logo-dark.svg">
    <img src="assets/brand/logo.svg" alt="Oxide Analytics" height="48">
  </picture>
</p>

<p align="center">
  <b>Privacy-friendly web analytics in a single Rust binary, on Postgres alone.</b><br>
  A Rust rewrite of <a href="https://github.com/plausible/analytics">Plausible Community Edition</a>: no ClickHouse, under 50 MB of RAM in normal use.
</p>

<p align="center">
  <img src="docs/screenshots/dashboard.png" alt="Oxide Analytics dashboard" width="900">
</p>

---

Oxide Analytics reimplements Plausible CE's server, Postgres schema, tracker protocol, APIs
and import/export formats in Rust, and stores all analytics data in Postgres instead of
ClickHouse. The existing Plausible tracker script works unchanged, a Plausible CE Postgres
database is adopted in place, and CSV exports move between the two in both directions.

> Oxide Analytics is an independent project. It is not affiliated with or endorsed by
> Plausible Insights OÜ. "Plausible" is their trademark and is used here only to describe
> where this code comes from and what it is compatible with.

## Why

Plausible CE needs three services: the Elixir app, ClickHouse and Postgres. On a small host
that comes to more than 700 MB of RAM before a single visitor arrives, and ClickHouse is one
more database to back up, upgrade and monitor.

Oxide Analytics is one static binary next to one Postgres database.

| | Plausible CE (Elixir + ClickHouse) | Oxide Analytics |
| --- | --- | --- |
| Services | App, ClickHouse, Postgres | App, Postgres |
| App RAM at idle | over 700 MB (app + ClickHouse) | **about 20 MB** |
| App RAM at 100 events/s | | **31 MB** |
| Analytics storage | ClickHouse | Postgres (monthly partitions) |
| Runtime image | Erlang VM release | 10 MB static binary on `scratch` |

### Memory, measured

Measured on 2026-12-09 from the Docker image built from this repository, on Linux x86_64
with Postgres 16, reading the server's resident memory (`VmRSS`/`VmHWM`). Postgres is a
separate process and is not included.

| Scenario | Resident memory |
| --- | --- |
| Idle after start | 20 MB |
| 100 pageviews/s for 60 s from about 3,000 visitors | 31 MB peak |
| 40,000 pageviews from 40,000 different visitors in 10 s, then 800 Stats API queries | 75 MB peak |
| The same burst with `SESSION_CACHE_SIZE=5000` | 52 MB peak |

Most memory under load is the session cache: one entry per visitor active in the last 30
minutes, as in CE. A site with tens of thousands of concurrent visitors can cap it with
`SESSION_CACHE_SIZE` (default 60,000); visitors beyond the cap start a new session.

The reference stack (`docker-compose.yml`) gives the app a 64 MB limit and Postgres 256 MB.

## Screenshots

<table>
  <tr>
    <td><img src="docs/screenshots/dashboard-dark.png" alt="Dashboard in dark mode"></td>
    <td><img src="docs/screenshots/sites.png" alt="Sites list"></td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/settings.png" alt="Imports and exports settings"></td>
    <td><img src="docs/screenshots/login-dark.png" alt="Sign in"></td>
  </tr>
</table>

<p align="center"><img src="docs/screenshots/mobile.png" alt="Dashboard on a phone" width="260"></p>

## Features

Feature parity target: Plausible CE v3.2.2. [PORTING.md](PORTING.md) maps every upstream
module to its Rust counterpart and lists the intended differences.

- **Tracking**: `POST /api/event` with CE's request and response format, sessions, daily salts
  and the same SipHash visitor ids, referrer sources and acquisition channels from CE's own
  data files, GeoIP (MaxMind or DB-IP), shields, city overrides, tracker scripts served per site.
- **Dashboard**: CE's reports, filters and segments, goals, funnels, custom properties,
  comparisons (previous period, year over year, custom), realtime, shared links,
  Google Search Console terms, CSV export. Light and dark themes, phone layout.
- **APIs**: Stats API v1, Query API v2 (`POST /api/v2/query`), Plugins API.
- **Import and export**: CSV export in CE's exact format, CSV and zip import, Google
  Analytics 4 import, imported data merged into stats like CE. Round-trip tested against
  CE's own fixture data.
- **Accounts and teams**: registration, email verification, 2FA (TOTP, CE-compatible vault),
  password reset, teams and roles, invitations, site transfers, forced 2FA, API keys,
  email reports and traffic spike alerts.
- **Postgres only**: CE's Postgres schema unchanged, plus partitioned `events` and
  `sessions` tables. No ClickHouse, and Redis is not required.

## Quick start

```sh
git clone https://github.com/dallergy/plausible-rust && cd plausible-rust
cp .env.example .env        # set POSTGRES_PASSWORD, SECRET_KEY_BASE, BASE_URL
docker compose up -d        # app + Postgres 17 on port 8000
```

Open `BASE_URL`, register the first account, add a site and paste the snippet it shows.

The compose file pulls `ghcr.io/dallergy/plausible-rust:latest`, a multi-arch image
(amd64 and arm64, so it runs on a Raspberry Pi or other ARM home server) rebuilt on every
push to `master`. Data lives in the `db-data` volume. To update:

```sh
docker compose pull && docker compose up -d
```

Put a reverse proxy (Caddy, nginx, Traefik) in front for HTTPS and set `BASE_URL` to the
public URL.

### Moving from Plausible CE

1. Point `DATABASE_URL` at your CE Postgres database and reuse your CE `SECRET_KEY_BASE`
   (and `TOTP_VAULT_KEY`). Users, sites, goals, API keys and settings are used as they are.
2. Copy the analytics data out of ClickHouse once:
   ```sh
   CLICKHOUSE_DATABASE_URL=http://… DATABASE_URL=postgres://… \
     cargo run --release --bin plausible-io -- migrate-clickhouse
   ```
3. Shut down ClickHouse and the Elixir app.

Or start fresh and import a CE CSV export from *Site settings → Imports & exports*.

## Configuration

Oxide Analytics reads Plausible CE's environment variable names, so an existing CE `.env`
mostly works as is: `BASE_URL`, `SECRET_KEY_BASE`, `TOTP_VAULT_KEY`, `DATABASE_URL`,
`DISABLE_REGISTRATION`, `ENABLE_EMAIL_VERIFICATION`, `MAXMIND_LICENSE_KEY`,
`MAXMIND_EDITION`, `IP_GEOLOCATION_DB`, `GOOGLE_CLIENT_ID`, `GOOGLE_CLIENT_SECRET`,
`MAILER_*` and `SMTP_*`. `CLICKHOUSE_DATABASE_URL` is only read by the one-time migration.

Additional settings: `PORT` (8000), `LISTEN_IP`, `DATABASE_POOL_SIZE` (8), `WORKER_THREADS`
(2), `SESSION_CACHE_SIZE` (60000), `SITES` and `ADMIN_API_KEY` / `ADMIN_EMAIL` to create
sites and a Stats API key on start, and `TRUST_CDN_COUNTRY_HEADER` behind a CDN such as
Cloudflare or bunny.net. See [.env.example](.env.example).

## Development

```sh
cargo test                          # Rust tests
PL_TEST_DATABASE_URL=postgres://… cargo test -p pl-io --test golden   # import/export round trip
cd ui && npm ci && npm run dev:mock # UI against a fake API (password: password1234)
docker build -t oxide-analytics .   # full image: UI, tracker, server
```

```
crates/pl-core           domain types
crates/pl-db             pool, migrations (CE schema + events/sessions), jobs, batched writer
crates/pl-ingest         event parsing, sessions, sources, channels, GeoIP; data/ vendored from CE
crates/pl-stats          query engine for the dashboard, Stats API v1 and Query API v2
crates/pl-io             CSV import/export, GA4 import, ClickHouse → Postgres migration
crates/pl-mail           email delivery and templates
crates/plausible-server  the binary: HTTP routes, auth, teams, background jobs
ui/                      web app (Preact, TypeScript, Vite)
tracker/                 Plausible's tracker script (MIT), compiled into the image
fixtures/                CE test fixtures used by the Rust tests
```

## Licence

**AGPL-3.0**, the same licence as Plausible CE. See [LICENSE.md](LICENSE.md).

This project was asked to be MIT-licensed if the terms allow it. They do not: Oxide
Analytics is a port of Plausible CE's AGPL-3.0 code. It follows CE's module structure,
reuses its database schema, behaviour, email wording and data files, and vendors CE test
fixtures. That makes it a derivative work, and the AGPL requires derivatives to stay under
the AGPL. Only the copyright holders could relicense it. In practice this means anyone who
runs a modified version as a network service must offer its source to users.

The tracker in `tracker/` keeps its own MIT licence from upstream. The Docker image includes
the [DB-IP](https://db-ip.com) IP-to-Country Lite database under CC BY 4.0.

## Acknowledgements

Built on the design and code of [Plausible Analytics](https://plausible.io) by Uku Täht,
Marko Saric and contributors. If you want hosted analytics with support, use their service.
