# Oxide Analytics (binary plausible-rs): static binary on an empty base image.
# Build from the repository root:
#   docker build -t plausible-rs .

# Web UI (ui/) and the tracker scripts (tracker/ compiles to priv/tracker/js), served from /static.
FROM node:22-alpine AS web
WORKDIR /src
COPY tracker tracker
RUN mkdir -p priv/tracker/js priv/tracker/installation_support && cd tracker && npm ci --no-audit --no-fund --ignore-scripts && node compile.js
COPY ui ui
RUN cd ui && npm ci --no-audit --no-fund && npm run build
RUN mkdir -p /static && cp -r /src/priv/tracker/js /static/tracker && cp -r /src/ui/dist /static/ui

FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates crates
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked && cp target/release/plausible-rs /plausible-rs

# Default GeoIP data, as Plausible CE ships: DB-IP IP-to-Country Lite (CC BY 4.0,
# https://db-ip.com). Optional: the build continues without it. MAXMIND_LICENSE_KEY or
# IP_GEOLOCATION_DB replace it at runtime.
FROM alpine:3 AS geo
RUN mkdir -p /geo /data /tmpdir && chmod 1777 /tmpdir && \
    for m in "$(date +%Y-%m)" "$(date -d "@$(( $(date +%s) - 2678400 ))" +%Y-%m)"; do \
      wget -q -O /tmp/c.mmdb.gz "https://download.db-ip.com/free/dbip-country-lite-$m.mmdb.gz" \
        && gunzip -c /tmp/c.mmdb.gz > /geo/dbip-country.mmdb && break; \
    done; rm -f /tmp/c.mmdb.gz; ls -la /geo

FROM scratch
COPY --from=build /plausible-rs /plausible-rs
COPY --from=geo /geo /geo
COPY --from=web /static /static
COPY --from=geo --chown=65534:65534 /data /var/lib/plausible
COPY --from=geo /tmpdir /tmp
USER 65534:65534
ENV PORT=8000 LISTEN_IP=0.0.0.0 PERSISTENT_CACHE_DIR=/var/lib/plausible
EXPOSE 8000
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 CMD ["/plausible-rs", "healthcheck"]
ENTRYPOINT ["/plausible-rs"]
CMD ["serve"]
