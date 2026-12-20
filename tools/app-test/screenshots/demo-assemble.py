#!/usr/bin/env python3
"""Turns the frames that demo-frames.ps1 recorded in Windows Sandbox into the demo animation:
an animated WebP for the README and an MP4 (H.264) for the website, both looping.

    python3 demo-assemble.py <frames folder> <out folder> <fonts folder>

<frames folder>: f00001.png ..., frames.csv (number, milliseconds) and marks.csv (event,
milliseconds, details) from demo-frames.ps1. <fonts folder>: the Go fonts of the test page
generator (tools/lectoscan-cli/examples/test-pages/fonts). Needs Pillow and ffmpeg (with
libx264); run it in a throwaway container, see ../README.md.

The recording runs in real time; here the waits are shortened, the view zooms in on the small
window while it is open (shown at its real pixel size), and a caption line explains each step.
"""

import csv
import os
import subprocess
import sys

from PIL import Image, ImageDraw, ImageFont

FPS = 15
WIDTH = 960
CAPTION_H = 56
BLACK = (0, 0, 0)
TEXT = (244, 244, 245)
ACCENT = (47, 107, 255)
# a change of view glides this long; the loop fades from the last frames into the first
GLIDE_S = 0.6
LOOP_FADE_S = 0.6

SCAN = "Scan pressed on the scanner: the pages come over Wi-Fi"
SAVE = "Give it a name and save"
FIND = "Searchable: the text is recognized on your PC"
# (from mark, offset ms, to mark, offset ms, output seconds (faster or slower than recorded) or
#  None for real time, caption, view: the "full" frame or the "quick" window at its real size,
#  seconds of crossfade from the segment before)
TIMELINE = [
    ("start", 400, "button", 0, 2.6, "Connected to the iX1600, waiting for the Scan button", "full", 0),
    ("scanning", 0, "preparing", 0, None, SCAN, "quick", 0),
    ("preparing", 0, "pages", 0, 1.3, SCAN, "quick", 0),
    ("pages", 0, "typing", 0, 3.0, "Cut to the paper, turned upright, blank backs left out", "quick", 0),
    ("typing", 0, "typed", 0, 1.5, SAVE, "quick", 0),
    ("typed", 0, "save", 0, 0.6, SAVE, "quick", 0),
    ("save", 0, "saved", 0, None, SAVE, "quick", 0),
    ("saved", 0, "closed", 0, 2.0, "Saved as a PDF in the profile's folder", "quick", 0),
    # Edge with the PDF; the time it takes to start is left out
    ("edge-ready", -400, "find", 0, 1.2, FIND, "full", 0.4),
    ("find", 0, "found", 0, None, FIND, "full", 0),
    ("found", 0, "found", 3500, None, FIND, "full", 0),
]


def read_csv(path):
    with open(path, newline="", encoding="utf-8-sig") as f:
        return [row for row in csv.reader(f) if row]


def ease(x):
    x = min(max(x, 0.0), 1.0)
    return x * x * (3 - 2 * x)


def main():
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    src, out, fonts = sys.argv[1:4]
    os.makedirs(out, exist_ok=True)

    frames = [(int(r[1]), os.path.join(src, f"f{int(r[0]):05d}.png"))
              for r in read_csv(os.path.join(src, "frames.csv")) if r[0].isdigit()]
    marks, quick = {}, None
    for r in read_csv(os.path.join(src, "marks.csv")):
        marks[r[0]] = int(r[1])
        if r[0] == "quick":
            quick = [int(v) for v in r[2:6]]
    # a scan whose pages were ready with the last sheet shows no "Preparing"
    marks.setdefault("preparing", marks["pages"])
    fw, fh = Image.open(frames[0][1]).size
    view_h = round(fh * WIDTH / fw) // 2 * 2
    height = view_h + CAPTION_H
    # crop boxes (x, y, width, height), both with the output's aspect ratio
    qx = quick[0] + quick[2] / 2
    qy = quick[1] + quick[3] / 2
    views = {
        "full": (0.0, 0.0, float(fw), float(fh)),
        "quick": (min(max(qx - WIDTH / 2, 0), fw - WIDTH), min(max(qy - view_h / 2, 0), fh - view_h),
                  float(WIDTH), float(view_h)),
    }

    def frame_at(ms):
        # the last frame taken at or before ms
        best = frames[0]
        for f in frames:
            if f[0] > ms:
                break
            best = f
        return best[1]

    # output frames: (source frame, caption, crop box, crossfade from the frame before 0..1)
    plan = []
    box, start, target, k = views["full"], views["full"], "full", 0
    glide = max(1, round(GLIDE_S * FPS))
    for a, ao, b, bo, secs, caption, view, fade in TIMELINE:
        t0, t1 = marks[a] + ao, marks[b] + bo
        n = max(1, round(((t1 - t0) / 1000 if secs is None else secs) * FPS))
        nf = round(fade * FPS)
        for i in range(n):
            if view != target:
                start, target, k = box, view, 0
            k += 1
            box = tuple(s + (v - s) * ease(k / glide) for s, v in zip(start, views[target]))
            mix = 1 - ease((i + 1) / (nf + 1)) if i < nf else 0.0
            plan.append((frame_at(t0 + (t1 - t0) * i / n), caption, box, mix))

    font = ImageFont.truetype(os.path.join(fonts, "Go-Regular.ttf"), 21)
    seq = os.path.join(out, "seq")
    os.makedirs(seq, exist_ok=True)
    names = [os.path.join(seq, f"{i:05d}.png") for i in range(len(plan))]
    held, before = None, None
    for name, (path, caption, (x, y, w, h), mix) in zip(names, plan):
        if not held or held[0] != path:
            held = (path, Image.open(path).convert("RGB"))
        view = held[1].resize((WIDTH, view_h), Image.LANCZOS, box=(x, y, x + w, y + h))
        canvas = Image.new("RGB", (WIDTH, height), BLACK)
        canvas.paste(view, (0, 0))
        if mix and before is not None:
            # the picture crossfades; the caption changes at once
            canvas.paste(Image.blend(view, before.crop((0, 0, WIDTH, view_h)), mix), (0, 0))
        d = ImageDraw.Draw(canvas)
        cy = view_h + CAPTION_H // 2
        d.rounded_rectangle((24, cy - 5, 34, cy + 5), radius=5, fill=ACCENT)
        d.text((46, cy), caption, font=font, fill=TEXT, anchor="lm")
        canvas.save(name)
        if not mix:
            before = canvas

    # the loop: fade the last frames into the first
    fade = round(LOOP_FADE_S * FPS)
    first = Image.open(names[0]).convert("RGB")
    for k in range(fade):
        name = names[-fade + k]
        Image.blend(Image.open(name).convert("RGB"), first, ease((k + 1) / (fade + 1))).save(name)
    print(f"{len(names)} frames, {len(names) / FPS:.1f} s, {WIDTH} x {height}")

    mp4 = os.path.join(out, "demo.mp4")
    subprocess.run(["ffmpeg", "-y", "-loglevel", "error", "-framerate", str(FPS),
                    "-i", os.path.join(seq, "%05d.png"), "-c:v", "libx264", "-preset", "veryslow",
                    "-tune", "animation", "-crf", "24", "-pix_fmt", "yuv420p",
                    "-movflags", "+faststart", mp4], check=True)
    webp = os.path.join(out, "demo.webp")
    rest = (Image.open(n).convert("RGB") for n in names[1:])
    first.save(webp, save_all=True, append_images=rest, duration=round(1000 / FPS),
               loop=0, quality=88, method=6)
    for f in (mp4, webp):
        print(f"{os.path.basename(f)}: {os.path.getsize(f)} bytes")


if __name__ == "__main__":
    main()
