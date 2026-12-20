#!/usr/bin/env bash
# Takes the README screenshots (docs/screenshots): starts the test build once in German and once
# in English, each with a fresh temporary app folder (made-up identity, profiles and ScanSnap
# Home file), drives it with cdp.mjs and ends it.
#
# Usage (Git Bash on Windows): shoot.sh <lectoscan-app.exe> <pages folder> <output folder>
#   <lectoscan-app.exe>  test build with `--features fake` and its own identifier (see ../README.md)
#   <pages folder>      p01.jpg .. p08.jpg from
#                       `cargo run -p lectoscan-cli --example test-pages -- scans <pages folder>`
# PORT sets the WebView2 debug port (default 9347).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
exe=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
pages=$(cd "$2" && pwd)
mkdir -p "$3"
out=$(cd "$3" && pwd)
port=${PORT:-9347}
failed=0
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# The window has no quit command, and $! is only Git Bash's stand-in for the program: end the
# processes started from exactly this file (never the installed Lectoscan). Also before each start:
# a test app still running would take over the new start (single instance).
stop_app() {
  powershell -NoProfile -Command "Get-CimInstance Win32_Process | Where-Object ExecutablePath -eq '$(cygpath -w "$exe")' | ForEach-Object { Stop-Process -Id \$_.ProcessId -Force }"
  sleep 1
}

for lang in de en; do
  stop_app
  dir="$tmp/$lang/Lectoscan"
  mkdir -p "$dir"
  cp "$here/settings-$lang.json" "$dir/settings.json"
  # a made-up identity (locally administered MAC), so the app starts paired
  cat > "$dir/identity.json" <<'JSON'
{
  "host_id": "0123456789abcdef",
  "host_mac": "020000000001",
  "host_port": 55265,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "00000000000000000000000000000001"}},
    {"sub": "0x0610", "request": {"prof_id": "00000000000000000000000000000002"}}
  ]
}
JSON
  APPDATA=$(cygpath -w "$tmp/$lang") \
    LECTOSCAN_FAKE=1 LECTOSCAN_FAKE_PAIRED=1 \
    LECTOSCAN_FAKE_IMAGES=$(cygpath -w "$pages") \
    LECTOSCAN_FAKE_SSHOME_PROFILES=$(cygpath -w "$here/PfuSsHome.xml") \
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=$port \
    "$exe" &
  pid=$!
  (cd "$out" && node "$here/../cdp.mjs" "$port" "$here/steps-$lang.json") || failed=1
  stop_app
  wait "$pid" 2>/dev/null || true
done
ls -l "$out"
exit "$failed"
