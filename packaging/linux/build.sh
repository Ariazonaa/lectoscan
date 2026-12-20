#!/bin/sh
# Runs inside the build container: packages in apps/lectoscan/src-tauri/target/... and a test
# binary with the built-in test scanner.
set -eu
cd /src/apps/lectoscan
npm ci --no-audit --no-fund
npx tauri build --bundles deb,rpm,appimage
cd /src
cargo build --release -p lectoscan-desktop --features fake --target-dir /src/target-fake
cargo build --release -p lectoscan-cli -p lectoscan-service
mkdir -p /src/dist
cp target/release/bundle/deb/*.deb target/release/bundle/rpm/*.rpm target/release/bundle/appimage/*.AppImage /src/dist/
cp target-fake/release/lectoscan-app /src/dist/lectoscan-app-testscanner
cp target/release/lectoscan /src/dist/lectoscan
cp target/release/lectoscan-service /src/dist/lectoscan-service
ls -la /src/dist
