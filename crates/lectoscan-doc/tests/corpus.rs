//! A stack of made-up sheets, each a little different: every size from card to A4, papers from
//! white to blue, straight and askew, middle and side of the feeder. Two rules hold for all of
//! them: cutting never takes a part of the text, and the text recognition finds the words that
//! were printed. Everything comes from a fixed seed, so a failure names a sheet that fails again.
//!
//! Drawn with the test page generator's fonts, at 200 dpi.

use image::{Rgb, RgbImage, imageops};
use lectoscan_doc::crop::{crop_image, paper_cut};

#[allow(dead_code)]
#[path = "../../../tools/lectoscan-cli/examples/test-pages/draw.rs"]
mod draw;
use draw::{Anchor, Canvas, Color, Face, Fonts};

const DPI: u16 = 200;
/// The feeder is a little wider than A4.
const FEEDER: u32 = 1728;

fn mm(v: f32) -> f32 {
    v * f32::from(DPI) / 25.4
}

/// Small seeded generator (SplitMix64).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn pick<'a, T>(&mut self, list: &'a [T]) -> &'a T {
        &list[(self.next() % list.len() as u64) as usize]
    }

    fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (self.next() % 10_000) as f32 / 10_000.0 * (high - low)
    }
}

const WORDS: [&str; 40] = [
    "Rechnung",
    "Lieferung",
    "Zahlung",
    "Straße",
    "Größe",
    "Menge",
    "Betrag",
    "Kunde",
    "Vertrag",
    "Nummer",
    "Datum",
    "Bestellung",
    "Monat",
    "Januar",
    "Oktober",
    "Fenster",
    "Wohnung",
    "Garten",
    "Schule",
    "Anmeldung",
    "Termin",
    "Bahnhof",
    "Werkstatt",
    "Prüfung",
    "Gebühr",
    "Antrag",
    "Unterlagen",
    "Rückseite",
    "Beispiel",
    "Musterstadt",
    "Hinweis",
    "Angebot",
    "Artikel",
    "Versand",
    "Konto",
    "Summe",
    "Steuer",
    "Leistung",
    "Technik",
    "Papier",
];

/// Width and height in millimetres.
const SIZES: [(&str, f32, f32); 6] = [
    ("A4", 210.0, 297.0),
    ("A5", 148.0, 210.0),
    ("A6", 105.0, 148.0),
    ("DL", 210.0, 99.0),
    ("receipt", 80.0, 170.0),
    ("card", 85.0, 55.0),
];

const PAPERS: [Color; 5] = [
    [250, 249, 245],
    [246, 240, 222],
    [252, 246, 170],
    [205, 222, 240],
    [222, 221, 218],
];

struct Sheet {
    name: String,
    scan: RgbImage,
    /// The corners of the printed part, in pixels of the scan.
    print: [(f32, f32); 4],
    /// The paper's size in pixels and its turn in degrees (positive: clockwise).
    size: (f32, f32),
    turn: f32,
    /// How light the paper is; the feeder is 236 to 243.
    light: f32,
    words: Vec<&'static str>,
}

/// Prints words up to 5 mm from the edges; the words, and the box around them.
fn print(
    fonts: &Fonts,
    rng: &mut Rng,
    (w, h): (f32, f32),
    paper: Color,
) -> (Canvas, Vec<&'static str>, [f32; 4]) {
    let mut c = Canvas::new(w as u32, h as u32, paper);
    let px = rng.between(9.0, 13.0) * f32::from(DPI) / 72.0;
    let face = Face::new(
        if rng.next().is_multiple_of(4) {
            &fonts.bold
        } else {
            &fonts.regular
        },
        px,
    );
    let gap = face.width(" ");
    let (left, right) = (mm(5.0), w - mm(5.0));
    let mut words = Vec::new();
    let mut y = mm(5.0);
    let mut bottom = y;
    let mut wide = left;
    while y + px * 1.3 < h - mm(5.0) {
        let mut x = left;
        loop {
            let word = rng.pick(&WORDS);
            let end = x + face.width(word);
            if end > right {
                break;
            }
            c.text(x, y, word, face, [30, 31, 36], Anchor::LeftTop);
            words.push(*word);
            wide = wide.max(end);
            x = end + gap;
        }
        bottom = y + px * 1.1;
        y += px * 1.6;
    }
    (c, words, [left, mm(5.0), wide, bottom])
}

/// The sheet on the light grey feeder as the scanner sends it: a thin shadow line around it, the
/// glow in front of it, a little blur and noise.
fn sheet(fonts: &Fonts, seed: u64) -> Sheet {
    let mut rng = Rng(seed);
    let (kind, w, h) = SIZES[(seed % SIZES.len() as u64) as usize];
    let paper = *rng.pick(&PAPERS);
    let [r, g, b] = paper.map(f32::from);
    let light = 0.213 * r + 0.715 * g + 0.072 * b;
    let (w, h) = (mm(w).round(), mm(h).round());
    let (page, words, print) = print(fonts, &mut rng, (w, h), paper);
    let mut page = page.img;
    for (x, y, p) in page.enumerate_pixels_mut() {
        let edge = x.min(y).min(w as u32 - 1 - x).min(h as u32 - 1 - y);
        if edge < 3 {
            *p = Rgb([184, 184, 188]);
        }
    }
    // the guides keep a wide sheet straight; a small one may lie anywhere
    let free = FEEDER as f32 - w;
    let turn = if free < 100.0 {
        rng.between(-0.4, 0.4)
    } else {
        rng.between(-4.0, 4.0)
    };
    let (sin, cos) = turn.to_radians().sin_cos();
    let room = (free - h * sin.abs() - 20.0).max(0.0) / 2.0;
    let length = (w * sin.abs() + h * cos + mm(16.0)) as u32;
    let cx = FEEDER as f32 / 2.0 + rng.between(-room, room);
    let cy = length as f32 / 2.0;
    let mut scan = RgbImage::from_fn(FEEDER, length, |x, y| {
        let feeder = 236.0 + (x * 7 / FEEDER) as f32;
        let (ox, oy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
        let u = ox * cos + oy * sin + w / 2.0;
        let v = -ox * sin + oy * cos + h / 2.0;
        // the scanner's bright glow right in front of the leading edge
        let feeder = if (-mm(2.0)..0.0).contains(&v) && (0.0..w).contains(&u) {
            feeder + 10.0
        } else {
            feeder
        };
        if u < 0.0 || v < 0.0 || u >= w || v >= h {
            return Rgb([feeder as u8; 3]);
        }
        imageops::sample_bilinear(&page, (u / w).min(1.0), (v / h).min(1.0))
            .unwrap_or(Rgb([feeder as u8; 3]))
    });
    scan = imageops::blur(&scan, 0.5);
    for p in scan.pixels_mut() {
        let n = (rng.next() % 5) as i16 - 2;
        p.0 = p.0.map(|c| (i16::from(c) + n).clamp(0, 255) as u8);
    }
    let [l, t, r, b] = print;
    let corners = [(l, t), (r, t), (l, b), (r, b)].map(|(u, v)| {
        let (du, dv) = (u - w / 2.0, v - h / 2.0);
        (cx + du * cos - dv * sin, cy + du * sin + dv * cos)
    });
    Sheet {
        name: format!("sheet {seed} ({kind}, turned {turn:.1})"),
        scan,
        print: corners,
        size: (w, h),
        turn,
        light,
        words,
    }
}

/// Runs `f` for every seed, several side by side; what it finds wrong.
fn each(seeds: std::ops::Range<u64>, f: impl Fn(&Sheet) -> Vec<String> + Sync) -> Vec<String> {
    let fonts = Fonts::load();
    let next = std::sync::atomic::AtomicU64::new(seeds.start);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    std::thread::scope(|s| {
        let jobs: Vec<_> = (0..threads.clamp(1, 4))
            .map(|_| {
                s.spawn(|| {
                    let mut wrong = Vec::new();
                    loop {
                        let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if seed >= seeds.end {
                            return wrong;
                        }
                        let sheet = sheet(&fonts, seed);
                        let found = f(&sheet);
                        wrong.extend(found.iter().map(|w| format!("{}: {w}", sheet.name)));
                    }
                })
            })
            .collect();
        jobs.into_iter()
            .flat_map(|j| j.join().expect("no sheet crashes"))
            .collect()
    })
}

#[test]
fn cutting_never_takes_a_part_of_the_text() {
    let uncut = std::sync::atomic::AtomicUsize::new(0);
    let wrong = each(0..48, |s| {
        let Some(p) = paper_cut(&s.scan) else {
            // nothing is lost; paper darker than the feeder (blue, grey) is left whole in doubt
            if s.light > 233.0 {
                return vec!["light paper not cut".into()];
            }
            uncut.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return Vec::new();
        };
        let mut wrong = Vec::new();
        let (sin, cos) = p.angle.to_radians().sin_cos();
        for (x, y) in s.print {
            let (dx, dy) = (x - p.cx, y - p.cy);
            let (u, v) = (dx * cos + dy * sin, -dx * sin + dy * cos);
            if u.abs() > p.width / 2.0 || v.abs() > p.height / 2.0 {
                wrong.push(format!("text cut off: {p:?}"));
            }
        }
        let off = (p.width - s.size.0).abs().max((p.height - s.size.1).abs());
        // askew, 3 mm of the feeder stay on every side; beside paper as light as the feeder a
        // strip of it may stay, which is better than cutting into the paper
        let most = if (233.0..247.0).contains(&s.light) {
            30.0
        } else if s.light <= 233.0 {
            // darker than the feeder: up to 4 mm more on one side
            12.0
        } else {
            8.0
        };
        if off > mm(most) {
            wrong.push(format!("{:.1} mm off in size", off / mm(1.0)));
        }
        if (p.angle - s.turn).abs() > 0.4 {
            wrong.push(format!("found turned {:.1}", p.angle));
        }
        wrong
    });
    assert!(wrong.is_empty(), "{wrong:#?}");
    let uncut = uncut.into_inner();
    assert!(uncut <= 1, "{uncut} of 19 darker sheets not cut");
}

/// There is a text recognition (Windows and macOS have their own).
fn ocr_available() -> bool {
    let there = lectoscan_doc::ocr::available();
    if !there {
        eprintln!("no text recognition: skipped");
    }
    there
}

#[test]
fn the_printed_words_are_found_on_every_sheet() {
    if !ocr_available() {
        return;
    }
    let wrong = each(100..118, |s| {
        let cut = crop_image(&s.scan);
        let page = cut.as_ref().unwrap_or(&s.scan);
        let jpeg = lectoscan_doc::page::encode_rgb(page, 85).unwrap();
        let read = lectoscan_doc::read_text(&jpeg, 0, DPI).unwrap().unwrap();
        let mut left: Vec<&str> = read
            .iter()
            .flat_map(|l| l.words.iter().map(|w| w.text.as_str()))
            .collect();
        let missing: Vec<&str> = s
            .words
            .iter()
            .filter(|w| match left.iter().position(|r| r == *w) {
                Some(at) => {
                    left.swap_remove(at);
                    false
                }
                None => true,
            })
            .copied()
            .collect();
        // one word in twenty; Apple's recognition misses a few more of the small ones
        let most = if cfg!(target_os = "macos") { 8 } else { 5 };
        if missing.len() * 100 > s.words.len() * most {
            vec![format!(
                "{} of {} words not read: {missing:?}",
                missing.len(),
                s.words.len()
            )]
        } else {
            Vec::new()
        }
    });
    assert!(wrong.is_empty(), "{wrong:#?}");
}
