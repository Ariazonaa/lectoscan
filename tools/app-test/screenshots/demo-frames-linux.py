#!/usr/bin/env python3
"""Records the frames of the demo animation on Linux, for when Windows Sandbox does not start: the
same steps as demo-frames.ps1 with the real app (built with `--features fake`) on a virtual screen
in a container, so no window opens anywhere. The PDF opens in Chromium instead of Edge.

    python3 demo-frames-linux.py <lectoscan-app> <pages folder> <out folder>

Writes <out>/frames (f00001.png ..., frames.csv), marks.csv, demo.log and app.log, in the form
demo-assemble.py reads. Container and call: see ../README.md. Only made-up data: the test pages, a
made-up identity, folders below /home/erika.
"""

import json
import os
import re
import shutil
import subprocess
import sys
import threading
import time

from PIL import Image, ImageGrab

FPS = 10
NAME = "Invoice Musterwerke"
FIND = "Musterwerke"
HOME = "/home/erika"
SCREEN = (1400, 960)
FRAME = (1282, 872)
HERE = os.path.dirname(os.path.abspath(__file__))

# window frames as dark as the windows (openbox): a 30 px title bar with the title, thin edges
THEME = """
border.width: 1
padding.width: 10
padding.height: 7
window.handle.width: 0
window.client.padding.width: 0
window.*.border.color: #3a3a3a
window.*.title.separator.color: #202020
window.*.title.bg: flat solid
window.*.title.bg.color: #202020
window.*.label.bg: parentrelative
window.*.label.text.color: #ffffff
window.*.button.*.bg: parentrelative
window.*.button.*.image.color: #ffffff
window.label.text.justify: left
"""
RC = """<?xml version="1.0"?><openbox_config xmlns="http://openbox.org/3.4/rc">
<theme><name>Demo</name><titleLayout>LIMC</titleLayout>
<font place="ActiveWindow"><name>Segoe UI</name><size>9</size></font>
<font place="InactiveWindow"><name>Segoe UI</name><size>9</size></font></theme>
<placement><policy>Smart</policy><center>yes</center></placement>
</openbox_config>"""

IDENTITY = {
    "host_id": "0123456789abcdef",
    "host_mac": "020000000001",
    "host_port": 55265,
    "json_calls": [
        {"sub": "0x0410", "request": {"current_user_id": "00000000000000000000000000000001"}},
        {"sub": "0x0610", "request": {"prof_id": "00000000000000000000000000000002"}},
    ],
}


def main():
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    exe, pages, out = (os.path.abspath(a) for a in sys.argv[1:4])
    frames = os.path.join(out, "frames")
    shutil.rmtree(frames, ignore_errors=True)
    os.makedirs(frames)
    logfile = open(os.path.join(out, "demo.log"), "w", encoding="utf-8")
    failed = []

    def log(text):
        line = f"[{time.strftime('%H:%M:%S')}] {text}"
        print(line, flush=True)
        logfile.write(line + "\n")
        logfile.flush()

    def fail(text):
        failed.append(text)
        log(f"FAILED: {text}")

    # ---------- the made-up home ----------

    config = os.path.join(HOME, ".config")
    app_dir = os.path.join(config, "lectoscan")
    for d in ("Scans/Documents", "Scans/Receipts", "Scans/Business cards", ".config/openbox",
              ".config/gtk-3.0", ".themes/Demo/openbox-3", ".config/lectoscan"):
        os.makedirs(os.path.join(HOME, d), exist_ok=True)

    def write(path, text):
        with open(path, "w", encoding="utf-8") as f:
            f.write(text)

    with open(os.path.join(HERE, "settings-en.json"), encoding="utf-8") as f:
        settings = f.read()
    settings = json.loads(re.sub(r"D:\\\\([^\"]*)", lambda m: f"{HOME}/" + m[1].replace("\\\\", "/"), settings))
    # the invoice goes into its folder only: the small window then shows the single path of the PDF
    settings["profiles"][0]["targets"] = settings["profiles"][0]["targets"][:1]
    write(os.path.join(app_dir, "settings.json"), json.dumps(settings))
    write(os.path.join(app_dir, "identity.json"), json.dumps(IDENTITY))
    write(os.path.join(HOME, ".themes/Demo/openbox-3/themerc"), THEME)
    write(os.path.join(config, "openbox/rc.xml"), RC)
    write(os.path.join(config, "gtk-3.0/settings.ini"),
          "[Settings]\ngtk-font-name=Segoe UI 10\ngtk-application-prefer-dark-theme=1\n")

    # the invoice (two sheets with blank backs) at twice the size, 300 dpi as the profile says; its
    # second page lies upside down in the feeder, so the app has one to turn
    big = os.path.join(HOME, "pages")
    os.makedirs(big, exist_ok=True)
    for n in range(1, 5):
        img = Image.open(os.path.join(pages, f"p0{n}.jpg")).convert("RGB")
        img = img.resize((img.width * 2, img.height * 2), Image.BICUBIC)
        if n == 3:
            img = img.rotate(180)
        img.save(os.path.join(big, f"p0{n}.jpg"), quality=90)

    # ---------- the virtual screen ----------

    control = os.path.join(HOME, "control")
    os.makedirs(control, exist_ok=True)
    env = dict(
        os.environ, HOME=HOME, XDG_CONFIG_HOME=config, DISPLAY=":99", LANG="en_US.UTF-8", TZ="Europe/Berlin",
        GDK_BACKEND="x11", LIBGL_ALWAYS_SOFTWARE="1", WEBKIT_DISABLE_COMPOSITING_MODE="1", NO_AT_BRIDGE="1",
        LECTOSCAN_FAKE="1", LECTOSCAN_FAKE_PAIRED="1", LECTOSCAN_FAKE_IMAGES=big,
        LECTOSCAN_FAKE_CONTROL=control, LECTOSCAN_FAKE_OCR_MISSING=",",
    )
    quiet = {"stdout": subprocess.DEVNULL, "stderr": subprocess.DEVNULL}
    screen = subprocess.Popen(["Xvfb", ":99", "-screen", "0", f"{SCREEN[0]}x{SCREEN[1]}x24"], **quiet)
    time.sleep(1)
    wm = subprocess.Popen(["openbox"], env=env, **quiet)
    time.sleep(1)

    def x(*args):
        r = subprocess.run(["xdotool", *args], env=env, capture_output=True, text=True)
        return r.stdout.strip()

    # the mouse out of the way: no hover effects
    x("mousemove", str(SCREEN[0] - 1), str(SCREEN[1] - 1))

    applog = open(os.path.join(out, "app.log"), "w", encoding="utf-8")
    app = subprocess.Popen(["dbus-run-session", exe], env=env, stdout=applog, stderr=applog)

    # ---------- steering (LECTOSCAN_FAKE_CONTROL) ----------

    seq = 0

    def control_line(line, secs=8.0):
        nonlocal seq
        seq += 1
        base = os.path.join(control, f"c{seq:05d}")
        write(base + ".tmp", line)
        os.rename(base + ".tmp", base + ".cmd")
        end = time.time() + secs
        while time.time() < end:
            if os.path.exists(base + ".done"):
                with open(base + ".done", encoding="utf-8") as f:
                    answer = f.read()
                os.remove(base + ".done")
                return answer
            time.sleep(0.02)
        if os.path.exists(base + ".cmd"):
            os.remove(base + ".cmd")
        return None

    def js(window, expression, secs=8.0):
        return control_line(f"eval {window} {expression}", secs)

    def wait_js(window, expression, secs):
        end = time.time() + secs
        while time.time() < end:
            a = js(window, expression, 4)
            if a and not a.startswith("error:") and a not in ("false", "null", "0", '""', "undefined"):
                return True
            time.sleep(0.05)
        fail(f"timeout ({window}): {expression}")
        return False

    def fake(action, n=0):
        log(f"{action} {n}: {control_line(f'fake {action} {n}')}")

    # ---------- windows ----------

    def windows(name):
        ids = x("search", "--onlyvisible", "--name", name).split()
        found = []
        for i in ids:
            info = subprocess.run(["xwininfo", "-id", i], env=env, capture_output=True, text=True).stdout
            geo = dict(re.findall(r"(Absolute upper-left [XY]|Width|Height): +(-?\d+)", info))
            props = subprocess.run(["xprop", "-id", i, "_NET_FRAME_EXTENTS"], env=env, capture_output=True, text=True).stdout
            m = re.search(r"= (\d+), (\d+), (\d+), (\d+)", props)
            if not m or len(geo) < 4 or int(geo["Width"]) < 200:
                continue
            left, right, top, bottom = map(int, m.groups())
            w, h = int(geo["Width"]), int(geo["Height"])
            cx, cy = int(geo["Absolute upper-left X"]), int(geo["Absolute upper-left Y"])
            found.append({"id": i, "w": w, "h": h, "cx": cx, "cy": cy, "x": cx - left, "y": cy - top,
                          "fw": w + left + right, "fh": h + top + bottom, "edge": top + bottom})
        return found

    def wait_window(name, fits, secs):
        end = time.time() + secs
        while time.time() < end:
            for w in windows(name):
                if fits(w):
                    return w
            time.sleep(0.05)
        fail(f"no window {name}")
        return None

    # ---------- recorder ----------

    start = time.monotonic()
    stop = threading.Event()
    marks = []

    def mark(name, *extra):
        ms = round((time.monotonic() - start) * 1000)
        marks.append(",".join([name, str(ms), *map(str, extra)]))
        log(f"mark {name} at {ms} ms {extra or ''}")

    def record(box):
        rows, n, due = [], 0, time.monotonic()
        while not stop.is_set():
            ms = round((time.monotonic() - start) * 1000)
            n += 1
            ImageGrab.grab(bbox=box, xdisplay=":99").save(os.path.join(frames, f"f{n:05d}.png"), compress_level=1)
            rows.append(f"{n},{ms}")
            due = max(due + 1 / FPS, time.monotonic())
            time.sleep(max(0, due - time.monotonic()))
        write(os.path.join(frames, "frames.csv"), "\n".join(rows) + "\n")
        log(f"{n} frames")

    recorder = None
    try:
        wait_js("main", "document.readyState === 'complete' && !!ui.settings", 60)
        fake("select")
        log(js("main", "window.__TAURI__.core.invoke('test_connection').then((c) => (ui.conn = c, render(), c.state))", 30))
        log(js("main", "rewriteProfile().then(() => ui.conn.state)", 30))
        wait_js("main", "ui.conn.state === 'connected'", 30)
        js("main", "(document.activeElement.blur(), 'ok')")
        main_window = wait_window("Lectoscan", lambda w: w["w"] >= 700, 20)
        # the size of the window's frame on Windows, so the film keeps its size
        x("windowsize", main_window["id"], str(FRAME[0] - 2), str(FRAME[1] - main_window["edge"]))
        time.sleep(2)
        main_window = wait_window("Lectoscan", lambda w: w["w"] >= 700, 5)
        mx, my, fw, fh = (main_window[k] for k in ("x", "y", "fw", "fh"))
        log(f"main window frame {mx},{my} {fw} x {fh}")
        if mx < 0 or my < 0 or mx + fw > SCREEN[0] or my + fh > SCREEN[1]:
            fail("the main window is not fully on the screen")
        recorder = threading.Thread(target=record, args=((mx, my, mx + fw, my + fh),))
        recorder.start()
        mark("start", fw, fh)
        time.sleep(3)

        # the Scan button: the first sheet after 1.8 s, the second right after it
        fake("slow", 1800)
        fake("pages", 2)
        mark("button")
        fake("button")
        q = wait_window("Lectoscan", lambda w: w["w"] < 700, 20)
        time.sleep(0.1)
        q = wait_window("Lectoscan", lambda w: w["w"] < 700, 5) or q
        mark("quick", q["x"] - mx, q["y"] - my, q["fw"], q["fh"])
        wait_js("quick", "document.getElementById('waitText').textContent !== ''", 15)
        mark("scanning")
        fake("slow", 0)
        if wait_js("quick", "document.getElementById('waitText').textContent.startsWith('Preparing') || !document.getElementById('open').hidden", 30):
            mark("preparing")
        wait_js("quick", "!document.getElementById('open').hidden && document.querySelectorAll('#sheets img').length > 0"
                " && [...document.images].every((i) => i.complete)", 120)
        mark("pages")
        log(js("quick", "document.getElementById('head').textContent + ' / ' + document.getElementById('blank').textContent"))
        time.sleep(3)

        mark("typing")
        for i in range(1, len(NAME) + 1):
            js("quick", "(() => { const n = document.getElementById('name'); n.focus(); n.value = "
               + json.dumps(NAME[:i]) + "; return 'ok'; })()")
            time.sleep(0.04)
        mark("typed")
        time.sleep(0.9)
        mark("save")
        js("quick", "(document.getElementById('save').click(), 'ok')")
        wait_js("quick", "!document.getElementById('done').hidden", 120)
        pdf = json.loads(js("quick", "document.getElementById('doneText').textContent"))
        mark("saved", pdf)
        time.sleep(2.5)
        js("quick", "(window.__TAURI__.core.invoke('quick_close'), 'ok')", 1.5)
        mark("closed")

        # the PDF in Chromium, in the main window's place, and a word searched in its text
        browser = subprocess.Popen(
            ["chromium", f"--app=file://{pdf.replace(' ', '%20')}", "--no-sandbox", "--test-type", "--no-first-run", "--lang=en-US",
             "--force-dark-mode", "--disable-gpu", f"--user-data-dir={HOME}/chromium",
             f"--window-position={mx},{my}", f"--window-size={fw},{fh}"], env=env, **quiet)
        page = wait_window("Invoice", lambda w: True, 40)
        time.sleep(4)
        x("windowactivate", "--sync", page["id"])
        # Chromium draws its own title bar: the window without a frame covers the main window
        x("windowsize", page["id"], str(fw), str(fh))
        x("windowmove", page["id"], str(mx), str(my))
        time.sleep(2)
        page = wait_window("Invoice", lambda w: True, 5)
        log(f"pdf window {page}")
        if (page["cx"], page["cy"], page["w"], page["h"]) != (mx, my, fw, fh):
            fail("the PDF window does not cover the main window")
        mark("edge-ready")
        time.sleep(1.5)
        mark("find")
        x("key", "ctrl+f")
        time.sleep(0.7)
        x("type", "--delay", "70", FIND)
        time.sleep(0.5)
        mark("found")
        time.sleep(4.5)
        browser.terminate()
    except Exception as e:  # noqa: BLE001  (reported, and the recording ends properly)
        fail(repr(e))
    stop.set()
    if recorder:
        recorder.join()
    write(os.path.join(out, "marks.csv"), "\n".join(marks) + "\n")
    # demo-assemble.py reads both from the frames folder
    shutil.copy(os.path.join(out, "marks.csv"), frames)
    app.terminate()
    wm.terminate()
    screen.terminate()
    log("RESULT FAILED" if failed else "RESULT ok")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
