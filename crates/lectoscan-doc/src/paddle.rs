//! A second text recognition: the PaddleOCR models (PP-OCRv5), run inside this program.
//!
//! Off until [`use_models`] names a folder with two ONNX files: [`DETECTOR`] finds the lines of
//! text on a page, [`RECOGNIZER`] reads one line at a time. Both are run with RTen, which is Rust
//! throughout: no Python, no library to install. The characters a recogniser knows are stored in
//! its file, so one for another script (Cyrillic, Greek) takes the place of the Latin one.
//!
//! Slower than Tesseract, and better where Tesseract is weak: tables, coloured cells, receipts,
//! faint print. It only reads: which way up a page is stays with [`crate::orient`].

use std::collections::BTreeMap;
use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::Path;
use std::sync::{Arc, Mutex, RwLock};

use image::{GrayImage, imageops};
use rayon::prelude::*;
use rten::Model;
use rten_tensor::NdTensor;
use rten_tensor::prelude::*;

use crate::ocr::{OcrError, TextLine, TextWord, tighten};

/// The model that finds the lines, in the models folder.
pub const DETECTOR: &str = "det.onnx";
/// The model that reads a line, in the models folder.
pub const RECOGNIZER: &str = "rec.onnx";

/// The lines are looked for on the page scaled down to this many pixels: A4 at about 200 dpi.
/// By the area and not the longer side, so that a long receipt keeps its small print.
const FIND_PIXELS: f32 = 2400.0 * 1700.0;
/// The detector takes sides that are multiples of this.
const FIND_STEP: u32 = 32;
/// A pixel belongs to text from this probability on; a line counts from this average on.
const TEXT_PIXEL: f32 = 0.3;
const TEXT_LINE: f32 = 0.6;
/// The detector marks the core of a line; the line is larger by its area times this through its
/// outline (as PaddleOCR does it).
const GROW: f32 = 1.6;
/// Height of a line for the recogniser.
const LINE_HEIGHT: u32 = 48;
/// The widest line handed over, in pixels of that height.
const LINE_MAX_WIDTH: f32 = 6000.0;
/// A line read with less confidence is left out (a pattern, a signature), and so is a word.
const MIN_LINE: f32 = 0.5;
const MIN_WORD: f32 = 0.3;
/// A line this much taller than wide runs sideways: not read.
const SIDEWAYS: f32 = 1.8;

/// The models in use; `None`: the system's text recognition reads.
static ENGINE: RwLock<Option<Arc<Engine>>> = RwLock::new(None);

/// Reads text with the models in `dir` from now on, for the whole program. An error says which
/// file is missing or unusable; the text recognition used so far then stays.
pub fn use_models(dir: &Path) -> Result<(), String> {
    let engine = Engine::load(dir)?;
    *ENGINE.write().unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(engine));
    Ok(())
}

/// Reads with the system's text recognition again and lets go of the models.
pub fn stop() {
    *ENGINE.write().unwrap_or_else(|p| p.into_inner()) = None;
}

/// Whether the models are in use (see [`use_models`]).
pub fn in_use() -> bool {
    ENGINE.read().unwrap_or_else(|p| p.into_inner()).is_some()
}

/// The lines on `img`, if the models are in use (see [`use_models`]).
pub(crate) fn lines(img: &GrayImage) -> Option<Result<Vec<TextLine>, OcrError>> {
    let engine = ENGINE.read().unwrap_or_else(|p| p.into_inner()).clone()?;
    Some(engine.lines(img))
}

/// The two models, loaded.
struct Engine {
    find: Model,
    read: Model,
    /// What the recogniser's outputs from 1 on stand for (0: nothing).
    characters: Vec<String>,
    /// One page at a time: a reading uses all processor cores and up to 700 MB.
    turn: Mutex<()>,
    /// The pages read last: the first page's text gives the file name before it goes into the PDF.
    known: Mutex<Known>,
}

/// The text of the last few pictures, only in memory and gone with the models.
#[derive(Default)]
struct Known(VecDeque<(u64, Vec<TextLine>)>);

impl Known {
    /// Pictures remembered.
    const MOST: usize = 4;

    /// Tells pictures apart by their size and every pixel.
    fn key(img: &GrayImage) -> u64 {
        let mut h = DefaultHasher::new();
        img.dimensions().hash(&mut h);
        img.as_raw().hash(&mut h);
        h.finish()
    }

    fn get(&self, key: u64) -> Option<Vec<TextLine>> {
        self.0.iter().find(|k| k.0 == key).map(|k| k.1.clone())
    }

    fn keep(&mut self, key: u64, lines: &[TextLine]) {
        if self.0.len() == Self::MOST {
            self.0.pop_front();
        }
        self.0.push_back((key, lines.to_vec()));
    }
}

/// A line of text on the page: its middle, the direction it runs in (length 1) and its size.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Strip {
    x: f32,
    y: f32,
    along: (f32, f32),
    width: f32,
    height: f32,
}

/// A word read in a line, from and to which of the recogniser's steps it reaches.
#[derive(Debug, Clone, PartialEq)]
struct Piece {
    text: String,
    from: usize,
    to: usize,
}

impl Engine {
    fn load(dir: &Path) -> Result<Self, String> {
        let file = |name: &str| {
            std::fs::read(dir.join(name)).map_err(|e| format!("{}: {e}", dir.join(name).display()))
        };
        let model = |name: &str, data: Vec<u8>| {
            Model::load(data).map_err(|e| format!("{}: {e}", dir.join(name).display()))
        };
        let read = file(RECOGNIZER)?;
        let characters = characters(&read).ok_or_else(|| {
            format!(
                "{}: no list of characters in it",
                dir.join(RECOGNIZER).display()
            )
        })?;
        Ok(Self {
            find: model(DETECTOR, file(DETECTOR)?)?,
            read: model(RECOGNIZER, read)?,
            characters,
            turn: Mutex::new(()),
            known: Mutex::default(),
        })
    }

    fn lines(&self, img: &GrayImage) -> Result<Vec<TextLine>, OcrError> {
        let _turn = self.turn.lock().unwrap_or_else(|p| p.into_inner());
        let known = || self.known.lock().unwrap_or_else(|p| p.into_inner());
        let key = Known::key(img);
        if let Some(lines) = known().get(key) {
            return Ok(lines);
        }
        let strips = self.strips(img)?;
        let read: Vec<Result<TextLine, OcrError>> =
            rten::thread_pool().run(|| strips.par_iter().map(|s| self.words(img, s)).collect());
        let mut lines = Vec::with_capacity(read.len());
        for line in read {
            let line = line?;
            if !line.words.is_empty() {
                lines.push(line);
            }
        }
        let lines = in_reading_order(lines);
        known().keep(key, &lines);
        Ok(lines)
    }

    /// Where the lines of text are.
    fn strips(&self, img: &GrayImage) -> Result<Vec<Strip>, OcrError> {
        let (w, h) = img.dimensions();
        if w == 0 || h == 0 {
            return Ok(Vec::new());
        }
        let scale = (FIND_PIXELS / (w as f32 * h as f32)).sqrt().min(1.0);
        let side =
            |v: u32| ((v as f32 * scale / FIND_STEP as f32).round() as u32).max(1) * FIND_STEP;
        let (sw, sh) = (side(w), side(h));
        let small = imageops::resize(img, sw, sh, imageops::FilterType::Triangle);
        let map: NdTensor<f32, 4> = run(&self.find, &small)?;
        if map.shape() != [1, 1, sh as usize, sw as usize] {
            return Err(OcrError::Ocr("the detector's answer does not fit".into()));
        }
        let (kx, ky) = (w as f32 / sw as f32, h as f32 / sh as f32);
        Ok(marked(&map.to_vec(), sw as usize)
            .into_iter()
            .map(|s| Strip {
                x: s.x * kx,
                y: s.y * ky,
                along: s.along,
                width: s.width * kx,
                height: s.height * ky,
            })
            .filter(|s| s.height < SIDEWAYS * s.width)
            .collect())
    }

    /// The words in the line `strip`, with their boxes on the page.
    fn words(&self, img: &GrayImage, strip: &Strip) -> Result<TextLine, OcrError> {
        let out: NdTensor<f32, 3> = run(&self.read, &cut_out(img, strip))?;
        let [_, steps, classes] = out.shape();
        // the recogniser knows its characters, the empty step and the space
        if classes < self.characters.len() + 1 || steps == 0 {
            return Err(OcrError::Ocr("the recogniser's answer does not fit".into()));
        }
        let step = strip.width / steps as f32;
        let words = whole_numbers(pieces(&out.to_vec(), classes, &self.characters))
            .into_iter()
            .map(|p| {
                let from = p.from as f32 * step - strip.width / 2.0;
                let to = (p.to + 1) as f32 * step - strip.width / 2.0;
                let middle = f32::midpoint(from, to);
                let (x, y) = (
                    strip.x + middle * strip.along.0,
                    strip.y + middle * strip.along.1,
                );
                let (left, top, width, height) = tighten(
                    img,
                    (
                        x - (to - from) / 2.0,
                        y - strip.height / 2.0,
                        to - from,
                        strip.height,
                    ),
                );
                TextWord {
                    text: p.text,
                    left,
                    top,
                    width,
                    height,
                }
            })
            .collect();
        Ok(TextLine { words })
    }
}

/// The widest gap inside a number, in the recogniser's steps (a sixth of the line's height each).
const NUMBER_GAP: usize = 2;

/// Runs a model with one picture as input: three equal colour planes from -1 to 1.
fn run<const N: usize>(model: &Model, img: &GrayImage) -> Result<NdTensor<f32, N>, OcrError> {
    let plane: Vec<f32> = img
        .as_raw()
        .iter()
        .map(|&v| f32::from(v) / 127.5 - 1.0)
        .collect();
    let input = NdTensor::from_data(
        [1, 3, img.height() as usize, img.width() as usize],
        plane.repeat(3),
    );
    let failed = |e: &dyn std::fmt::Display| OcrError::Ocr(e.to_string());
    model
        .run_one(input.view().into(), None)
        .map_err(|e| failed(&e))?
        .try_into()
        .map_err(|e| failed(&e))
}

/// The lines marked in the detector's `map` (a probability per pixel, `width` pixels per row).
fn marked(map: &[f32], width: usize) -> Vec<Strip> {
    let height = map.len() / width.max(1);
    let mut seen = vec![false; map.len()];
    let mut open = Vec::new();
    let mut out = Vec::new();
    for start in 0..map.len() {
        if seen[start] || map[start] <= TEXT_PIXEL {
            continue;
        }
        // everything connected with this pixel: its rows from their first to their last pixel
        let mut rows = BTreeMap::<usize, (usize, usize)>::new();
        let (mut sum, mut count) = (0.0f32, 0usize);
        seen[start] = true;
        open.push(start);
        while let Some(i) = open.pop() {
            let (x, y) = (i % width, i / width);
            sum += map[i];
            count += 1;
            let row = rows.entry(y).or_insert((x, x));
            *row = (row.0.min(x), row.1.max(x));
            for ny in y.saturating_sub(1)..=(y + 1).min(height - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                    let n = ny * width + nx;
                    if !seen[n] && map[n] > TEXT_PIXEL {
                        seen[n] = true;
                        open.push(n);
                    }
                }
            }
        }
        if sum / count as f32 >= TEXT_LINE
            && let Some(s) = smallest_box(&rows)
            && s.width.min(s.height) >= 3.0
        {
            let grow = s.width * s.height * GROW / (s.width + s.height);
            out.push(Strip {
                width: s.width + grow,
                height: s.height + grow,
                ..s
            });
        }
    }
    out
}

/// The smallest box around the pixels in `rows` (first and last pixel of each row), turned as
/// it fits best and running from left to right.
fn smallest_box(rows: &BTreeMap<usize, (usize, usize)>) -> Option<Strip> {
    let mut points: Vec<(f32, f32)> = rows
        .iter()
        .flat_map(|(&y, &(a, b))| {
            let (y, a, b) = (y as f32, a as f32, b as f32 + 1.0);
            [(a, y), (a, y + 1.0), (b, y), (b, y + 1.0)]
        })
        .collect();
    points.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    points.dedup();
    let mut hull = half_hull(points.iter());
    hull.extend(half_hull(points.iter().rev()));
    let mut best: Option<Strip> = None;
    for (i, a) in hull.iter().enumerate() {
        // one side of the smallest box lies on a side of the hull
        let b = hull[(i + 1) % hull.len()];
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        let mut u = ((b.0 - a.0) / length, (b.1 - a.1) / length);
        if u.0.abs() < u.1.abs() {
            u = (u.1, -u.0);
        }
        if u.0 < 0.0 {
            u = (-u.0, -u.1);
        }
        let (mut along, mut across) = ((f32::MAX, f32::MIN), (f32::MAX, f32::MIN));
        for p in &hull {
            let (s, t) = (p.0 * u.0 + p.1 * u.1, p.1 * u.0 - p.0 * u.1);
            along = (along.0.min(s), along.1.max(s));
            across = (across.0.min(t), across.1.max(t));
        }
        let (w, h) = (along.1 - along.0, across.1 - across.0);
        if best.is_none_or(|b| w * h < b.width * b.height) {
            let (s, t) = (
                f32::midpoint(along.0, along.1),
                f32::midpoint(across.0, across.1),
            );
            best = Some(Strip {
                x: s * u.0 - t * u.1,
                y: s * u.1 + t * u.0,
                along: u,
                width: w,
                height: h,
            });
        }
    }
    best
}

/// One half of the outline around `points`, which are sorted (forwards the one half, backwards
/// the other); the last point belongs to the other half.
fn half_hull<'a>(points: impl Iterator<Item = &'a (f32, f32)>) -> Vec<(f32, f32)> {
    let mut out: Vec<(f32, f32)> = Vec::new();
    for &p in points {
        while let [.., a, b] = out[..]
            && (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0) <= 0.0
        {
            out.pop();
        }
        out.push(p);
    }
    out.pop();
    out
}

/// The line `strip` cut out of the page, straight and [`LINE_HEIGHT`] tall.
fn cut_out(img: &GrayImage, strip: &Strip) -> GrayImage {
    let ky = strip.height / LINE_HEIGHT as f32;
    let width = (strip.width / ky).round().clamp(16.0, LINE_MAX_WIDTH);
    let kx = strip.width / width;
    let (iw, ih) = (img.width() as usize, img.height() as usize);
    let raw = img.as_raw();
    let at = |x: f32, y: f32| {
        let (x, y) = (x.clamp(0.0, (iw - 1) as f32), y.clamp(0.0, (ih - 1) as f32));
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(iw - 1), (y0 + 1).min(ih - 1));
        let (fx, fy) = (x.fract(), y.fract());
        let v = |x: usize, y: usize| f32::from(raw[y * iw + x]);
        (v(x0, y0) * (1.0 - fx) + v(x1, y0) * fx) * (1.0 - fy)
            + (v(x0, y1) * (1.0 - fx) + v(x1, y1) * fx) * fy
    };
    // the average of what one pixel of the line covers on the page
    let n = ky.ceil().clamp(1.0, 4.0) as u32;
    let part = |i: u32| (i as f32 + 0.5) / n as f32;
    GrayImage::from_fn(width as u32, LINE_HEIGHT, |x, y| {
        let mut sum = 0.0;
        for j in 0..n {
            for i in 0..n {
                let s = (x as f32 + part(i)) * kx - strip.width / 2.0;
                let t = (y as f32 + part(j)) * ky - strip.height / 2.0;
                let (ux, uy) = strip.along;
                sum += at(
                    strip.x + s * ux - t * uy - 0.5,
                    strip.y + s * uy + t * ux - 0.5,
                );
            }
        }
        image::Luma([(sum / (n * n) as f32).round() as u8])
    })
}

/// The words in the recogniser's answer: per step one probability for "nothing" (0), for each of
/// the `characters` and for the space after them. The same character in steps next to each
/// other is one character. Nothing if the line was read with too little confidence.
fn pieces(answer: &[f32], classes: usize, characters: &[String]) -> Vec<Piece> {
    let mut words: Vec<(Piece, f32, f32)> = Vec::new();
    let (mut last, mut open) = (0, false);
    for (step, row) in answer.chunks_exact(classes).enumerate() {
        let (class, sure) =
            row.iter().enumerate().fold(
                (0, f32::MIN),
                |best, (i, &v)| {
                    if v > best.1 { (i, v) } else { best }
                },
            );
        if class != 0 && class == last {
            if open && let Some((word, ..)) = words.last_mut() {
                word.to = step;
            }
        } else if class != 0 {
            let c = characters.get(class - 1).map_or(" ", String::as_str);
            if c.trim().is_empty() {
                open = false;
            } else if open && let Some((word, sum, n)) = words.last_mut() {
                word.text.push_str(c);
                word.to = step;
                *sum += sure;
                *n += 1.0;
            } else {
                let word = Piece {
                    text: c.to_owned(),
                    from: step,
                    to: step,
                };
                words.push((word, sure, 1.0));
                open = true;
            }
        }
        last = class;
    }
    let (sum, n) = words
        .iter()
        .fold((0.0, 0.0), |(s, n), w| (s + w.1, n + w.2));
    if sum < MIN_LINE * n {
        return Vec::new();
    }
    words
        .into_iter()
        .filter(|(_, sum, n)| *sum >= MIN_WORD * n)
        .map(|(word, ..)| word)
        .collect()
}

/// Joins amounts and dates the recogniser took apart: on receipts, whose characters all have the
/// same width, it takes the room after a comma or full stop for a space (`640, 00`,
/// `17. 11. 2026`). The width of the gap does not tell the two apart, the numbers' form does.
fn whole_numbers(words: Vec<Piece>) -> Vec<Piece> {
    let near = |a: &Piece, b: &Piece| b.from.saturating_sub(a.to + 1) <= NUMBER_GAP;
    let mut out: Vec<Piece> = Vec::with_capacity(words.len());
    let mut rest = words.into_iter().peekable();
    while let Some(mut word) = rest.next() {
        // a list of numbers (`10, 20, 30`) is no amount
        let listed = out.last().is_some_and(|p| is_whole(&p.text));
        if let Some(next) = rest.peek()
            && near(&word, next)
            && !listed
            && is_whole(&word.text)
            && is_cents(&next.text)
        {
            word.text.push_str(&next.text);
            word.to = next.to;
            rest.next();
        }
        out.push(word);
    }
    let mut i = 0;
    while i < out.len() {
        // a date is in two or three parts
        for n in [3, 2] {
            let Some(parts) = out.get(i..i + n) else {
                continue;
            };
            let text: String = parts.iter().map(|p| p.text.as_str()).collect();
            if parts.windows(2).all(|p| near(&p[0], &p[1])) && is_date(&text) {
                out[i].to = out[i + n - 1].to;
                out[i].text = text;
                out.drain(i + 1..i + n);
                break;
            }
        }
        i += 1;
    }
    out
}

/// An amount's part before the cents, with its comma: `640,`, `1.482,`.
fn is_whole(text: &str) -> bool {
    text.strip_suffix(',').is_some_and(|t| {
        let t = t.trim_start_matches(['-', '+']);
        t.starts_with(|c: char| c.is_ascii_digit())
            && t.chars().all(|c| c.is_ascii_digit() || c == '.')
    })
}

/// Two digits, and after them no more of a number: `00`, `00C`.
fn is_cents(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() >= 2
        && b[..2].iter().all(u8::is_ascii_digit)
        && b.get(2)
            .is_none_or(|c| !c.is_ascii_digit() && !matches!(c, b',' | b'.' | b':' | b'/' | b'-'))
}

/// A day, month and year: `17.11.2026`.
fn is_date(text: &str) -> bool {
    let mut parts = text.split('.');
    let mut number = |longest: usize| {
        parts
            .next()
            .filter(|p| p.len() <= longest && p.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|p| p.parse::<u16>().ok())
    };
    let (day, month, year) = (number(2), number(2), number(4));
    parts.next().is_none()
        && day.is_some_and(|d| (1..=31).contains(&d))
        && month.is_some_and(|m| (1..=12).contains(&m))
        && year.is_some_and(|y| (1900..2100).contains(&y))
}

/// Where a line lies: left, top, right, bottom.
fn extent(line: &TextLine) -> [f32; 4] {
    line.words.iter().fold(
        [f32::MAX, f32::MAX, f32::MIN, f32::MIN],
        |[l, t, r, b], w| {
            [
                l.min(w.left),
                t.min(w.top),
                r.max(w.left + w.width),
                b.max(w.top + w.height),
            ]
        },
    )
}

/// The lines in the order they are read: columns of running text one after the other, all else
/// from top to bottom (see [`row_by_row`]).
fn in_reading_order(mut lines: Vec<TextLine>) -> Vec<TextLine> {
    lines.sort_by(|a, b| extent(a)[1].total_cmp(&extent(b)[1]));
    let Some((run, edge)) = columns(&lines) else {
        return row_by_row(lines);
    };
    let below = lines.split_off(run.end);
    let (left, right): (Vec<_>, Vec<_>) = lines
        .split_off(run.start)
        .into_iter()
        .partition(|l| extent(l)[2] <= edge);
    let mut out = in_reading_order(lines);
    out.extend(row_by_row(left));
    // a third column
    out.extend(in_reading_order(right));
    out.extend(in_reading_order(below));
    out
}

/// Fewest lines a column of running text has.
const COLUMN_LINES: usize = 4;

/// The longest run of `lines` (sorted from top to bottom) that stand in columns of running text,
/// and the right edge of the first column. Running text: on both sides of the gap most lines
/// fill their column. The cells of a table do not, they belong together row by row.
fn columns(lines: &[TextLine]) -> Option<(std::ops::Range<usize>, f32)> {
    let boxes: Vec<[f32; 4]> = lines.iter().map(extent).collect();
    let fills = |side: &[[f32; 4]]| {
        let from = side.iter().map(|b| b[0]).fold(f32::MAX, f32::min);
        let to = side.iter().map(|b| b[2]).fold(f32::MIN, f32::max);
        // eight times as wide as tall: a line of words, not an amount
        let full = |b: &&[f32; 4]| {
            let width = b[2] - b[0];
            width > 0.7 * (to - from) && width > 8.0 * (b[3] - b[1])
        };
        side.len() >= COLUMN_LINES && side.iter().filter(full).count() * 3 >= side.len() * 2
    };
    let mut best: Option<(std::ops::Range<usize>, f32)> = None;
    for edge in boxes.iter().map(|b| b[2]) {
        let mut start = 0;
        for end in 0..=boxes.len() {
            // a line across the gap ends the run, and so does a stretch of empty paper
            let across = end < boxes.len() && boxes[end][0] <= edge && boxes[end][2] > edge;
            let apart = end > start && end < boxes.len() && {
                let (above, b) = (boxes[end - 1], boxes[end]);
                b[1] - above[3] > 3.0 * (above[3] - above[1])
            };
            if end < boxes.len() && !across && !apart {
                continue;
            }
            let run = start..end;
            start = if across { end + 1 } else { end };
            if best.as_ref().is_some_and(|(b, _)| b.len() >= run.len()) {
                continue;
            }
            let (left, right): (Vec<_>, Vec<_>) =
                boxes[run.clone()].iter().partition(|b| b[2] <= edge);
            if fills(&left) && fills(&right) {
                best = Some((run, edge));
            }
        }
    }
    best
}

/// The lines (sorted from top to bottom) row by row, those side by side from left to right, as
/// a table is read. Pieces of one line that stand close together become one line.
fn row_by_row(lines: Vec<TextLine>) -> Vec<TextLine> {
    let mut rows: Vec<Vec<TextLine>> = Vec::new();
    for line in lines {
        let [left, top, _, bottom] = extent(&line);
        // the row whose nearest piece to the left or right shares most of this line's height
        let row = rows.iter_mut().rev().take(8).find(|row| {
            row.iter()
                .min_by(|a, b| {
                    let away = |l: &TextLine| (extent(l)[0] - left).abs();
                    away(a).total_cmp(&away(b))
                })
                .is_some_and(|near| {
                    let [_, t, _, b] = extent(near);
                    let shared = bottom.min(b) - top.max(t);
                    shared > 0.5 * (bottom - top).min(b - t)
                })
        });
        match row {
            Some(row) => row.push(line),
            None => rows.push(vec![line]),
        }
    }
    let mut out: Vec<TextLine> = Vec::new();
    for mut row in rows {
        row.sort_by(|a, b| extent(a)[0].total_cmp(&extent(b)[0]));
        let first = out.len();
        for line in row {
            let [left, top, _, bottom] = extent(&line);
            if out.len() > first
                && let Some(before) = out.last_mut()
                && left - extent(before)[2] < bottom - top
            {
                before.words.extend(line.words);
            } else {
                out.push(line);
            }
        }
    }
    out
}

/// The characters a recogniser knows, one per line under `character` in the notes of its ONNX
/// file; `None` if there are none.
fn characters(model: &[u8]) -> Option<Vec<String>> {
    // ModelProto.metadata_props = 14, each with key = 1 and value = 2
    let list = fields(model)
        .filter(|(number, _)| *number == 14)
        .find_map(|(_, entry)| {
            let of = |wanted| fields(entry).find(|(n, _)| *n == wanted).map(|(_, v)| v);
            (of(1)? == b"character").then(|| of(2)).flatten()
        })?;
    let list: Vec<String> = std::str::from_utf8(list)
        .ok()?
        .trim_end_matches('\n')
        .split('\n')
        .map(str::to_owned)
        .collect();
    (list.len() > 1).then_some(list)
}

/// The fields of a Protocol Buffers message that hold bytes, with their numbers; ends at the
/// first thing that is none.
fn fields(mut data: &[u8]) -> impl Iterator<Item = (u64, &[u8])> {
    fn number(data: &mut &[u8]) -> Option<u64> {
        let mut out = 0u64;
        for shift in (0..64).step_by(7) {
            let (&byte, rest) = data.split_first()?;
            *data = rest;
            out |= u64::from(byte & 0x7f) << shift;
            if byte < 0x80 {
                return Some(out);
            }
        }
        None
    }
    std::iter::from_fn(move || {
        loop {
            let key = number(&mut data)?;
            let length = match key & 7 {
                0 => {
                    number(&mut data)?;
                    continue;
                }
                1 => 8,
                2 => usize::try_from(number(&mut data)?).ok()?,
                5 => 4,
                _ => return None,
            };
            let (value, rest) = data.split_at_checked(length)?;
            data = rest;
            if key & 7 == 2 {
                return Some((key >> 3, value));
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_pictures_are_known_again() {
        let picture = |v: u8| GrayImage::from_pixel(4, 2, image::Luma([v]));
        let mut known = Known::default();
        for v in 0..=4 {
            let key = Known::key(&picture(v));
            assert!(known.get(key).is_none());
            known.keep(key, &[TextLine { words: Vec::new() }]);
        }
        assert!(
            known.get(Known::key(&picture(0))).is_none(),
            "the oldest went"
        );
        assert_eq!(known.get(Known::key(&picture(4))).map(|l| l.len()), Some(1));
        let turned = GrayImage::from_pixel(2, 4, image::Luma([4]));
        assert!(known.get(Known::key(&turned)).is_none());
    }

    /// `text` as read: a word per part, `gap` steps between them.
    fn read(text: &str, gap: usize) -> Vec<Piece> {
        let mut at = 0;
        text.split(' ')
            .map(|w| {
                let from = at;
                let to = from + 2 * w.chars().count() - 1;
                at = to + 1 + gap;
                Piece {
                    text: w.to_owned(),
                    from,
                    to,
                }
            })
            .collect()
    }

    fn whole(text: &str, gap: usize) -> String {
        let words: Vec<String> = whole_numbers(read(text, gap))
            .into_iter()
            .map(|p| p.text)
            .collect();
        words.join(" ")
    }

    #[test]
    fn amounts_and_dates_read_with_gaps_are_whole_again() {
        for (seen, want) in [
            ("EUR 640, 00", "EUR 640,00"),
            ("1.482, 77 EUR", "1.482,77 EUR"),
            ("-3, 50 0, 00", "-3,50 0,00"),
            ("640, 00C", "640,00C"),
            ("17. 11. 2026 08:15", "17.11.2026 08:15"),
            ("vom 1. 2.2026", "vom 1.2.2026"),
        ] {
            assert_eq!(whole(seen, 2), want);
        }
        let joined = whole_numbers(read("640, 00", 2));
        assert_eq!((joined[0].from, joined[0].to), (0, 13));
    }

    #[test]
    fn other_numbers_stay_apart() {
        for text in [
            "10, 20, 30",
            "Str. 7, 12345",
            "3, 5",
            "am 3. 12 Uhr",
            "45. 11. 2026",
            "1. 13. 2026",
            "1. 2. 3.",
            "Nr. 12",
            "X12, 00",
        ] {
            assert_eq!(whole(text, 2), text);
        }
        // columns of a table
        assert_eq!(whole("640, 00", 3), "640, 00");
    }

    /// A map of `w` x `h` with the pixels `inside` marked as text.
    fn map(w: usize, h: usize, inside: impl Fn(f32, f32) -> bool) -> Vec<f32> {
        (0..w * h)
            .map(|i| {
                if inside((i % w) as f32 + 0.5, (i / w) as f32 + 0.5) {
                    0.9
                } else {
                    0.0
                }
            })
            .collect()
    }

    #[test]
    fn lines_close_together_stay_apart() {
        let two = map(200, 60, |x, y| {
            (10.0..190.0).contains(&x) && ((10.0..20.0).contains(&y) || (22.0..32.0).contains(&y))
        });
        let found = marked(&two, 200);
        assert_eq!(found.len(), 2);
        let s = found[0];
        assert!(
            (s.x - 100.0).abs() < 0.1 && (s.y - 15.0).abs() < 0.1,
            "{s:?}"
        );
        // 180 x 10, larger by 180 * 10 * 1.6 / 190
        assert!(
            (s.width - 195.2).abs() < 0.2 && (s.height - 25.2).abs() < 0.2,
            "{s:?}"
        );
    }

    #[test]
    fn a_tilted_line_gives_a_tilted_box() {
        let (sin, cos) = 5f32.to_radians().sin_cos();
        let tilted = map(400, 200, |x, y| {
            let (x, y) = (x - 200.0, y - 100.0);
            (x * cos + y * sin).abs() < 150.0 && (y * cos - x * sin).abs() < 8.0
        });
        let found = marked(&tilted, 400);
        assert_eq!(found.len(), 1);
        let s = found[0];
        assert!(
            (s.along.1.atan2(s.along.0).to_degrees() - 5.0).abs() < 0.5,
            "{s:?}"
        );
        assert!(
            (s.x - 200.0).abs() < 1.5 && (s.y - 100.0).abs() < 1.5,
            "{s:?}"
        );
    }

    #[test]
    fn faint_marks_are_no_lines() {
        let faint: Vec<f32> = map(100, 40, |x, y| x > 10.0 && x < 90.0 && y > 10.0 && y < 25.0)
            .iter()
            .map(|v| v * 0.5)
            .collect();
        assert!(marked(&faint, 100).is_empty());
    }

    /// The recogniser's answer that names these classes one after the other.
    fn answer(classes: usize, steps: &[(usize, f32)]) -> Vec<f32> {
        let mut out = vec![0.0; classes * steps.len()];
        for (i, (class, sure)) in steps.iter().enumerate() {
            out[i * classes + class] = *sure;
        }
        out
    }

    #[test]
    fn repeated_steps_are_one_character_and_spaces_split_words() {
        let chars: Vec<String> = ["a", "ß"].map(String::from).to_vec();
        // a a - a | space | ß ß
        let steps = [1, 1, 0, 1, 3, 2, 2].map(|c| (c, 0.9));
        let read = pieces(&answer(4, &steps), 4, &chars);
        let piece = |text: &str, from, to| Piece {
            text: text.into(),
            from,
            to,
        };
        assert_eq!(read, [piece("aa", 0, 3), piece("ß", 5, 6)]);
    }

    #[test]
    fn a_line_read_without_confidence_is_left_out() {
        let chars = vec!["a".to_owned()];
        assert!(pieces(&answer(3, &[(1, 0.4), (0, 0.9), (1, 0.4)]), 3, &chars).is_empty());
        assert!(pieces(&answer(3, &[(0, 0.9)]), 3, &chars).is_empty());
    }

    fn line(text: &str, left: f32, top: f32) -> TextLine {
        TextLine {
            words: vec![TextWord {
                text: text.into(),
                left,
                top,
                width: text.len() as f32 * 20.0,
                height: 30.0,
            }],
        }
    }

    #[test]
    fn a_table_is_read_row_by_row() {
        // the page leans a little: each cell to the right stands lower
        let cells = [
            line("12,50", 900.0, 118.0),
            line("Papier", 100.0, 160.0),
            line("Stifte", 100.0, 100.0),
            line("3,20", 900.0, 178.0),
            line("rot", 240.0, 103.0),
        ];
        let text: Vec<String> = in_reading_order(cells.to_vec())
            .iter()
            .map(|l| {
                let w: Vec<_> = l.words.iter().map(|w| w.text.as_str()).collect();
                w.join(" ")
            })
            .collect();
        assert_eq!(text, ["Stifte rot", "12,50", "Papier", "3,20"]);
    }

    #[test]
    fn columns_of_running_text_are_read_one_after_the_other() {
        let words = "words that fill their column";
        let mut page = vec![line(
            "a heading across the whole page and both columns",
            100.0,
            20.0,
        )];
        for i in 0..5 {
            let y = 100.0 + 40.0 * i as f32;
            page.push(line(&format!("L{i} {words}"), 100.0, y));
            page.push(line(&format!("R{i} {words}"), 800.0, y + 3.0));
        }
        page.push(line("left", 100.0, 400.0));
        page.push(line("12,50", 900.0, 402.0));
        let order: Vec<String> = in_reading_order(page)
            .iter()
            .map(|l| l.words[0].text.split(' ').next().unwrap().to_owned())
            .collect();
        assert_eq!(
            order,
            [
                "a", "L0", "L1", "L2", "L3", "L4", "R0", "R1", "R2", "R3", "R4", "left", "12,50"
            ]
        );
    }

    #[test]
    fn the_characters_come_from_the_model_file() {
        let entry = |key: &str, value: &str| {
            let mut e = vec![0x0a, key.len() as u8];
            e.extend(key.bytes());
            e.extend([0x12, value.len() as u8]);
            e.extend(value.bytes());
            let mut out = vec![0x72, e.len() as u8];
            out.extend(e);
            out
        };
        let mut model = vec![0x08, 0x0a]; // ir_version = 10
        model.extend(entry("author", "x"));
        model.extend(entry("character", "a\nß\n \n"));
        let read = characters(&model).unwrap();
        assert_eq!(read, ["a", "ß", " "]);
        // cut off or something else: no characters, no panic
        for end in 0..model.len() - 1 {
            assert_eq!(characters(&model[..end]), None);
        }
        assert_eq!(characters(b"not a model at all"), None);
    }

    #[test]
    fn a_missing_model_is_named() {
        let dir = std::env::temp_dir().join("lectoscan-no-models-here");
        let e = use_models(&dir).unwrap_err();
        assert!(e.contains(RECOGNIZER), "{e}");
        assert!(lines(&GrayImage::new(10, 10)).is_none());
    }
}
