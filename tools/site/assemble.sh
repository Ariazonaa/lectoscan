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
# A single ICO directory entry can point directly at the existing PNG.
"${PYTHON:-python3}" - "$out/favicon-32.png" <<'PY'
import struct
import sys
from pathlib import Path

icon = Path(sys.argv[1])
png = icon.read_bytes()
header = struct.pack("<HHH", 0, 1, 1)
entry = struct.pack("<BBBBHHII", 32, 32, 0, 0, 1, 32, len(png), 22)
icon.with_name("favicon.ico").write_bytes(header + entry + png)
PY
cp "$icons/128x128@2x.png" "$out/apple-touch-icon.png"
brand="$root/docs/brand"
cp "$brand/lectoscan-rounded.svg" "$out/favicon.svg"
echo "site assembled in $out"
