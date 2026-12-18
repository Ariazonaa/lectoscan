#!/bin/sh
# Runs inside the build container: packages in apps/onyxscan/src-tauri/target/... and a test
# binary with the built-in test scanner.
set -eu
cd /src/apps/onyxscan
npm ci --no-audit --no-fund
npx tauri build --bundles deb,rpm,appimage
cd /src
cargo build --release -p onyxscan-desktop --features fake --target-dir /src/target-fake
cargo build --release -p onyxscan-cli -p onyxscan-service
mkdir -p /src/dist
cp target/release/bundle/deb/*.deb target/release/bundle/rpm/*.rpm target/release/bundle/appimage/*.AppImage /src/dist/
cp target-fake/release/onyxscan-app /src/dist/onyxscan-app-testscanner
cp target/release/onyxscan /src/dist/onyxscan
cp target/release/onyxscan-service /src/dist/onyxscan-service
ls -la /src/dist
