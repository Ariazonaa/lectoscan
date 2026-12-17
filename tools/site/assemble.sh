#!/usr/bin/env bash
# Puts the website together in one folder (default _site/): site/ as it is, plus the README
# screenshots, the demo animation (docs/media) and the app icon, which live elsewhere in the
# repository and are not copied by hand.
# Used by .github/workflows/pages.yml and for looking at the site locally.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
out="${1:-$root/_site}"

rm -rf "$out"
mkdir -p "$out/screenshots" "$out/media"
cp -R "$root/site/." "$out/"
cp "$root"/docs/screenshots/*.png "$out/screenshots/"
cp "$root"/docs/media/* "$out/media/"
icons="$root/apps/onyxscan/src-tauri/icons"
cp "$icons/32x32.png" "$out/favicon-32.png"
cp "$icons/128x128@2x.png" "$out/apple-touch-icon.png"
echo "site assembled in $out"
