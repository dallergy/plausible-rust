# Self-hosting plausible-rust (Rust + Postgres-only)

This fork runs Plausible Community Edition on a static Rust backend (`plausible-rs`) with
PostgreSQL as its only database. Existing databases from the Elixir Postgres-only releases
(`v3.2.2-pg.*`) upgrade in place with zero data loss. Upstream's
[configuration docs](https://github.com/plausible/community-edition/wiki/configuration)
apply, except for the `CLICKHOUSE_*` variables, which are ignored.

## Requirements

- Docker with the compose plugin, on amd64 or arm64 (e.g. a Raspberry Pi 4/5 or an ARM VPS).
- The app itself uses **~2 MB RAM at idle** and **~11 MB peak RSS** under heavy ingestion; budget
  RAM mainly for PostgreSQL (~256 MB–1 GB on a small site; the compose file defaults to a 4 GB
  server and can be scaled down via [Tuning](#tuning)).
- PostgreSQL 15–17 (17 is the tested version; Postgres 15 works via the bundled `any_value`
  aggregate migration). The compose file runs Postgres 17 for you.

## Install

```sh
git clone https://github.com/dallergy/plausible-rust plausible && cd plausible
cp .env.example .env
# fill in BASE_URL, SECRET_KEY_BASE and POSTGRES_PASSWORD (the file says how)
docker compose up -d
```

The dashboard is on `http://<server>:8000`; register the first account there. Put a reverse
proxy with TLS in front of it (Caddy, nginx, Traefik) for a public `BASE_URL`, or see upstream's
[reverse proxy guide](https://github.com/plausible/community-edition/wiki/reverse-proxy).

The app creates and migrates its database on every start, so there is no separate setup step.
This also holds outside docker compose (e.g. a container platform that only takes an image and
environment variables): the image's default command migrates before starting. Set
`SKIP_MIGRATIONS=true` if you run `db migrate` yourself. If the database user may not create
databases, create the database first; the app then only migrates it.

## Images and versions

`ghcr.io/dallergy/plausible-rust` is published for `linux/amd64` and `linux/arm64`:

| Tag | What it is |
| --- | --- |
| `latest` | the newest release (what `docker-compose.yml` uses) |
| `v3.2.2-pg.1`, ... | one release; the version follows upstream CE, `-pg.N` counts this fork's releases on top of it |
| `edge` | the current `master` branch, not a release |
| `sha-<commit>` | one exact build |

To stay on a release until you choose to move, replace `latest` with its version in
`docker-compose.yml`.

## Upgrade

```sh
docker compose exec postgres pg_dump -U plausible -Fc plausible > plausible-$(date +%F).dump   # backup first
docker compose pull
docker compose up -d
```

Migrations run when the app starts. Read the [changelog](CHANGELOG.md) before upgrading across releases.

## Moving from upstream Plausible CE (ClickHouse)

The Postgres schema of this fork is CE v3.2.2's plus the analytics tables, so your accounts,
sites, goals and settings can come along as they are. Stats live in ClickHouse upstream and
move over with CE's own CSV export and import:

1. Upgrade your CE instance to v3.2.2 if it is older.
2. In CE, for each site: *Site Settings → Imports & Exports → Export data*, and download the zip.
3. Dump CE's Postgres database:
   `docker compose exec plausible_db pg_dump -U postgres -Fc plausible_db > ce.dump`
4. Start this fork's Postgres only (`docker compose up -d postgres`) and restore the dump into it:
   `docker compose exec -T postgres pg_restore -U plausible -d plausible --no-owner --no-acl < ce.dump`
5. Start everything (`docker compose up -d`). The app adds its analytics tables on start.
6. For each site: *Site Settings → Imports & Exports → Import data → CSV*, and upload the files
   from the zip.

CSV-imported stats behave like any import in Plausible: they are kept per day and per dimension
and are combined with native stats on the dashboard. Set `SECRET_KEY_BASE` to the value CE used,
or existing sessions, 2FA secrets and integrations stop working.

## Managed Postgres (Supabase, Neon, ...) and container platforms

The Rust server uses a single shared connection pool (`min_connections = 0`, 15 s idle timeout)
plus one shared `LISTEN` connection for site updates and background jobs, so it holds only **1
connection at idle** and at most `DATABASE_POOL_SIZE + 1` under load (default 11). On small
managed poolers (e.g. 15 connections on Supabase), set:

```
DATABASE_POOL_SIZE=8
STATS_POOL_SIZE=4
```

On Supabase, use the *session pooler* (port 5432 on `*.pooler.supabase.com`, user
`postgres.<project-ref>`) with `?sslmode=require`; the transaction pooler (port 6543) breaks
migrations. Set `DATABASE_PREPARE=unnamed` if connecting through PgBouncer in transaction mode.

## Backups

All data is in one Postgres database:

```sh
docker compose exec postgres pg_dump -U plausible -Fc plausible > plausible.dump
# restore into an empty database:
docker compose exec -T postgres pg_restore -U plausible -d plausible --clean --if-exists < plausible.dump
```

## Tuning

Postgres settings are in `docker-compose.yml` and default to a 4 GB server. On other machines set
these in `.env`:

| Variable | Default | Guidance |
| --- | --- | --- |
| `PG_SHARED_BUFFERS` | `1GB` | about 25% of RAM |
| `PG_EFFECTIVE_CACHE_SIZE` | `3GB` | about 70% of RAM |
| `PG_WORK_MEM` | `32MB` | memory per sort or hash in a query |
| `PG_MAX_WORKERS` | `8` | about 2 × CPU cores |
| `PG_PARALLEL_PER_GATHER` | `4` | CPU cores used by one query |

The app has a few settings of its own (upstream's apply too):

| Variable | Default | What it does |
| --- | --- | --- |
| `DATABASE_POOL_SIZE` | `10` | max Postgres connections in the shared pool (scales down to 0 when idle) |
| `STATS_POOL_SIZE` | `4` (clamped 2–4 cores) | max concurrent dashboard queries against Postgres |
| `WORKER_THREADS` | `2–4` (CPU count) | Tokio async runtime worker threads |
| `SESSION_CACHE_SIZE` | `60000` | max active visitor sessions held in the sharded slab store (~88 B each, grows lazily from 0) |
| `INGEST_FLUSH_INTERVAL_MS` | `1500` | how often buffered events are written via streaming `COPY` |
| `INGEST_MAX_BUFFER_ROWS` | `2500` | buffered events that trigger an early `COPY` flush |
| `STATS_QUERY_TIMEOUT_MS` | `60000` | how long one dashboard query may run |
| `STATS_CACHE_LIVE_TTL_MS` | `10000` | how long a result for a range that includes today is reused |
| `STATS_CACHE_PAST_TTL_MS` | `600000` | the same, for ranges entirely in the past |
| `STATS_CACHE_STALE_TTL_MS` | `900000` | after that, how long a result over more than a day is still shown while it is recomputed in the background; `0` turns this off |
| `SKIP_MIGRATIONS` | `false` | `true` to skip automatic `createdb` / `migrate` on startup |
| `DATABASE_PREPARE` | `named` | `unnamed` when connecting through PgBouncer in transaction mode |

## What to expect

On a 4 vCPU GitHub Actions runner with a year of a mid-sized site (2 million sessions, ~11 million
events), measured head-to-head with `bench/` in CI:

| Metric | Elixir CE + Postgres (`v3.2.2-pg.1`) | Rust Rewrite (`plausible-rs`) | Improvement |
| --- | ---: | ---: | ---: |
| Idle app RAM (cgroup) | 372 MB | **2 MB** | **99.5% less (186×)** |
| Idle process `VmRSS` | 442 MB | **5 MB** (`RssAnon`: 1.0 MB) | **98.9% less (88×)** |
| Peak `VmRSS` under 32-VU ingest | 780 MB | **11 MB** | **98.6% less (71×)** |
| Post-load app RAM (cgroup, 20k active sessions) | 659 MB | **6 MB** | **99.1% less (110×)** |
| Idle Postgres RAM | 1,359 MB | **61 MB** | **95.5% less (22×)** |
| Ingestion throughput (32 VUs, 0 dropped) | 2,625 req/s | **15,201 req/s** | **5.8× faster** |
| Ingestion p95 latency | 22.1 ms | **4.7 ms** | **4.7× lower** |
| App CPU per event | 1,163 µs | **68 µs** | **17.1× less** |
| 30-day dashboard (cold / warm, all 14 panels) | 2,185 ms / 2,049 ms | **949 ms / 32 ms** | **2.3× / 64× faster** |
| 12-month dashboard (cold / warm, all 14 panels) | 15,082 ms* (500 timeout) | **19,774 ms / 29 ms** (0 errors) | **0 timeouts / 520× faster warm** |
| Container image size | 160 MB | **24 MB** | **6.7× smaller** |

Smaller sites are proportionally faster.
