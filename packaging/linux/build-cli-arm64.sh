#!/bin/sh
# Runs inside the build container: the command-line tool for 64-bit ARM (Raspberry Pi).
set -eu
apt-get update -qq && apt-get install -y -qq gcc-aarch64-linux-gnu libc6-dev-arm64-cross >/dev/null
rustup target add aarch64-unknown-linux-gnu
cd /src
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
  cargo build --release -p onyxscan-cli --target aarch64-unknown-linux-gnu --target-dir /src/target-arm
mkdir -p /src/dist
cp target-arm/aarch64-unknown-linux-gnu/release/onyxscan /src/dist/onyxscan-arm64
ls -la /src/dist/onyxscan-arm64
