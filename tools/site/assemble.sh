#!/usr/bin/env bash
# Puts the website together in one folder (default _site/): site/ as it is, plus the README
# screenshots, the demo animation (docs/media), the app icon and the logo (docs/brand), which
# live elsewhere in the repository and are not copied by hand.
# Used by .github/workflows/pages.yml and for looking at the site locally.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
out="${1:-$root/_site}"

rm -rf "$out"
mkdir -p "$out/screenshots" "$out/media"
cp -R "$root/site/." "$out/"
# Preview PNGs are rendered manually from site/og/*.svg and placed alongside the
# sources in site/og/ before publishing. The copy above includes both formats.
rm -f "$out/REDESIGN-NOTES.md"
"${PYTHON:-python3}" "$root/tools/site/changelog.py" "$out/changelog.html"
cp "$root"/docs/screenshots/*.png "$out/screenshots/"
cp "$root"/docs/media/* "$out/media/"
icons="$root/apps/lectoscan/src-tauri/icons"
cp "$icons/32x32.png" "$out/favicon-32.png"
cp "$icons/128x128@2x.png" "$out/apple-touch-icon.png"
brand="$root/docs/brand"
cp "$brand/lectoscan-rounded.svg" "$out/favicon.svg"
echo "site assembled in $out"
