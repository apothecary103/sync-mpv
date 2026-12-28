# Builds a small image with only sync-mpv-server.
#
#     docker build -t sync-mpv-server .
#     docker run -p 8999:8999 sync-mpv-server
#
# See docs/self-hosting.md for the options.

FROM rust:1.100.1-slim-trixie AS build
WORKDIR /source
COPY Cargo.toml Cargo.lock ./
COPY crates crates
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/source/target \
    cargo build --release --locked --package sync-mpv-server \
    && cp target/release/sync-mpv-server /sync-mpv-server

FROM gcr.io/distroless/cc-debian13:nonroot
COPY --from=build /sync-mpv-server /usr/local/bin/sync-mpv-server
EXPOSE 8999
ENTRYPOINT ["/usr/local/bin/sync-mpv-server"]
