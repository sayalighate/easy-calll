# Build from source. Produces a static binary in an empty image (~5 MB).
# Needs about 2 GB of RAM to compile; on small servers use the prebuilt
# binary instead (see docs/SELF_HOSTING.md).
FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src src
COPY web web
RUN cargo build --release --locked && cp target/release/easy-call /easy-call

FROM scratch
COPY --from=build /easy-call /easy-call
USER 65534:65534
ENV BIND=0.0.0.0:8080
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --retries=3 CMD ["/easy-call", "healthcheck"]
ENTRYPOINT ["/easy-call"]