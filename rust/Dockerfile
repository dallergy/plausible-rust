# plausible-rs: static binary on an empty base image.
# Build from the repository root (the binary embeds files from ../priv):
#   docker build -f rust/Dockerfile -t plausible-rs .

FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY priv/ref_inspector/referers.yml priv/ref_inspector/referers.yml
COPY priv/custom_sources.json priv/custom_sources.json
COPY rust rust
WORKDIR /src/rust
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/rust/target \
    cargo build --release --locked && cp target/release/plausible-rs /plausible-rs

FROM scratch
COPY --from=build /plausible-rs /plausible-rs
USER 65534:65534
ENV PORT=8000 LISTEN_IP=0.0.0.0
EXPOSE 8000
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 CMD ["/plausible-rs", "healthcheck"]
ENTRYPOINT ["/plausible-rs"]
CMD ["serve"]
