#!/bin/sh
# Runs inside the build container: the command-line tool and the headless service for 64-bit ARM
# (Raspberry Pi).
set -eu
apt-get update -qq && apt-get install -y -qq gcc-aarch64-linux-gnu libc6-dev-arm64-cross >/dev/null
rustup target add aarch64-unknown-linux-gnu
cd /src
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
  cargo build --release -p lectoscan-cli -p lectoscan-service --target aarch64-unknown-linux-gnu --target-dir /src/target-arm
mkdir -p /src/dist
cp target-arm/aarch64-unknown-linux-gnu/release/lectoscan /src/dist/lectoscan-arm64
cp target-arm/aarch64-unknown-linux-gnu/release/lectoscan-service /src/dist/lectoscan-service-arm64
ls -la /src/dist/lectoscan-arm64 /src/dist/lectoscan-service-arm64
