# Build environment for the Linux packages (.deb, .rpm, AppImage).
# Debian 12: an older glibc, so the result also runs on newer distributions.
FROM debian:bookworm

RUN apt-get update && apt-get install -y --no-install-recommends \
        build-essential ca-certificates curl file git pkg-config \
        libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libssl-dev libxdo-dev \
        nodejs npm rpm xdg-utils \
    && rm -rf /var/lib/apt/lists/*

ARG RUST_VERSION=1.100.0
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain ${RUST_VERSION}

WORKDIR /src
