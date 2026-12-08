# Deploy plausible-rs on bunny.net

Two ways to run it on bunny.net. Both use the same image, `ghcr.io/dallergy/plausible-rust`,
which GitHub Actions builds on every push to `master`.

- **A. Magic Containers (recommended):** bunny.net runs the app and Postgres for you, with a
  CDN endpoint in front. Deploys are automatic from GitHub.
- **B. Your own server + Bunny CDN:** run `docker compose` on any VPS and put a Bunny pull
  zone in front of it.

## Before you start: secrets

Generate three values and keep them somewhere safe:

```sh
openssl rand -base64 48   # PLAUSIBLE_SECRET_KEY_BASE (64+ chars; reuse your CE value to keep API keys)
openssl rand -hex 24      # PLAUSIBLE_POSTGRES_PASSWORD
openssl rand -hex 32      # PLAUSIBLE_ADMIN_API_KEY (your Stats API Bearer token)
```

Your bunny.net API key is under **Account settings > API** in the bunny.net dashboard. It
must be the main account key; sub-user keys are not supported for Magic Containers.

## A. Magic Containers, deployed by GitHub Actions

1. **Make the image public.** After the first workflow run, open
   `https://github.com/users/dallergy/packages/container/plausible-rust/settings`, scroll to
   **Danger Zone > Change visibility**, choose **Public**. (Public GitHub images need no
   registry setup on bunny.net.)
2. **Add repository secrets** in GitHub: **Settings > Secrets and variables > Actions >
   New repository secret**:
   - `BUNNYNET_API_KEY`
   - `PLAUSIBLE_SECRET_KEY_BASE`
   - `PLAUSIBLE_POSTGRES_PASSWORD`
   - `PLAUSIBLE_ADMIN_API_KEY`
   - `MAXMIND_LICENSE_KEY` (optional, for city-level geolocation; free at maxmind.com)
3. **Add repository variables** on the **Variables** tab:
   - `PLAUSIBLE_SITES`, for example `example.com:Asia/Kolkata,blog.example.com:Asia/Kolkata`
   - `PLAUSIBLE_BASE_URL`, for example `https://stats.example.com`
   - `MAXMIND_EDITION` (optional, default `GeoLite2-City`)
4. **Run the workflow:** **Actions > plausible-rs image and Bunny deploy > Run workflow**.
   The first run creates an app named `plausible-rs` with:
   - container `postgres` (`postgres:17-alpine`, tuned for small memory) on a 10 GB volume,
   - container `plausible` (this image) talking to it over `127.0.0.1`,
   - a CDN endpoint on port 8000 with SSL,
   - one instance in one region (first of India, Singapore, Germany that bunny.net offers;
     set `BUNNY_REGION` in the workflow to choose).
   Later pushes to `master` only roll the `plausible` container to the new image. To change
   environment variables after the first deploy, edit them in the dashboard under
   **Magic Containers > plausible-rs > Containers > plausible**.
5. **Find your URL:** **Magic Containers > plausible-rs > Endpoints** shows the CDN hostname
   (`*.b-cdn.net`). Add your own domain on the linked pull zone under **Hostnames**, then
   enable **Force SSL**.

Keep it to **one instance in one region**. Volumes are not replicated: a second instance or
region gets its own empty database.

### Backups

Magic Containers volumes have no automatic backups. Run a nightly dump to object storage.
One way (not yet tested end to end) is the bunny CLI console:

```sh
bunny apps console --id <app-id> -- pg_dump -U plausible plausible | gzip > plausible-$(date +%F).sql.gz
```

## B. Your own server with Bunny CDN in front

1. On the server: `git clone https://github.com/dallergy/plausible-rust && cd plausible-rust/rust`,
   `cp .env.example .env`, fill it in, set `TRUST_CDN_COUNTRY_HEADER=true`, then
   `docker compose up -d`.
2. In bunny.net: **CDN > Add Pull Zone**, origin URL `http://<server-ip>:8000`.
3. Add your hostname (for example `stats.example.com`) under **Hostnames**, point a CNAME at
   the pull zone, and enable **Force SSL**.
4. Lock the origin so only bunny.net reaches it: firewall port 8000 to bunny.net's edge IPs,
   or bind `HTTP_PORT=127.0.0.1:8000` behind your own reverse proxy.

## Caching rules (both options)

The default pull zone caches by `Cache-Control`, and plausible-rs sends none on API
responses, so they are not cached. Add these **Edge Rules** to be explicit:

- **Bypass cache** when the URL matches `*/api/*`.
- When the tracker script is served (coming soon from `/js/*`), cache it for 1 hour.

## Geolocation

Same variables as Plausible CE. With `MAXMIND_LICENSE_KEY` the server downloads
`MAXMIND_EDITION` (default `GeoLite2-City`) on start and refreshes it weekly. Without a key it
uses the DB-IP country database bundled in the image. `IP_GEOLOCATION_DB` points at your own
`.mmdb` or `.mmdb.gz`. On Magic Containers the download lands in `/tmp` and is fetched again
after a restart, which stays well within MaxMind's daily download limit.

## Visitor IP and country

bunny.net sends the visitor IP in `X-Forwarded-For` and `X-Real-IP`, and the country in
`CDN-RequestCountryCode`. plausible-rs reads `X-Forwarded-For` and looks it up in the GeoIP
database. With `TRUST_CDN_COUNTRY_HEADER=true`, bunny.net's country header fills in when the
database has no answer. Only enable it when every request comes through bunny.net.

## Check it works

```sh
curl https://<your-host>/api/system/health/ready
curl -X POST https://<your-host>/api/event -H 'Content-Type: application/json' \
  -d '{"n":"pageview","u":"https://example.com/","d":"example.com"}'
curl -H "Authorization: Bearer $PLAUSIBLE_ADMIN_API_KEY" \
  "https://<your-host>/api/v1/stats/aggregate?site_id=example.com&period=day"
```

Sources: [Magic Containers deploy](https://bunny.net/docs/magic-containers/deploy),
[PostgreSQL on Magic Containers](https://bunny.net/docs/magic-containers/guides/postgresql),
[Persistent volumes](https://bunny.net/docs/magic-containers/persistent-volumes),
[Deploy with GitHub Actions](https://bunny.net/docs/magic-containers/deploy-with-github-actions),
[Request headers sent to your origin](https://bunny.net/docs/cdn/request-headers-to-origin).
