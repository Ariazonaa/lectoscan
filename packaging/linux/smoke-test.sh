#!/bin/sh
# Smoke test on a headless Linux box (Xvfb, xdotool, xwininfo, ImageMagick, dbus-run-session):
#   smoke-test.sh <installed app command> <test-scanner binary> <folder with test JPEGs> <out dir>
# 1. the installed app starts and shows the setup (no identity yet)
# 2. the test-scanner build scans two sheets and saves a PDF
set -u
# like a desktop session: with a session D-Bus (without one Lectoscan starts without tray icon)
if [ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ]; then
  exec dbus-run-session -- sh "$0" "$@"
fi
APP=$1 FAKE=$2 PAGES=$3 OUT=$4
mkdir -p "$OUT"
export DISPLAY=:99
# screen = window size: without a window manager the window fills it, so the click
# positions are the same as in the 1280 x 840 window on Windows
Xvfb :99 -screen 0 1280x840x24 >/dev/null 2>&1 &
XVFB=$!
sleep 2
shot() { import -window root "$OUT/$1.png"; echo "Bild $1"; }
place() {  # wait until the app's real window (not GTK's 10x10 leader) is there, then settle
  for _ in $(seq 1 120); do
    if xwininfo -root -tree | grep -i lectoscan | grep -qv ' 10x10+'; then
      sleep 3; return 0
    fi
    sleep 0.5
  done
  echo "(kein Fenster nach 60 s)"
}

echo "--- 1. installierte App, erster Start"
rm -rf /tmp/oxs-a && mkdir -p /tmp/oxs-a
XDG_CONFIG_HOME=/tmp/oxs-a "$APP" >"$OUT/app.log" 2>&1 &
P=$!
place; shot 1-einrichtung
kill $P 2>/dev/null
# an AppImage runs the app as a child: end that too, or the single-instance lock catches the
# next start
pkill -x lectoscan-app 2>/dev/null; sleep 2

echo "--- 2. Test-Scanner: scannen und speichern"
rm -rf /tmp/oxs-b && mkdir -p /tmp/oxs-b/lectoscan /tmp/oxs-home/Documents
cat > /tmp/oxs-b/lectoscan/identity.json <<'ID'
{"host_id":"1122334455667788","host_mac":"020000000001","host_port":55265,
 "json_calls":[{"sub":"0x0410","request":{"current_user_id":"user-1"}},{"sub":"0x0610","request":{"prof_id":"prof-1"}}]}
ID
HOME=/tmp/oxs-home XDG_CONFIG_HOME=/tmp/oxs-b XDG_DOCUMENTS_DIR=/tmp/oxs-home/Documents \
  LECTOSCAN_FAKE=1 LECTOSCAN_FAKE_PAIRED=1 LECTOSCAN_FAKE_IMAGES="$PAGES" "$FAKE" >"$OUT/fake.log" 2>&1 &
P=$!
place; sleep 3; shot 2-bereit
# Scan sits right of the profiles: 720 hits it in English ("Scan") and German ("Scannen")
xdotool mousemove 720 781 click 1; sleep 20; shot 3-gescannt
xdotool mousemove 1085 764 click 1; sleep 4; shot 4-gespeichert
echo "--- PDFs:"; find /tmp/oxs-home -name '*.pdf' -exec ls -la {} \;
kill $P 2>/dev/null; kill $XVFB 2>/dev/null
