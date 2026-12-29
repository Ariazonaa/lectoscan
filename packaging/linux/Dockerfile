# Build environment for the Linux packages (.deb, .rpm, AppImage).
# The oldest Ubuntu that is still supported: the AppImage takes some libraries (glibc, HarfBuzz)
# from the system, which must not be older than here.
FROM ubuntu:22.04

RUN apt-get update && apt-get install -y --no-install-recommends \
        build-essential ca-certificates curl file git pkg-config xz-utils \
        libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libssl-dev libxdo-dev \
        rpm xdg-utils \
    && rm -rf /var/lib/apt/lists/*

# Ubuntu's own Node is too old for the Tauri CLI
ARG NODE_VERSION=22.20.0
RUN curl -sSf https://nodejs.org/dist/v${NODE_VERSION}/node-v${NODE_VERSION}-linux-x64.tar.xz \
    | tar xJ --strip-components=1 -C /usr/local

ARG RUST_VERSION=1.100.0
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain ${RUST_VERSION}

WORKDIR /src
