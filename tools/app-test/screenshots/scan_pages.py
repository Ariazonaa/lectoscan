"""Made-up pages for the test scanner, looking like iX1600 scans (150 dpi).

Every company, person, address and number on them is invented ("Musterwerke GmbH", ".example"
domains, an IBAN with check digits 00, which no real account has). The output is reproducible
(fixed random seed). Needs Pillow and the Liberation fonts; run it in a throwaway container:

    docker run --rm -v "$PWD:/w" -w /w python:3.13-slim sh -c \
      "apt-get update -qq && apt-get install -y -qq fonts-liberation >/dev/null \
       && pip install -q pillow && python scan_pages.py out"

Writes p01.jpg .. p08.jpg in sheet order, front then back (as `ONYXSCAN_FAKE_IMAGES` delivers
them): a two-page invoice with blank backs, a till receipt with a blank back, a business card
with a printed back. Each page lies slightly askew on the light grey feeder, the way the scanner
delivers it before Onyxscan cuts and straightens it.
"""

import math
import os
import random
import sys

from PIL import Image, ImageChops, ImageDraw, ImageFilter, ImageFont

DPI = 150
FEED_W = 1304  # the feeder's full width (about 221 mm) at 150 dpi
FONT_DIR = "/usr/share/fonts/truetype/liberation"
PAPER = (249, 248, 244)
INK = (32, 33, 38)
GREY = (98, 100, 108)
BRAND = (24, 62, 112)

rng = random.Random(1600)


def mm(v):
    return round(v * DPI / 25.4)


def pt(v):
    return round(v * DPI / 72)


def font(size_pt, bold=False, mono=False):
    family = "LiberationMono" if mono else "LiberationSans"
    name = f"{family}-{'Bold' if bold else 'Regular'}.ttf"
    return ImageFont.truetype(os.path.join(FONT_DIR, name), pt(size_pt))


def wrap(draw, text, f, width):
    lines, line = [], ""
    for word in text.split():
        trial = f"{line} {word}".strip()
        if draw.textlength(trial, font=f) <= width:
            line = trial
        else:
            lines.append(line)
            line = word
    if line:
        lines.append(line)
    return lines


def paragraph(draw, x, y, text, f, width, gap=1.45):
    step = round(f.size * gap)
    for line in wrap(draw, text, f, width):
        draw.text((x, y), line, font=f, fill=INK)
        y += step
    return y + round(f.size * 0.6)


def logo(draw, x, y, scale=1.0, color=BRAND, sub_color=GREY):
    """The made-up company mark: three stacked bars, the name and a line below it."""
    s = scale
    for i, w in enumerate((40, 30, 20)):
        draw.rounded_rectangle(
            (x, y + i * 15 * s, x + w * s, y + (i * 15 + 9) * s), radius=3 * s, fill=color
        )
    draw.text((x + 52 * s, y - 8 * s), "Musterwerke", font=font(19 * s, bold=True), fill=color)
    draw.text((x + 53 * s, y + 42 * s), "Mess- und Regeltechnik GmbH", font=font(7.5 * s), fill=sub_color)


def footer(draw, w, h, page, pages):
    f = font(7)
    y = h - mm(24)
    draw.line((mm(25), y - mm(3), w - mm(20), y - mm(3)), fill=(200, 200, 204), width=1)
    cols = [
        ["Musterwerke GmbH", "Beispielstraße 12", "12345 Musterstadt"],
        ["Telefon 0123 456789-0", "info@musterwerke.example", "www.musterwerke.example"],
        ["Musterbank Musterstadt", "IBAN DE00 1234 5678 9012 3456 78", "BIC MUSTDEXXXXX"],
        ["Amtsgericht Musterstadt HRB 0000", "Geschäftsführung: Paul Beispiel", "USt-IdNr. DE000000000"],
    ]
    x = mm(25)
    for col in cols:
        for i, line in enumerate(col):
            draw.text((x, y + i * pt(9.5)), line, font=f, fill=GREY)
        x += mm(43)
    draw.text((w - mm(20), mm(287) - mm(36)), f"Seite {page} von {pages}", font=font(8), fill=GREY, anchor="rs")


def invoice_page1():
    w, h = mm(210), mm(297)
    im = Image.new("RGB", (w, h), PAPER)
    d = ImageDraw.Draw(im)
    logo(d, mm(25), mm(16))
    body = font(10)
    small = font(7)
    d.text((mm(25), mm(47)), "Musterwerke GmbH · Beispielstraße 12 · 12345 Musterstadt", font=small, fill=GREY)
    d.line((mm(25), mm(50.5), mm(105), mm(50.5)), fill=(170, 170, 176), width=1)
    y = mm(54)
    for line in ["Frau", "Erika Mustermann", "Am Beispielweg 7", "54321 Beispielhausen"]:
        d.text((mm(25), y), line, font=body, fill=INK)
        y += pt(14)
    info = [
        ("Rechnungsnummer", "RE-2026-0417"),
        ("Kundennummer", "10 4711"),
        ("Auftrag vom", "18.11.2026"),
        ("Datum", "08.12.2026"),
    ]
    y = mm(50)
    for k, v in info:
        d.text((mm(125), y), k, font=font(8.5), fill=GREY)
        d.text((w - mm(20), y), v, font=font(8.5), fill=INK, anchor="ra")
        y += pt(13)
    d.text((mm(25), mm(100)), "Rechnung Nr. RE-2026-0417", font=font(13, bold=True), fill=INK)
    y = mm(112)
    d.text((mm(25), y), "Sehr geehrte Frau Mustermann,", font=body, fill=INK)
    y += pt(22)
    y = paragraph(
        d, mm(25), y,
        "vielen Dank für Ihren Auftrag. Für die Wartung Ihrer Heizungsregelung und den Austausch "
        "des Außenfühlers berechnen wir Ihnen die folgenden Leistungen:",
        body, w - mm(45),
    )
    # positions
    y += mm(2)
    cols = [mm(25), mm(37), mm(121), mm(145), w - mm(20)]
    head = font(8.5, bold=True)
    d.rectangle((mm(25), y - mm(1.5), w - mm(20), y + pt(14)), fill=(232, 236, 243))
    d.text((cols[0] + mm(1.5), y), "Pos.", font=head, fill=INK)
    d.text((cols[1], y), "Leistung", font=head, fill=INK)
    d.text((cols[2] + mm(14), y), "Menge", font=head, fill=INK, anchor="ra")
    d.text((cols[3] + mm(18), y), "Einzelpreis", font=head, fill=INK, anchor="ra")
    d.text((cols[4] - mm(1.5), y), "Gesamt", font=head, fill=INK, anchor="ra")
    y += pt(22)
    rows = [
        ("Wartung Heizungsregelung, Funktionsprüfung", "1", "89,00", "89,00"),
        ("Außenfühler AF-200, inkl. Montage", "1", "64,50", "64,50"),
        ("Fühlerleitung 2 x 0,75 mm², je Meter", "6", "2,40", "14,40"),
        ("Arbeitszeit Servicetechniker, je Stunde", "1,5", "72,00", "108,00"),
        ("Anfahrtspauschale Zone 2", "1", "35,00", "35,00"),
    ]
    rf = font(9)
    for i, (txt, qty, unit, total) in enumerate(rows, 1):
        d.text((cols[0] + mm(1.5), y), str(i), font=rf, fill=INK)
        d.text((cols[1], y), txt, font=rf, fill=INK)
        d.text((cols[2] + mm(14), y), qty, font=rf, fill=INK, anchor="ra")
        d.text((cols[3] + mm(18), y), f"{unit} €", font=rf, fill=INK, anchor="ra")
        d.text((cols[4] - mm(1.5), y), f"{total} €", font=rf, fill=INK, anchor="ra")
        y += pt(17)
        d.line((mm(25), y - pt(4), w - mm(20), y - pt(4)), fill=(220, 220, 224), width=1)
    y += pt(6)
    for label, value, bold in [
        ("Summe netto", "310,90 €", False),
        ("Umsatzsteuer 19 %", "59,07 €", False),
        ("Rechnungsbetrag", "369,97 €", True),
    ]:
        f = font(9.5, bold=bold)
        d.text((mm(128), y), label, font=f, fill=INK)
        d.text((cols[4] - mm(1.5), y), value, font=f, fill=INK, anchor="ra")
        y += pt(16)
    d.line((mm(128), y - pt(3), w - mm(20), y - pt(3)), fill=INK, width=2)
    y += pt(14)
    y = paragraph(
        d, mm(25), y,
        "Bitte überweisen Sie den Rechnungsbetrag bis zum 22.12.2026 unter Angabe der "
        "Rechnungsnummer auf das unten genannte Konto. Die Leistung wurde am 03.12.2026 erbracht.",
        body, w - mm(45),
    )
    paragraph(
        d, mm(25), y,
        "Die Zahlungsbedingungen und Hinweise zur Gewährleistung finden Sie auf der folgenden Seite.",
        body, w - mm(45),
    )
    footer(d, w, h, 1, 2)
    return im


def invoice_page2():
    w, h = mm(210), mm(297)
    im = Image.new("RGB", (w, h), PAPER)
    d = ImageDraw.Draw(im)
    logo(d, mm(25), mm(16), scale=0.7)
    d.text((w - mm(20), mm(18)), "Rechnung RE-2026-0417 · 08.12.2026", font=font(8.5), fill=GREY, anchor="ra")
    body = font(10)
    y = mm(40)
    sections = [
        ("Zahlungsbedingungen",
         "Der Rechnungsbetrag ist innerhalb von 14 Tagen ohne Abzug fällig. Bei Zahlung innerhalb "
         "von 7 Tagen gewähren wir 2 % Skonto auf den Nettobetrag der Materialpositionen. Bitte "
         "geben Sie bei der Überweisung immer die Rechnungsnummer an, damit wir Ihre Zahlung "
         "schnell zuordnen können."),
        ("Gewährleistung",
         "Auf den eingebauten Außenfühler AF-200 gewähren wir 24 Monate Gewährleistung ab dem "
         "Einbaudatum. Bewahren Sie diese Rechnung bitte als Nachweis auf. Verschleißteile und "
         "Schäden durch unsachgemäße Bedienung sind ausgenommen."),
        ("Nächste Wartung",
         "Damit Ihre Anlage zuverlässig und sparsam arbeitet, empfehlen wir eine jährliche "
         "Wartung. Wir melden uns rechtzeitig im kommenden Herbst bei Ihnen, um einen Termin zu "
         "vereinbaren. Gerne können Sie auch direkt einen Wunschtermin nennen."),
        ("Fragen zur Rechnung",
         "Bei Fragen erreichen Sie unsere Buchhaltung montags bis freitags von 8 bis 16 Uhr unter "
         "0123 456789-30 oder per E-Mail an buchhaltung@musterwerke.example."),
    ]
    for title, text in sections:
        d.text((mm(25), y), title, font=font(10.5, bold=True), fill=INK)
        y += pt(17)
        y = paragraph(d, mm(25), y, text, body, w - mm(45)) + mm(3)
    y += mm(4)
    d.text((mm(25), y), "Mit freundlichen Grüßen", font=body, fill=INK)
    y += pt(18)
    # a hand-drawn looking signature in blue ink: a loopy line and a stroke under it
    ink = (28, 48, 140)
    pts = []
    for i in range(400):
        t = i / 399
        a = t * 2 * math.pi * 3.5
        amp = 1.25 - 0.8 * t + 0.25 * math.sin(t * 11)
        pts.append((
            mm(28) + t * mm(46) - mm(3.2) * math.sin(a) * amp,
            y + mm(6) - mm(4) * math.cos(a) * amp - mm(2.5) * t,
        ))
    d.line(pts, fill=ink, width=3, joint="curve")
    d.line([(mm(30), y + mm(11)), (mm(52), y + mm(10)), (mm(74), y + mm(8))], fill=ink, width=2, joint="curve")
    y += mm(16)
    d.text((mm(25), y), "Jana Beispiel", font=body, fill=INK)
    d.text((mm(25), y + pt(14)), "Buchhaltung", font=font(9), fill=GREY)
    footer(d, w, h, 2, 2)
    return im


def receipt():
    w, h = mm(80), mm(178)
    paper = (245, 245, 242)
    im = Image.new("RGB", (w, h), paper)
    d = ImageDraw.Draw(im)
    ink = (58, 58, 64)
    f, fb, big = font(8.5, mono=True), font(8.5, bold=True, mono=True), font(12, bold=True)
    cx = w // 2
    y = mm(8)
    d.text((cx, y), "Bäckerei Musterkorn", font=big, fill=ink, anchor="ma")
    y += pt(18)
    for line in ["Beispielstraße 40", "12345 Musterstadt", "Tel. 0123 98765"]:
        d.text((cx, y), line, font=f, fill=ink, anchor="ma")
        y += pt(11)
    y += pt(8)
    left, right = mm(5), w - mm(5)

    def row(a, b, fnt=f):
        nonlocal y
        d.text((left, y), a, font=fnt, fill=ink)
        d.text((right, y), b, font=fnt, fill=ink, anchor="ra")
        y += pt(11.5)

    def rule():
        nonlocal y
        d.text((cx, y), "-" * 38, font=f, fill=ink, anchor="ma")
        y += pt(11.5)

    row("Bon 0815", "12.12.2026 08:42")
    row("Kasse 2", "Bed. Anna")
    rule()
    for name, price in [
        ("2 x Laugenbrezel", "2,40 A"),
        ("1 x Dinkelvollkornbrot", "4,90 A"),
        ("4 x Weizenbrötchen", "2,00 A"),
        ("1 x Apfelstrudel", "3,20 A"),
        ("1 x Cappuccino", "3,40 B"),
        ("1 x Orangensaft 0,2 l", "2,60 B"),
    ]:
        row(name, price)
    rule()
    row("SUMME EUR", "18,50", fb)
    y += pt(4)
    row("Karte (girocard)", "18,50")
    rule()
    row("A 7 %   Netto 11,68", "MwSt 0,82")
    row("B 19 %  Netto 5,04", "MwSt 0,96")
    y += pt(10)
    for line in ["Vielen Dank für Ihren Einkauf!", "Montag bis Samstag ab 6 Uhr"]:
        d.text((cx, y), line, font=f, fill=ink, anchor="ma")
        y += pt(11.5)
    y += pt(8)
    # a barcode-like strip as on many receipts
    rr = random.Random(7)
    x = mm(14)
    while x < w - mm(14):
        bw = rr.choice((1, 1, 2, 3))
        d.rectangle((x, y, x + bw, y + mm(9)), fill=ink)
        x += bw + rr.choice((1, 2, 2, 3))
    return im


def card_front():
    w, h = mm(85), mm(55)
    im = Image.new("RGB", (w, h), (252, 252, 250))
    d = ImageDraw.Draw(im)
    logo(d, mm(5), mm(5), scale=0.55)
    d.rectangle((0, h - mm(3), w, h), fill=BRAND)
    d.text((mm(5), mm(22)), "Lena Beispiel", font=font(11, bold=True), fill=INK)
    d.text((mm(5), mm(27.5)), "Projektleitung Gebäudetechnik", font=font(7.5), fill=GREY)
    y = mm(35)
    for line in ["Telefon 0123 456789-21", "lena.beispiel@musterwerke.example", "Beispielstraße 12 · 12345 Musterstadt"]:
        d.text((mm(5), y), line, font=font(6.5), fill=INK)
        y += pt(9)
    return im


def card_back():
    w, h = mm(85), mm(55)
    im = Image.new("RGB", (w, h), (252, 252, 250))
    d = ImageDraw.Draw(im)
    d.rectangle((0, 0, w, mm(3)), fill=BRAND)
    logo(d, mm(20), mm(22), scale=0.75)
    return im


def blank(w, h):
    return Image.new("RGB", (w, h), PAPER)


def feeder(length):
    """The light grey feeder background, a little darker towards one side."""
    row = Image.new("L", (FEED_W, 1))
    row.putdata([236 + x * 7 // FEED_W for x in range(FEED_W)])
    return row.resize((FEED_W, length), Image.NEAREST).convert("RGB")


def place(paper, deg, length, dx=0, dy=0, sides_only=False):
    """Lays `paper` turned by `deg` onto the feeder: a scan of `length` pixels."""
    w, h = paper.size
    sheet = paper.copy()
    d = ImageDraw.Draw(sheet)
    # the paper's edge shows as a thin soft shadow line in a scan
    edge = (186, 186, 190)
    d.rectangle((0, 0, 2, h), fill=edge)
    d.rectangle((w - 3, 0, w, h), fill=edge)
    if not sides_only:
        d.rectangle((0, 0, w, 2), fill=edge)
        d.rectangle((0, h - 3, w, h), fill=edge)
    mask = Image.new("L", (w, h), 255)
    turned = sheet.rotate(deg, resample=Image.BICUBIC, expand=True, fillcolor=(0, 0, 0))
    turned_mask = mask.rotate(deg, resample=Image.BICUBIC, expand=True)
    bg = feeder(length)
    if sides_only:
        # a blank back: before and after the paper the background is as light as the paper
        strip = Image.new("RGB", (w, length), PAPER)
        sd = ImageDraw.Draw(strip)
        sd.rectangle((0, 0, 2, length), fill=edge)
        sd.rectangle((w - 3, 0, w, length), fill=edge)
        bg.paste(strip, ((FEED_W - w) // 2 + dx, 0))
        return finish(bg)
    x = (FEED_W - turned.width) // 2 + dx
    y = (length - turned.height) // 2 + dy
    bg.paste(turned, (x, y), turned_mask)
    return finish(bg)


def finish(im):
    """Scanner look: a touch of blur and fine sensor noise (seeded, so the files stay the same)."""
    im = im.filter(ImageFilter.GaussianBlur(0.45))
    raw = rng.randbytes(im.width * im.height)
    noise = Image.frombytes("L", im.size, raw).point(lambda v: 125 + v % 7)
    return ImageChops.add(im, Image.merge("RGB", (noise, noise, noise)), offset=-128)


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else "out"
    os.makedirs(out, exist_ok=True)
    a4 = (mm(210), mm(297))
    pages = [
        place(invoice_page1(), 0.7, 1868, dx=-3, dy=4),
        place(blank(*a4), 0, 1868, dx=-3, sides_only=True),
        place(invoice_page2(), -0.5, 1868, dx=4, dy=-2),
        place(blank(*a4), 0, 1868, dx=4, sides_only=True),
        place(receipt(), 1.6, mm(178) + mm(16), dx=-60),
        place(blank(mm(80), mm(178)), 0, mm(178) + mm(16), dx=-60, sides_only=True),
        place(card_front(), -2.2, mm(73), dx=25),
        place(card_back(), 2.2, mm(73), dx=-25),
    ]
    for i, im in enumerate(pages, 1):
        im.save(os.path.join(out, f"p{i:02d}.jpg"), quality=88, dpi=(DPI, DPI))
    print(f"{len(pages)} pages in {out}")


if __name__ == "__main__":
    main()
