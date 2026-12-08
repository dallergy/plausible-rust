# plausible-rs

A Rust rewrite of Plausible Community Edition that runs on Postgres only (no ClickHouse)
and targets under 50 MB of server RAM. Architecture, schema, memory budget and the
feature parity checklist live in the design doc; `PORTING.md` tracks what is ported.

## Status

Early scaffold. Working today:

- `POST /api/event` (tracker-compatible request/response, validation errors, `x-plausible-dropped`)
- Sessions (30-minute idle), daily salts, SipHash user ids identical to upstream
- Referrer source from upstream's own `referers.yml` and `custom_sources.json`
- Stats API v1: `aggregate`, `timeseries`, `breakdown`, `realtime/visitors`
- Geolocation (country, region, city) from MaxMind or DB-IP, configured like Plausible CE
- Monthly partitioned `events` and `sessions` tables, batched `COPY` writer
- `/api/health`, `/api/system/health/live`, `/api/system/health/ready`

## Deploy with Docker

```sh
cd rust
cp .env.example .env      # fill in POSTGRES_PASSWORD, SECRET_KEY_BASE, SITES, ADMIN_API_KEY
docker compose up -d      # plausible-rs + Postgres 17 + Redis, on port 8000
```

Measured in compose (2026-12-08): plausible-rs 13 MB, Postgres 34 MB, Redis 4 MB.
The image is 6.6 MB (static binary on `scratch`). For bunny.net (Magic Containers or a
pull zone in front of your own server) see [docs/deploy-bunny.md](docs/deploy-bunny.md).

## Run from source

```sh
export DATABASE_URL=postgres://postgres:postgres@localhost:5432/plausible
export SECRET_KEY_BASE=$(openssl rand -base64 48)   # reuse your CE value to keep API keys valid
cargo build --release
./target/release/plausible-rs create-site example.com Europe/Berlin
./target/release/plausible-rs create-api-key my-key      # prints the key once
./target/release/plausible-rs                            # serves on :8000
```

Env: `DATABASE_URL`, `SECRET_KEY_BASE`, `PORT` (8000), `LISTEN_IP` (0.0.0.0),
`DATABASE_POOL_SIZE` (8), `WORKER_THREADS` (2), `SESSION_CACHE_SIZE` (60000),
`SITES` (`domain[:timezone],...`, created on start), `ADMIN_API_KEY` (Stats API key, 32+ chars), `ADMIN_EMAIL` (owner of those sites and that key),
`TRUST_CDN_COUNTRY_HEADER` (record country from bunny.net / Cloudflare headers), and the
Plausible CE names `BASE_URL`, `MAXMIND_LICENSE_KEY`, `MAXMIND_EDITION`, `IP_GEOLOCATION_DB`,
`PERSISTENT_CACHE_DIR`. Other CE variables (mailer, Google, registration, TOTP) are accepted
and logged as not supported yet.

The Docker image includes the [DB-IP](https://db-ip.com) IP-to-Country Lite database,
licensed under CC BY 4.0.

## Measured memory (release build, Linux x86_64, 2026-12-08)

| Scenario | RSS |
| --- | --- |
| Idle after start | 16 MB |
| 100 events/s for 30 s | 28 MB |
| 40,000-event burst at about 4,100 events/s, 8 clients | 43 MB peak |

Postgres is a separate process and not included. Binary size: 4.4 MB.

## Layout

```
crates/pl-core          domain types
crates/pl-db            pool, migrations, partitions, salts, batched writer
crates/pl-ingest        /api/event parsing, UA, referrer source, user id, sessions
crates/pl-stats         period resolution, filters, SQL for Stats API v1
crates/plausible-server binary: config, routes, auth, background jobs
```

Licence: AGPL-3.0, same as upstream.
