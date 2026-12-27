//! The usual separator sheets of other programs: a "PATCHT" barcode (Code 128 or Code 39, as
//! Paperless-ngx uses it) and the Patch T bars that document scanners know (Kodak's patch codes:
//! four bars, narrow, wide, narrow, wide). See `lectoscan_app::split`.
//!
//! A page taken for a separator is thrown away, so this decides strictly and in doubt says no:
//! only these two marks count, a barcode in every single bar, the bars in their real size and at
//! least 4 cm long, both with free space around, on a page with nearly nothing else on it. There is
//! no general barcode reader here: each mark is compared with what it has to look like.
//!
//! The marks are found in all four directions and on a sheet fed a few degrees askew. Turned round,
//! Patch T is the same as patch 3 (wide, narrow, wide, narrow), so that one counts too; a page with
//! any other patch code does not.

use image::GrayImage;

/// Resolution the page is read at (at most): a thin bar still has three pixels then.
const READ_DPI: u16 = 300;
/// The distance between the lines the page is read along, in millimetres.
const STEP: f32 = 1.5;
/// Least difference between paper and print, in grey levels.
const LEAST_CONTRAST: f32 = 70.0;
/// The most of the page, in parts, that may have something on it besides the marks: a title and a
/// line or two of explanation.
const MOST_INK: f32 = 0.03;
/// The side of the squares that is counted in, in millimetres.
const CELL: f32 = 3.0;

/// The elements of a Code 128 symbol in modules, bar and space in turn.
const START_A: &[u8] = &[2, 1, 1, 4, 1, 2];
const START_B: &[u8] = &[2, 1, 1, 2, 1, 4];
/// P, A, T, C, H, T.
const TEXT_128: [&[u8]; 6] = [
    &[3, 1, 3, 1, 2, 1],
    &[1, 1, 1, 3, 2, 3],
    &[2, 1, 3, 3, 1, 1],
    &[1, 3, 1, 3, 2, 1],
    &[2, 3, 1, 1, 1, 3],
    &[2, 1, 3, 3, 1, 1],
];
/// The check symbols of PATCHT after start A and start B.
const CHECK_A: &[u8] = &[4, 1, 1, 3, 1, 1];
const CHECK_B: &[u8] = &[1, 1, 3, 1, 4, 1];
const STOP: &[u8] = &[2, 3, 3, 1, 1, 1, 2];

/// `*PATCHT*` in Code 39: per symbol nine elements, bar and space in turn, `W` a wide one.
const TEXT_39: [&str; 8] = [
    "nWnnWnWnn",
    "nnWnWnnWn",
    "WnnnnWnnW",
    "nnnnWnWWn",
    "WnWnnWnnn",
    "WnnnnWWnn",
    "nnnnWnWWn",
    "nWnnWnWnn",
];

/// Patch codes in millimetres: a narrow bar or space, a wide bar, the whole.
const NARROW: f32 = 2.03;
const WIDE: f32 = 5.08;
const PATCH: f32 = 2.0 * WIDE + 5.0 * NARROW;
/// Least length of the bars (two inches are asked for; sheets are printed smaller to fit).
const PATCH_LENGTH: f32 = 40.0;

/// A Code 39 element.
#[derive(Clone, Copy, PartialEq, Eq)]
enum E {
    Narrow,
    Wide,
    /// Between two symbols, of no fixed width.
    Gap,
}

/// What the barcodes look like, read forwards and backwards.
struct Shapes {
    code128: Vec<Vec<f32>>,
    code39: Vec<Vec<E>>,
}

impl Shapes {
    fn new() -> Shapes {
        let mut code128 = Vec::new();
        for (start, check) in [(START_A, CHECK_A), (START_B, CHECK_B)] {
            let symbols = [start]
                .into_iter()
                .chain(TEXT_128)
                .chain([check, STOP])
                .flatten();
            let forwards: Vec<f32> = symbols.map(|n| f32::from(*n)).collect();
            let backwards = forwards.iter().rev().copied().collect();
            code128.extend([forwards, backwards]);
        }
        let mut forwards = Vec::new();
        for (i, symbol) in TEXT_39.iter().enumerate() {
            if i > 0 {
                forwards.push(E::Gap);
            }
            forwards.extend(symbol.chars().map(|c| match c {
                'W' => E::Wide,
                _ => E::Narrow,
            }));
        }
        let backwards = forwards.iter().rev().copied().collect();
        Shapes {
            code128,
            code39: vec![forwards, backwards],
        }
    }
}

/// Something found along one line.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Hit {
    line: usize,
    from: f32,
    to: f32,
    kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Barcode,
    PatchT,
    /// Another patch code.
    OtherPatch,
}

/// A part of the page in pixels: left, top, right, bottom.
type Area = (f32, f32, f32, f32);

/// Whether the page is a separator sheet with one of the marks. `dpi` is its resolution; at an
/// unknown one (0) only the barcodes are looked for.
pub fn is_separator(img: &GrayImage, dpi: u16) -> bool {
    let factor = u32::from(dpi / READ_DPI).max(1);
    let small;
    let img = if factor > 1 {
        small = crate::qr::shrink(img, factor);
        &small
    } else {
        img
    };
    let known = dpi > 0;
    let mm = if known {
        f32::from(dpi) / factor as f32 / 25.4
    } else {
        // as if it were A4
        img.width().max(img.height()) as f32 / 297.0
    };
    let Some((paper, contrast)) = levels(img) else {
        return false;
    };
    let shapes = Shapes::new();
    let mut marks: Vec<Area> = Vec::new();
    for upright in [false, true] {
        let Some(found) = marks_along(img, upright, mm, known, (paper, contrast), &shapes) else {
            return false;
        };
        marks.extend(found);
    }
    !marks.is_empty() && nearly_empty(img, mm, paper - 0.18 * contrast, &marks)
}

/// The grey of the paper and how much darker the print is; `None` without print.
fn levels(img: &GrayImage) -> Option<(f32, f32)> {
    let mut hist = [0u32; 256];
    for p in img.as_raw() {
        hist[usize::from(*p)] += 1;
    }
    let total = img.as_raw().len() as f32;
    let at = |part: f32| {
        let mut seen = 0.0;
        hist.iter().position(|n| {
            seen += *n as f32;
            seen > total * part
        })
    };
    let (dark, paper) = (at(0.002)? as f32, at(0.7)? as f32);
    (paper - dark >= LEAST_CONTRAST).then_some((paper, paper - dark))
}

/// The marks found along the rows (`upright`: the columns); `None` when there is another patch
/// code.
fn marks_along(
    img: &GrayImage,
    upright: bool,
    mm: f32,
    patches: bool,
    (paper, contrast): (f32, f32),
    shapes: &Shapes,
) -> Option<Vec<Area>> {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let (length, across) = if upright { (h, w) } else { (w, h) };
    if length < 40 || across < 10 {
        return Some(Vec::new());
    }
    let step = ((STEP * mm).round() as usize).max(2);
    let raw = img.as_raw();
    let mut hits: Vec<Hit> = Vec::new();
    let mut line = vec![0.0f32; length];
    let (mut edges, mut greys) = (Vec::new(), Vec::new());
    let middle = paper - contrast / 2.0;
    for (n, at) in (step / 2 + 1..across - 1).step_by(step).enumerate() {
        // three lines together: less noise
        for (i, v) in line.iter_mut().enumerate() {
            let sum: u32 = (at - 1..=at + 1)
                .map(|a| {
                    u32::from(if upright {
                        raw[i * w + a]
                    } else {
                        raw[a * w + i]
                    })
                })
                .sum();
            *v = sum as f32 / 3.0;
        }
        dark_runs(&line, contrast / 4.0, &mut edges, &mut greys);
        for i in (0..edges.len()).step_by(2) {
            let hit = |last: usize, kind| Hit {
                line: n,
                from: edges[i],
                to: edges[last],
                kind,
            };
            if let Some(last) = barcode_at(&edges, i, length as f32, mm, shapes) {
                hits.push(hit(last, Kind::Barcode));
            } else if patches
                && let Some(kind) = patch_at(&edges, i, length as f32, mm)
                // black bars on paper, no greys of a picture
                && (i..i + 7).all(|n| (greys[n] < middle) == ((n - i) % 2 == 0))
            {
                hits.push(hit(i + 7, kind));
            }
        }
    }
    let line_mm = step as f32 / mm;
    let mut marks = Vec::new();
    for group in groups(&hits, step as f32, mm) {
        let lines = group.last()?.line - group[0].line + 1;
        let long = lines as f32 * line_mm;
        match group[0].kind {
            // the same bars on two lines at least
            Kind::Barcode if group.len() < 2 => continue,
            Kind::PatchT | Kind::OtherPatch if long < PATCH_LENGTH => continue,
            Kind::OtherPatch => return None,
            Kind::Barcode | Kind::PatchT => {}
        }
        let from = group.iter().map(|h| h.from).fold(f32::MAX, f32::min);
        let to = group.iter().map(|h| h.to).fold(0.0, f32::max);
        let first = (group[0].line * step) as f32;
        let last = ((group.last()?.line + 1) * step) as f32;
        marks.push(if upright {
            (first, from, last, to)
        } else {
            (from, first, to, last)
        });
    }
    Some(marks)
}

/// The bars along `line`: where each begins and ends, in turn and to a part of a pixel, and in
/// `greys` how dark it and how light the space after it gets. A turn counts from `least` grey
/// levels on; less is noise. An edge lies halfway between what is on its two sides, for a bar of
/// two pixels never gets as dark as a wide one.
fn dark_runs(line: &[f32], least: f32, edges: &mut Vec<f32>, greys: &mut Vec<f32>) {
    edges.clear();
    greys.clear();
    let mut dark = false;
    // the lightest (in a bar: the darkest) place since the last turn
    let mut last = 0;
    let mut before = None;
    for (i, v) in line.iter().enumerate() {
        let further = if dark {
            *v < line[last]
        } else {
            *v > line[last]
        };
        if further {
            last = i;
        } else if (*v - line[last]).abs() >= least {
            if let Some(b) = before {
                edges.push(crossing(line, b, last));
                greys.push(line[last]);
            }
            before = Some(last);
            last = i;
            dark = !dark;
        }
    }
    if let Some(b) = before {
        edges.push(crossing(line, b, last));
        greys.push(line[last]);
        if dark {
            edges.push(line.len() as f32);
            greys.push(f32::MAX);
        }
    }
}

/// Where `line` passes the middle between its values at `from` and `to`.
fn crossing(line: &[f32], from: usize, to: usize) -> f32 {
    let level = (line[from] + line[to]) / 2.0;
    let falls = line[from] > level;
    let passed = |i: &usize| {
        if falls {
            line[i + 1] <= level
        } else {
            line[i + 1] >= level
        }
    };
    let at = (from..to).find(passed).unwrap_or(from);
    let (v, w) = (line[at], line[(at + 1).min(line.len() - 1)]);
    let part = if v == w {
        0.5
    } else {
        ((v - level) / (v - w)).clamp(0.0, 1.0)
    };
    at as f32 + 0.5 + part
}

/// Whether there are `free` pixels without print before edge `first` and after edge `last`, or
/// nothing but `margin` pixels to the end of the page.
fn stands_free(
    edges: &[f32],
    first: usize,
    last: usize,
    length: f32,
    free: f32,
    margin: f32,
) -> bool {
    let before = match first.checked_sub(1) {
        Some(i) => edges[first] - edges[i] >= free,
        None => edges[first] >= margin,
    };
    let after = match edges.get(last + 1) {
        Some(e) => e - edges[last] >= free,
        None => length - edges[last] >= margin,
    };
    before && after
}

/// The last edge of a PATCHT barcode that begins at edge `i`.
fn barcode_at(edges: &[f32], i: usize, length: f32, mm: f32, shapes: &Shapes) -> Option<usize> {
    let elements = |n: usize| {
        let e = edges.get(i..=i + n)?;
        Some(e.windows(2).map(|w| w[1] - w[0]).collect::<Vec<f32>>())
    };
    // bars from an eighth of a millimetre to one and a half
    let usual = |module: f32| module >= 1.2 && (0.12..=1.5).contains(&(module / mm));
    for shape in &shapes.code128 {
        let last = i + shape.len();
        let Some(end) = edges.get(last) else { continue };
        let module = (end - edges[i]) / shape.iter().sum::<f32>();
        let free = 6.0 * module;
        if usual(module)
            && stands_free(edges, i, last, length, free, 2.0 * module)
            && let Some(e) = elements(shape.len())
            && fits_128(&e, shape, module)
        {
            return Some(last);
        }
    }
    // its first bar is a narrow one with nothing before it: most bars of a page are out here
    let first = edges.get(i + 1)? - edges[i];
    if i > 0 && edges[i] - edges[i - 1] < 4.0 * first {
        return None;
    }
    for shape in &shapes.code39 {
        let last = i + shape.len();
        let Some(e) = elements(shape.len()) else {
            continue;
        };
        if let Some(module) = fits_39(&e, shape)
            && usual(module)
            && stands_free(edges, i, last, length, 6.0 * module, 2.0 * module)
        {
            return Some(last);
        }
    }
    None
}

/// Whether every element is as wide as it has to be. Ink spreads: all bars may be a little wider
/// and all spaces as much narrower.
fn fits_128(elements: &[f32], shape: &[f32], module: f32) -> bool {
    let off = |i: usize| elements[i] / module - shape[i];
    let bars = shape.len().div_ceil(2);
    let spread = (0..shape.len()).step_by(2).map(off).sum::<f32>() / bars as f32;
    spread.abs() < 0.6
        && (0..shape.len()).all(|i| {
            let ink = if i % 2 == 0 { spread } else { -spread };
            (off(i) - ink).abs() < 0.65
        })
}

/// The width of a narrow element when all are narrow or wide as they have to be.
fn fits_39(elements: &[f32], shape: &[E]) -> Option<f32> {
    let mean = |bar: usize, what: E| {
        let all = (bar..shape.len()).step_by(2).filter(|i| shape[*i] == what);
        let (n, sum) = all.fold((0, 0.0), |(n, sum), i| (n + 1, sum + elements[i]));
        sum / n.max(1) as f32
    };
    let narrow = [mean(0, E::Narrow), mean(1, E::Narrow)];
    let wide = [mean(0, E::Wide), mean(1, E::Wide)];
    let n = (narrow[0] + narrow[1]) / 2.0;
    let w = (wide[0] + wide[1]) / 2.0;
    let right = n > 0.0
        && (1.8..=3.4).contains(&(w / n))
        && (narrow[0] - narrow[1]).abs() < n
        && (0..shape.len()).all(|i| match shape[i] {
            E::Narrow => (elements[i] - narrow[i % 2]).abs() < 0.45 * n,
            E::Wide => (elements[i] - wide[i % 2]).abs() < 0.5 * n,
            E::Gap => (0.4 * n..=5.0 * n).contains(&elements[i]),
        });
    right.then_some(n)
}

/// The patch code whose first bar begins at edge `i`.
fn patch_at(edges: &[f32], i: usize, length: f32, mm: f32) -> Option<Kind> {
    let e = edges.get(i..=i + 7)?;
    let whole = (e[7] - e[0]) / mm;
    let scale = whole / PATCH;
    if !(0.85..=1.1).contains(&scale) || !stands_free(edges, i, i + 7, length, 3.0 * mm, 1.0 * mm) {
        return None;
    }
    let is = |i: usize, want: f32| {
        let is = (e[i + 1] - e[i]) / mm / scale;
        (is - want).abs() < if want == WIDE { 0.9 } else { 0.6 }
    };
    if ![1, 3, 5].iter().all(|i| is(*i, NARROW)) {
        return None;
    }
    let wide = [0, 2, 4, 6].map(|i| is(i, WIDE));
    if [0, 2, 4, 6]
        .iter()
        .zip(wide)
        .any(|(i, w)| !w && !is(*i, NARROW))
    {
        return None;
    }
    match wide {
        [false, true, false, true] | [true, false, true, false] => Some(Kind::PatchT),
        _ if wide.iter().filter(|w| **w).count() == 2 => Some(Kind::OtherPatch),
        _ => None,
    }
}

/// The hits that belong together: the same mark on line after line, moving no more than a sheet a
/// little askew makes it.
fn groups(hits: &[Hit], step: f32, mm: f32) -> Vec<Vec<Hit>> {
    let mut groups: Vec<Vec<Hit>> = Vec::new();
    for h in hits {
        let near = |g: &&mut Vec<Hit>| {
            let Some(last) = g.last() else { return false };
            // one line may be missed
            let lines = h.line - last.line;
            let moves = 0.18 * lines as f32 * step + 0.6 * mm;
            last.kind == h.kind
                && (1..=2).contains(&lines)
                && (last.from - h.from).abs() <= moves
                && (last.to - h.to).abs() <= moves
        };
        match groups.iter_mut().find(near) {
            Some(g) => g.push(*h),
            None => groups.push(vec![*h]),
        }
    }
    groups
}

/// Whether nearly nothing darker than `light` is on the page besides `marks` and what stands right
/// beside them (their text). The outermost millimetres are left out: shadows of the edges.
fn nearly_empty(img: &GrayImage, mm: f32, light: f32, marks: &[Area]) -> bool {
    let beside = 5.0 * mm;
    let cell = (CELL * mm).round().max(4.0) as usize;
    let border = (4.0 * mm) as usize;
    let (w, h) = (img.width() as usize, img.height() as usize);
    let (mut cells, mut inked) = (0u32, 0u32);
    for top in (border..h.saturating_sub(border + cell)).step_by(cell) {
        for left in (border..w.saturating_sub(border + cell)).step_by(cell) {
            cells += 1;
            let (x, y) = ((left + cell / 2) as f32, (top + cell / 2) as f32);
            let marked = marks.iter().any(|(l, t, r, b)| {
                (l - beside..r + beside).contains(&x) && (t - beside..b + beside).contains(&y)
            });
            if marked {
                continue;
            }
            let dark: usize = (top..top + cell)
                .map(|y| {
                    let row = &img.as_raw()[y * w + left..y * w + left + cell];
                    row.iter().filter(|v| f32::from(**v) < light).count()
                })
                .sum();
            inked += u32::from(dark * 40 > cell * cell);
        }
    }
    cells > 0 && inked as f32 <= cells as f32 * MOST_INK
}
