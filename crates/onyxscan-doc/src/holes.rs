//! Punch holes: filed letters have two or four holes near one edge (ISO 838: 5–6 mm wide, 80 mm
//! apart, their centres 12 mm from the paper's edge), American paper three (108 mm apart) or
//! two (70 mm). In the scan a hole shows what lies behind the paper: the feeder's grey, a little
//! darker and bluer than white paper, with the shadow of the hole's rim and sometimes torn fibres
//! or a bent flap; on a scanner with a black background a black disc. On the iX1600 the backing
//! is white: the hole looks like the paper and only the shadow of its rim shows, a thin crescent
//! along one side (see [`arcs`]).
//!
//! The page is looked at in squares of about 0.25 mm. Near each edge (centres within
//! [`EDGE_MM`], as [`crate::blank`] lets holes be) every spot whose middle differs from the
//! paper around it is a candidate. A candidate is a hole when
//!
//! - its paper around ([`RING_MM`]) is mostly one plain colour, light enough to be paper (no
//!   photo, no print all around it),
//! - the area differing from that paper, grown from the middle, stays within its surroundings
//!   (not part of a larger area) and is a filled, roundish disc of hole size: 4–8 mm wide, at most
//!   [`MAX_LONG_MM`] long with a torn rim and flap, filling most of its box (a printed "o" is a
//!   ring, its middle is paper; a letter or a word is smaller or not filled),
//! - and it belongs to a row of holes: at least one other hole at the same distance from the
//!   same edge lies a standard spacing away ([`SPACINGS_MM`], also two or three spacings when
//!   the holes between were not found). A lone dark disc, a row of bullets or dots at other
//!   distances stays. An edge with more than [`MAX_PER_EDGE`] such discs is print and stays
//!   as it is.
//!
//! Holes seen only by their shadow are found as arcs instead ([`arcs`]): a thin dark mark near an
//! edge that lies on a circle of hole size, spans a crescent's angle, has paper in the circle's
//! middle and nothing else close around; the same row rule then applies.
//!
//! A hole is filled from the paper around it: each of its pixels takes the colours of the
//! nearest paper to its left, right, top and bottom, weighted by how close they are, so the
//! paper's shading carries on through the hole; print next to the hole is not drawn into it.

use image::RgbImage;

/// Resolution the page is looked at.
const WORK_DPI: f32 = 100.0;
/// Holes have their centre at most this far from an edge of the image: 12 mm from the paper's
/// edge (ISO 838), a few mm more where the scan was not cut (as in [`crate::blank`]).
pub(crate) const EDGE_MM: f32 = 20.0;
/// …and at least this far (a hole is whole inside the paper).
const EDGE_MIN_MM: f32 = 5.0;
/// Candidates: the mean of a square of this half side in the middle…
const CORE_MM: f32 = 1.6;
/// …differs from the mean of the frame between these half sides (around a hole of up to 6 mm)…
const FRAME_MM: (f32, f32) = (3.4, 4.6);
/// …by at least this much in one channel (0..255). White paper measured 240–253, the feeder
/// behind a hole 238 (see [`crate::blank`]); the shadow of a hole's rim is far darker.
const MIN_CONTRAST: f32 = 8.0;
/// Candidates closer than this to a stronger one are the same spot.
const APART_MM: f32 = 4.0;
/// Candidates looked at closely on a page at most (the strongest first).
const MAX_CANDIDATES: usize = 1000;
/// A candidate is looked at within this half side…
const WINDOW_MM: f32 = 11.0;
/// …its paper is the ring between these radii (a torn hole reaches into it on two sides)…
const RING_MM: (f32, f32) = (3.8, 5.2);
/// …of which at least this share must be plain paper…
const RING_PAPER: f32 = 0.6;
/// …at least this light (luminance 0..255; a photo or dark paper has no holes to fill).
const MIN_PAPER: f32 = 100.0;
/// A pixel is no paper when it differs from the paper by more than three times the paper's own
/// noise and shading around the hole, but at least this much…
const MIN_TOLERANCE: f32 = 5.0;
/// …and at most this much.
const MAX_TOLERANCE: f32 = 30.0;
/// The middle within this radius tells the hole's contrast.
const MIDDLE_MM: f32 = 1.5;
/// A hole is 4–8 mm wide (5–6 mm, torn or seen a little smaller at its shadow)…
const WIDE_MM: (f32, f32) = (3.8, 8.0);
/// …at most this long (the marks of a torn hole measured up to 10.3 mm, see [`crate::blank`];
/// a flap bent back below it adds a few mm)…
const MAX_LONG_MM: f32 = 13.0;
/// …and fills at least this share of its box (a disc 0.79).
const MIN_FILL: f32 = 0.55;
/// Its core (a disc of this share of its width around its centre)…
const CORE_SHARE: f32 = 0.35;
/// …differs from the paper (by half the tolerance) in at least this share: a ring is no hole.
const CORE_FILLED: f32 = 0.85;
/// Holes of one row lie at the same distance from their edge, within this much…
const ROW_MM: f32 = 3.0;
/// …and these distances apart (or two or three times as far, holes between not found)…
pub const SPACINGS_MM: [f32; 3] = [70.0, 80.0, 108.0];
/// …within this much.
const SPACING_TOLERANCE_MM: f32 = 3.0;
/// An edge with more round discs than this is print (a row of bullets), not holes.
const MAX_PER_EDGE: usize = 6;
/// Shadows: a pixel this much darker (luminance) than the paper around it (the lightest within
/// [`ARC_PAPER_MM`], averaged) belongs to a shadow. A hole's shadow on the iX1600 measured
/// 50–150 darker than the paper, its soft edge less.
const ARC_DARK: f32 = 25.0;
/// The paper around a pixel is looked for within this window.
const ARC_PAPER_MM: f32 = 3.0;
/// A shadow is the arc of a circle of this radius (mm)…
const ARC_RADIUS_MM: (f32, f32) = (2.0, 3.6);
/// …whose pixels lie within this outside of it…
const ARC_FIT_MM: f32 = 0.6;
/// …or this inside it (the hole's wall in its shadow, thickest where the light falls in)…
const ARC_THICK_MM: f32 = 1.8;
/// …at least this share of them…
const ARC_ON_CIRCLE: f32 = 0.85;
/// …spanning between these angles (degrees): a crescent along one side; a whole ring is a
/// printed "o", a short piece a stroke.
const ARC_SPAN_DEG: (f32, f32) = (90.0, 250.0);
/// The hole's middle (within this share of its radius) is paper…
const ARC_MIDDLE: f32 = 0.45;
/// …in at least this share (a filled half disc, a "D", has half of it dark)…
const ARC_MIDDLE_PAPER: f32 = 0.65;
/// …and the ring around it (out to this far beyond the arc) has at most this share of other
/// marks: a letter of a word has neighbours.
const ARC_CLEAR_MM: f32 = 2.5;
const ARC_CLEAR: f32 = 0.03;
/// Dark specks this far beyond the arc's circle belong to the hole and are filled with it.
const ARC_SPECKS_MM: f32 = 1.0;
/// The filled area reaches this far beyond the hole (the soft edge of its rim).
const GROW_MM: f32 = 0.4;
/// Paper is looked for at most this far from a hole's pixel, each way.
const REACH_MM: f32 = 15.0;

/// A punch hole found on a page.
#[derive(Debug, Clone, PartialEq)]
pub struct Hole {
    /// Its centre, in pixels of the page.
    pub x: f32,
    pub y: f32,
    /// Its width and length in mm.
    pub width_mm: f32,
    pub length_mm: f32,
}

/// A hole with what filling it needs.
struct Found {
    hole: Hole,
    /// The window it was looked at in (pixels of the work image): left, top, width, height.
    window: (usize, usize, usize, usize),
    /// Pixels of the page per pixel of the work image, each way.
    scale: usize,
    /// Its pixels within the window, grown by [`GROW_MM`].
    mask: Vec<bool>,
    /// The paper around it.
    paper: [f32; 3],
    /// How far from the paper (largest channel difference) a pixel is no paper.
    tolerance: f32,
}

/// The page shrunk to about [`WORK_DPI`]: the mean colour of each `f` x `f` block.
struct Work {
    w: usize,
    h: usize,
    f: usize,
    /// Pixels per mm.
    px_mm: f32,
    px: Vec<[f32; 3]>,
}

/// Finds the punch holes on a page scanned at `dpi` and fills them with the paper around them;
/// gives the holes filled.
pub fn remove(img: &mut RgbImage, dpi: u16) -> Vec<Hole> {
    let found = search(img, dpi);
    for f in &found {
        fill(img, dpi, f);
    }
    found.into_iter().map(|f| f.hole).collect()
}

/// The punch holes on a page scanned at `dpi` (see the module notes); the page stays as it is.
pub fn find(img: &RgbImage, dpi: u16) -> Vec<Hole> {
    search(img, dpi).into_iter().map(|f| f.hole).collect()
}

fn search(img: &RgbImage, dpi: u16) -> Vec<Found> {
    let work = shrink(img, dpi);
    if work.w < 3 || work.h < 3 {
        return Vec::new();
    }
    let apart = (APART_MM * work.px_mm).powi(2);
    let mut verified: Vec<Found> = Vec::new();
    let discs = candidates(&work)
        .into_iter()
        .filter_map(|(x, y)| verify(&work, x, y));
    for found in arcs(&work).into_iter().chain(discs) {
        // two spots of one hole (its shadow and its middle) give the same hole
        let f = work.f as f32;
        let same = verified.iter().any(|v| {
            let (dx, dy) = ((v.hole.x - found.hole.x) / f, (v.hole.y - found.hole.y) / f);
            dx * dx + dy * dy < apart
        });
        if !same {
            verified.push(found);
        }
    }
    rows(&work, verified)
}

/// Largest difference of one channel.
fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|c| (a[c] - b[c]).abs()).fold(0.0, f32::max)
}

fn luma(c: [f32; 3]) -> f32 {
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}

fn shrink(img: &RgbImage, dpi: u16) -> Work {
    let f = (f32::from(dpi.max(1)) / WORK_DPI).round().max(1.0) as usize;
    let (iw, ih) = (img.width() as usize, img.height() as usize);
    let (w, h) = (iw / f, ih / f);
    let raw = img.as_raw();
    let mut px = vec![[0.0f32; 3]; w * h];
    let n = (f * f) as f32;
    for y in 0..h {
        let mut sums = vec![[0u32; 3]; w];
        for yy in y * f..y * f + f {
            let row = &raw[yy * iw * 3..(yy * iw + w * f) * 3];
            for (x, s) in sums.iter_mut().enumerate() {
                for p in row[x * f * 3..(x + 1) * f * 3].as_chunks::<3>().0 {
                    s[0] += u32::from(p[0]);
                    s[1] += u32::from(p[1]);
                    s[2] += u32::from(p[2]);
                }
            }
        }
        for (x, s) in sums.iter().enumerate() {
            px[y * w + x] = s.map(|v| v as f32 / n);
        }
    }
    Work {
        w,
        h,
        f,
        px_mm: f32::from(dpi.max(1)) / f as f32 / 25.4,
        px,
    }
}

/// Spots near the edges whose middle differs from the frame around it, the strongest first, at
/// most one per [`APART_MM`].
fn candidates(work: &Work) -> Vec<(usize, usize)> {
    let (w, h, k) = (work.w, work.h, work.px_mm);
    // summed-area tables, one per channel
    let mut sat = vec![[0u32; 3]; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut row = [0u32; 3];
        for x in 0..w {
            let p = work.px[y * w + x];
            for c in 0..3 {
                row[c] += p[c].round() as u32;
                sat[(y + 1) * (w + 1) + x + 1][c] = sat[y * (w + 1) + x + 1][c] + row[c];
            }
        }
    }
    let sum = |x0: usize, y0: usize, x1: usize, y1: usize| -> [f32; 3] {
        // inclusive box
        let (a, b) = (y0 * (w + 1), (y1 + 1) * (w + 1));
        std::array::from_fn(|c| {
            (i64::from(sat[b + x1 + 1][c])
                - i64::from(sat[a + x1 + 1][c])
                - i64::from(sat[b + x0][c])
                + i64::from(sat[a + x0][c])) as f32
        })
    };
    let core = (CORE_MM * k).round().max(1.0) as usize;
    let (f0, f1) = (
        (FRAME_MM.0 * k).round() as usize,
        (FRAME_MM.1 * k).round() as usize,
    );
    let (near, far) = ((EDGE_MIN_MM * k).round() as usize, (EDGE_MM * k) as usize);
    let near = near.max(f1);
    let mut found: Vec<(f32, usize, usize)> = Vec::new();
    for y in near..h.saturating_sub(near) {
        for x in near..w.saturating_sub(near) {
            let edge = x.min(w - 1 - x).min(y).min(h - 1 - y);
            if edge > far {
                continue;
            }
            let inner = sum(x - core, y - core, x + core, y + core);
            let n_in = ((2 * core + 1) * (2 * core + 1)) as f32;
            let outer = sum(x - f1, y - f1, x + f1, y + f1);
            let hole = sum(x - f0, y - f0, x + f0, y + f0);
            let n_frame = ((2 * f1 + 1).pow(2) - (2 * f0 + 1).pow(2)) as f32;
            let contrast = (0..3)
                .map(|c| ((outer[c] - hole[c]) / n_frame - inner[c] / n_in).abs())
                .fold(0.0, f32::max);
            if contrast >= MIN_CONTRAST {
                found.push((contrast, x, y));
            }
        }
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let apart = (APART_MM * k).powi(2);
    let mut kept: Vec<(usize, usize)> = Vec::new();
    for (_, x, y) in found {
        if kept.len() >= MAX_CANDIDATES {
            break;
        }
        let close = kept.iter().any(|&(kx, ky)| {
            let (dx, dy) = (kx as f32 - x as f32, ky as f32 - y as f32);
            dx * dx + dy * dy < apart
        });
        if !close {
            kept.push((x, y));
        }
    }
    kept
}

/// Per-channel median.
fn median(mut v: Vec<[f32; 3]>) -> [f32; 3] {
    let mid = v.len() / 2;
    std::array::from_fn(|c| {
        v.select_nth_unstable_by(mid, |a, b| a[c].total_cmp(&b[c]));
        v[mid][c]
    })
}

/// Looks at the candidate at (cx, cy) closely (see the module notes). A candidate found at the
/// hole's shadow is looked at again from the middle of what it found.
fn verify(work: &Work, cx: usize, cy: usize) -> Option<Found> {
    let first = verify_at(work, cx, cy, MIN_CONTRAST)?;
    let f = work.f as f32;
    let (mx, my) = (
        (first.hole.x / f - 0.5).round() as usize,
        (first.hole.y / f - 0.5).round() as usize,
    );
    if (mx, my) == (cx, cy) {
        return Some(first);
    }
    // the middle of a faint hole may differ less than its shadow: its shape decides
    verify_at(work, mx, my, 0.0)
}

/// [`verify`] from (cx, cy), whose middle differs from the paper by at least `min_contrast`.
fn verify_at(work: &Work, cx: usize, cy: usize, min_contrast: f32) -> Option<Found> {
    let (w, h, k) = (work.w, work.h, work.px_mm);
    let half = (WINDOW_MM * k).round() as usize;
    let (x0, y0) = (cx.saturating_sub(half), cy.saturating_sub(half));
    let (x1, y1) = ((cx + half).min(w - 1), (cy + half).min(h - 1));
    let (ww, wh) = (x1 - x0 + 1, y1 - y0 + 1);
    let at = |x: usize, y: usize| work.px[y * w + x];
    let r2 = |x: usize, y: usize| {
        let (dx, dy) = (x as f32 - cx as f32, y as f32 - cy as f32);
        dx * dx + dy * dy
    };

    // the paper around
    let (ra, rb) = ((RING_MM.0 * k).powi(2), (RING_MM.1 * k).powi(2));
    let mut ring = Vec::new();
    let mut middle = ([0.0f32; 3], 0usize);
    let mid2 = (MIDDLE_MM * k).powi(2);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let d = r2(x, y);
            if d >= ra && d <= rb {
                ring.push(at(x, y));
            } else if d <= mid2 {
                let p = at(x, y);
                for c in 0..3 {
                    middle.0[c] += p[c];
                }
                middle.1 += 1;
            }
        }
    }
    if ring.is_empty() || middle.1 == 0 {
        return None;
    }
    let paper = median(ring.clone());
    if luma(paper) < MIN_PAPER {
        return None;
    }
    let middle = middle.0.map(|v| v / middle.1 as f32);
    let contrast = distance(middle, paper);
    if contrast < min_contrast {
        return None;
    }
    // a pixel differs from the paper by more than the paper's own noise and shading (three times
    // the ring's median difference: a hole reaching into the ring does not move it much)
    let mut noise: Vec<f32> = ring.iter().map(|&p| distance(p, paper)).collect();
    let half = noise.len() / 2;
    let (_, &mut typical, _) = noise.select_nth_unstable_by(half, f32::total_cmp);
    let tolerance = (3.0 * typical + 2.0).clamp(MIN_TOLERANCE, MAX_TOLERANCE);
    let plain = ring
        .iter()
        .filter(|&&p| distance(p, paper) < tolerance)
        .count();
    if (plain as f32) < RING_PAPER * ring.len() as f32 {
        return None;
    }

    // the area differing from the paper, grown from the middle
    let differs = |x: usize, y: usize| distance(at(x, y), paper) >= tolerance;
    let reach = (k as usize).max(1);
    let seed = (cy.saturating_sub(reach)..=(cy + reach).min(y1))
        .flat_map(|y| (cx.saturating_sub(reach)..=(cx + reach).min(x1)).map(move |x| (x, y)))
        .max_by(|a, b| distance(at(a.0, a.1), paper).total_cmp(&distance(at(b.0, b.1), paper)))?;
    if !differs(seed.0, seed.1) {
        return None;
    }
    let mut mask = vec![false; ww * wh];
    let mut stack = vec![seed];
    mask[(seed.1 - y0) * ww + seed.0 - x0] = true;
    let (mut bx0, mut by0, mut bx1, mut by1) = (usize::MAX, usize::MAX, 0, 0);
    while let Some((x, y)) = stack.pop() {
        if x == x0 || y == y0 || x == x1 || y == y1 {
            // part of something larger than a hole (or cut by the image's edge)
            return None;
        }
        (bx0, by0, bx1, by1) = (bx0.min(x), by0.min(y), bx1.max(x), by1.max(y));
        for ny in y - 1..=y + 1 {
            for nx in x - 1..=x + 1 {
                let i = (ny - y0) * ww + nx - x0;
                if !mask[i] && differs(nx, ny) {
                    mask[i] = true;
                    stack.push((nx, ny));
                }
            }
        }
    }
    // noise inside a faint hole leaves gaps: what the area encloses belongs to it
    let mut outside = vec![false; ww * wh];
    let mut stack: Vec<usize> = (0..ww * wh)
        .filter(|&i| {
            let (x, y) = (i % ww, i / ww);
            (x == 0 || y == 0 || x == ww - 1 || y == wh - 1) && !mask[i]
        })
        .collect();
    for &i in &stack {
        outside[i] = true;
    }
    while let Some(i) = stack.pop() {
        let (x, y) = (i % ww, i / ww);
        let next = [
            (x > 0).then(|| i - 1),
            (x + 1 < ww).then(|| i + 1),
            (y > 0).then(|| i - ww),
            (y + 1 < wh).then(|| i + ww),
        ];
        for j in next.into_iter().flatten() {
            if !outside[j] && !mask[j] {
                outside[j] = true;
                stack.push(j);
            }
        }
    }
    let enclosed: Vec<bool> = outside.iter().map(|o| !o).collect();
    let (mut area, mut sx, mut sy) = (0usize, 0.0f32, 0.0f32);
    for (i, _) in enclosed.iter().enumerate().filter(|e| *e.1) {
        area += 1;
        sx += (x0 + i % ww) as f32;
        sy += (y0 + i / ww) as f32;
    }
    let (mx, my) = (sx / area as f32, sy / area as f32);

    let (bw, bh) = ((bx1 - bx0 + 1) as f32, (by1 - by0 + 1) as f32);
    let (wide, long) = (bw.min(bh) / k, bw.max(bh) / k);
    if !(WIDE_MM.0..=WIDE_MM.1).contains(&wide)
        || long > MAX_LONG_MM
        || (area as f32) < MIN_FILL * bw * bh
    {
        return None;
    }
    // its core differs from the paper all over: a printed ring ("o") has paper in its middle
    let core = (CORE_SHARE * bw.min(bh)).powi(2);
    let (mut differing, mut all) = (0usize, 0usize);
    for y in by0..=by1 {
        for x in bx0..=bx1 {
            let (dx, dy) = (x as f32 - mx, y as f32 - my);
            if dx * dx + dy * dy <= core {
                all += 1;
                differing += usize::from(distance(at(x, y), paper) >= tolerance * 0.5);
            }
        }
    }
    if all == 0 || (differing as f32) < CORE_FILLED * all as f32 {
        return None;
    }
    let mask = enclosed;

    // grown a little: the soft edge of the rim
    let grow = (GROW_MM * k).ceil().max(1.0) as usize;
    let mut grown = mask.clone();
    for y in 0..wh {
        for x in 0..ww {
            if mask[y * ww + x] {
                for gy in y.saturating_sub(grow)..=(y + grow).min(wh - 1) {
                    for gx in x.saturating_sub(grow)..=(x + grow).min(ww - 1) {
                        grown[gy * ww + gx] = true;
                    }
                }
            }
        }
    }
    let f = work.f as f32;
    Some(Found {
        hole: Hole {
            x: (mx + 0.5) * f,
            y: (my + 0.5) * f,
            width_mm: wide,
            length_mm: long,
        },
        window: (x0, y0, ww, wh),
        scale: work.f,
        mask: grown,
        paper,
        tolerance,
    })
}

/// Holes seen only by the shadow of their rim: on a white backing the hole looks like the paper,
/// and the rim's shadow is a thin crescent along one side (which side depends on how the page was
/// fed and turned). Dark marks near the edges are fitted with a circle; a mark is a hole's shadow
/// when it lies on a circle of hole size ([`ARC_RADIUS_MM`]), spans a crescent's angle
/// ([`ARC_SPAN_DEG`]), the circle's middle is paper and nothing else is close around it.
fn arcs(work: &Work) -> Vec<Found> {
    let (w, h, k) = (work.w, work.h, work.px_mm);
    let lum: Vec<f32> = work.px.iter().map(|&p| luma(p)).collect();
    let win = ((ARC_PAPER_MM * k).round() as usize).max(3) | 1;
    let paper = crate::blank::box_mean(
        &crate::blank::max_filter(&lum, w, h, win),
        w,
        h,
        win * 2 + 1,
    );
    let band = ((EDGE_MM + RING_MM.1 + ARC_CLEAR_MM) * k) as usize;
    let dark: Vec<bool> = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let edge = x.min(w - 1 - x).min(y).min(h - 1 - y);
            edge <= band && paper[i] >= MIN_PAPER && paper[i] - lum[i] >= ARC_DARK
        })
        .collect();

    let mut seen = vec![false; w * h];
    let mut out = Vec::new();
    let (r_lo, r_hi) = (ARC_RADIUS_MM.0 * k, ARC_RADIUS_MM.1 * k);
    let max_area = (std::f32::consts::PI * r_hi * r_hi) as usize;
    for start in 0..w * h {
        if seen[start] || !dark[start] {
            continue;
        }
        // one mark (8-connected)
        let mut px = Vec::new();
        let mut stack = vec![start];
        seen[start] = true;
        while let Some(i) = stack.pop() {
            px.push(i);
            if px.len() > max_area {
                continue;
            }
            let (x, y) = (i % w, i / w);
            for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let j = ny * w + nx;
                    if !seen[j] && dark[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        if px.len() < (r_lo * 2.0) as usize || px.len() > max_area {
            continue;
        }
        if let Some(found) = arc(work, &px, &dark, &lum, &paper) {
            out.push(found);
        }
    }
    out
}

/// A circle through the points (least squares, Kasa's method): centre and radius.
fn fit_circle(pts: &[(f32, f32)]) -> Option<(f32, f32, f32)> {
    let n = pts.len() as f64;
    let (mx, my) = pts.iter().fold((0.0f64, 0.0f64), |(a, b), &(x, y)| {
        (a + f64::from(x) / n, b + f64::from(y) / n)
    });
    let (mut suu, mut svv, mut suv, mut suuu, mut svvv, mut suvv, mut svuu) =
        (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for &(x, y) in pts {
        let (u, v) = (f64::from(x) - mx, f64::from(y) - my);
        suu += u * u;
        svv += v * v;
        suv += u * v;
        suuu += u * u * u;
        svvv += v * v * v;
        suvv += u * v * v;
        svuu += v * u * u;
    }
    let det = suu * svv - suv * suv;
    if det.abs() < 1e-9 {
        return None;
    }
    let (b1, b2) = ((suuu + suvv) / 2.0, (svvv + svuu) / 2.0);
    let uc = (b1 * svv - b2 * suv) / det;
    let vc = (b2 * suu - b1 * suv) / det;
    let r = (uc * uc + vc * vc + (suu + svv) / n).sqrt();
    Some(((uc + mx) as f32, (vc + my) as f32, r as f32))
}

/// The mark `px` as a hole's shadow (see [`arcs`]).
fn arc(work: &Work, px: &[usize], dark: &[bool], lum: &[f32], paper: &[f32]) -> Option<Found> {
    let (w, h, k) = (work.w, work.h, work.px_mm);
    let pts: Vec<(f32, f32)> = px
        .iter()
        .map(|&i| ((i % w) as f32, (i / w) as f32))
        .collect();
    // a thick crescent pulls a circle through all its pixels inwards: the hole's edge is the
    // crescent's outer edge, so the circle is fitted again through its farthest pixel in each
    // direction from the first centre
    let (cx0, cy0, _) = fit_circle(&pts)?;
    let mut farthest = [None::<((f32, f32), f32)>; 36];
    for &p in &pts {
        let (dx, dy) = (p.0 - cx0, p.1 - cy0);
        let bin = (dy.atan2(dx).to_degrees().rem_euclid(360.0) / 10.0) as usize % 36;
        let d = dx * dx + dy * dy;
        if farthest[bin].is_none_or(|(_, f)| d > f) {
            farthest[bin] = Some((p, d));
        }
    }
    let edge: Vec<(f32, f32)> = farthest.iter().flatten().map(|&(p, _)| p).collect();
    let (cx, cy, r) = if edge.len() >= 5 {
        fit_circle(&edge)?
    } else {
        fit_circle(&pts)?
    };
    if !(ARC_RADIUS_MM.0 * k..=ARC_RADIUS_MM.1 * k).contains(&r) {
        return None;
    }
    let dist = |(x, y): (f32, f32)| ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();
    let on = pts
        .iter()
        .filter(|&&p| {
            let d = dist(p);
            d <= r + ARC_FIT_MM * k && d >= r - ARC_THICK_MM * k
        })
        .count();
    if (on as f32) < ARC_ON_CIRCLE * pts.len() as f32 {
        return None;
    }
    // the angle it spans: all but the largest empty stretch of 10-degree steps
    let mut bins = [false; 36];
    for &(x, y) in &pts {
        let a = (y - cy).atan2(x - cx).to_degrees().rem_euclid(360.0);
        bins[(a / 10.0) as usize % 36] = true;
    }
    let mut gap = 0;
    let mut run = 0;
    for i in 0..72 {
        if bins[i % 36] {
            run = 0;
        } else {
            run += 1;
            gap = gap.max(run.min(36));
        }
    }
    let span = (36 - gap) as f32 * 10.0;
    if !(ARC_SPAN_DEG.0..=ARC_SPAN_DEG.1).contains(&span) {
        return None;
    }
    // the middle is paper, and nothing else lies close around
    let outer = pts.iter().map(|&p| dist(p)).fold(0.0, f32::max);
    let clear = outer + ARC_CLEAR_MM * k;
    let (x0, y0) = (
        (cx - clear).floor().max(0.0) as usize,
        (cy - clear).floor().max(0.0) as usize,
    );
    let (x1, y1) = (
        ((cx + clear).ceil() as usize).min(w - 1),
        ((cy + clear).ceil() as usize).min(h - 1),
    );
    let mine: std::collections::HashSet<usize> = px.iter().copied().collect();
    let (mut middle, mut middle_paper, mut ring, mut ring_marks) = (0usize, 0usize, 0usize, 0usize);
    let mut ring_colours = Vec::new();
    for y in y0..=y1 {
        for x in x0..=x1 {
            let i = y * w + x;
            let d = dist((x as f32, y as f32));
            if d <= r * ARC_MIDDLE {
                middle += 1;
                middle_paper += usize::from(!dark[i] && paper[i] - lum[i] < ARC_DARK);
            } else if d > outer + 0.8 * k && d <= clear {
                ring += 1;
                ring_marks += usize::from(dark[i] && !mine.contains(&i));
                ring_colours.push(work.px[i]);
            }
        }
    }
    if middle == 0
        || ring == 0
        || (middle_paper as f32) < ARC_MIDDLE_PAPER * middle as f32
        || ring_marks as f32 > ARC_CLEAR * ring as f32
    {
        return None;
    }

    // to fill: the disc out to the arc's outer edge and the arc itself, grown a little, and dark
    // specks at the hole's other rim (its faint far edge, a fibre)
    let grow = (GROW_MM * k).ceil().max(1.0);
    let specks = outer + ARC_SPECKS_MM * k;
    let reach = specks.max(outer + grow);
    let (wx0, wy0) = (
        (cx - reach - 1.0).floor().max(0.0) as usize,
        (cy - reach - 1.0).floor().max(0.0) as usize,
    );
    let (wx1, wy1) = (
        ((cx + reach + 1.0).ceil() as usize).min(w - 1),
        ((cy + reach + 1.0).ceil() as usize).min(h - 1),
    );
    let (ww, wh) = (wx1 - wx0 + 1, wy1 - wy0 + 1);
    let mut mask = vec![false; ww * wh];
    for y in wy0..=wy1 {
        for x in wx0..=wx1 {
            let near_arc = pts
                .iter()
                .any(|&(px_, py)| (px_ - x as f32).abs() <= grow && (py - y as f32).abs() <= grow);
            let d = dist((x as f32, y as f32));
            mask[(y - wy0) * ww + x - wx0] =
                d <= outer + grow || near_arc || (dark[y * w + x] && d <= specks);
        }
    }
    let f = work.f as f32;
    Some(Found {
        hole: Hole {
            x: (cx + 0.5) * f,
            y: (cy + 0.5) * f,
            width_mm: 2.0 * outer / k,
            length_mm: 2.0 * outer / k,
        },
        window: (wx0, wy0, ww, wh),
        scale: work.f,
        mask,
        paper: median(ring_colours),
        tolerance: ARC_DARK,
    })
}

/// The holes that belong to a row along an edge (see the module notes).
fn rows(work: &Work, found: Vec<Found>) -> Vec<Found> {
    let f = work.f as f32;
    let mm = work.px_mm * f;
    let (wmm, hmm) = (work.w as f32 * f / mm, work.h as f32 * f / mm);
    // for each: its edge (0 left, 1 right, 2 top, 3 bottom), distance from it, place along it
    let placed: Vec<(usize, f32, f32)> = found
        .iter()
        .map(|d| {
            let (x, y) = (d.hole.x / mm, d.hole.y / mm);
            [(0, x, y), (1, wmm - x, y), (2, y, x), (3, hmm - y, x)]
                .into_iter()
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap_or((0, x, y))
        })
        .collect();
    let mut keep = vec![false; found.len()];
    for edge in 0..4 {
        let on: Vec<usize> = (0..found.len()).filter(|&i| placed[i].0 == edge).collect();
        if on.len() > MAX_PER_EDGE {
            continue;
        }
        for (n, &i) in on.iter().enumerate() {
            for &j in &on[n + 1..] {
                let (a, b) = (placed[i], placed[j]);
                let gap = (a.2 - b.2).abs();
                let spaced = SPACINGS_MM
                    .iter()
                    .any(|s| (1..=3).any(|m| (gap - s * m as f32).abs() <= SPACING_TOLERANCE_MM));
                if (a.1 - b.1).abs() <= ROW_MM && spaced {
                    keep[i] = true;
                    keep[j] = true;
                }
            }
        }
    }
    found
        .into_iter()
        .zip(keep)
        .filter_map(|(f, k)| k.then_some(f))
        .collect()
}

/// Fills a hole with the paper around it (see the module notes).
fn fill(img: &mut RgbImage, dpi: u16, found: &Found) {
    let (iw, ih) = (img.width() as i64, img.height() as i64);
    let (wx, wy, ww, wh) = found.window;
    let scale = found.scale as i64;
    let masked = |x: i64, y: i64| -> bool {
        if x < 0 || y < 0 {
            return false;
        }
        let (mx, my) = (x / scale - wx as i64, y / scale - wy as i64);
        mx >= 0
            && my >= 0
            && (mx as usize) < ww
            && (my as usize) < wh
            && found.mask[my as usize * ww + mx as usize]
    };
    let reach = (REACH_MM * f32::from(dpi.max(1)) / 25.4) as i64;
    let paper = found.paper;
    // print next to the hole is not drawn into it
    let far = (2.0 * found.tolerance).max(25.0);
    let (x0, y0) = (wx as i64 * scale, wy as i64 * scale);
    let (x1, y1) = (
        ((wx + ww) as i64 * scale).min(iw),
        ((wy + wh) as i64 * scale).min(ih),
    );
    let mut out = Vec::new();
    for y in y0..y1 {
        for x in x0..x1 {
            if !masked(x, y) {
                continue;
            }
            let mut sum = [0.0f32; 3];
            let mut weight = 0.0f32;
            for (dx, dy) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
                let mut d = 1;
                while d <= reach {
                    let (sx, sy) = (x + dx * d, y + dy * d);
                    if sx < 0 || sy < 0 || sx >= iw || sy >= ih {
                        break;
                    }
                    if !masked(sx, sy) {
                        let p = img.get_pixel(sx as u32, sy as u32).0.map(f32::from);
                        let p = if distance(p, paper) > far { paper } else { p };
                        let wgt = 1.0 / d as f32;
                        for c in 0..3 {
                            sum[c] += p[c] * wgt;
                        }
                        weight += wgt;
                        break;
                    }
                    d += 1;
                }
            }
            let v = if weight > 0.0 {
                sum.map(|s| s / weight)
            } else {
                paper
            };
            out.push((x, y, v));
        }
    }
    for (x, y, v) in out {
        img.put_pixel(
            x as u32,
            y as u32,
            image::Rgb(v.map(|c| c.round().clamp(0.0, 255.0) as u8)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    /// A synthetic scan drawn in millimetres.
    struct Scan {
        dpi: u16,
        img: RgbImage,
    }

    /// The feeder behind a hole, as on the iX1600.
    const FEEDER: [u8; 3] = [226, 232, 236];

    impl Scan {
        /// Paper that is not quite white (soft shading and sensor noise), in `tint` when given.
        fn paper(dpi: u16, w_mm: f32, h_mm: f32, tint: Option<[u8; 3]>) -> Scan {
            let k = f32::from(dpi) / 25.4;
            let (w, h) = ((w_mm * k) as u32, (h_mm * k) as u32);
            let base = tint.unwrap_or([244, 244, 247]).map(f32::from);
            let mut seed = 777u32;
            let img = RgbImage::from_fn(w, h, |x, y| {
                let (u, v) = (x as f32 / k, y as f32 / k);
                let shade =
                    6.0 * (u / 23.0).sin() * (v / 31.0).cos() + 4.0 * ((u + v) / 17.0).sin();
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                let noise = ((seed >> 16) % 9) as f32 - 4.0;
                Rgb(base.map(|b| (b + shade + noise).clamp(0.0, 255.0) as u8))
            });
            Scan { dpi, img }
        }

        fn k(&self) -> f32 {
            f32::from(self.dpi) / 25.4
        }

        /// Blends pixels inside the shape towards `to` by `a` (0..1).
        fn paint(&mut self, to: [u8; 3], a: f32, inside: impl Fn(f32, f32) -> bool) {
            let k = self.k();
            for (x, y, p) in self.img.enumerate_pixels_mut() {
                if inside(x as f32 / k, y as f32 / k) {
                    for c in 0..3 {
                        let from = f32::from(p.0[c]);
                        p.0[c] = (from + (f32::from(to[c]) - from) * a) as u8;
                    }
                }
            }
        }

        /// A hole at (cx, cy), `d` mm wide and `tall` long, showing `behind`; the rim casts a
        /// shadow at its top. A torn hole has a ragged shadow and a bent flap below it.
        fn hole(&mut self, (cx, cy): (f32, f32), d: f32, tall: f32, behind: [u8; 3], torn: bool) {
            let (a, b) = (d / 2.0, tall / 2.0);
            let r = move |u: f32, v: f32| (((u - cx) / a).powi(2) + ((v - cy) / b).powi(2)).sqrt();
            self.paint(behind, 1.0, |u, v| r(u, v) <= 1.0);
            let rim = if torn { 0.32 } else { 0.18 };
            self.paint([0, 0, 0], 0.66, |u, v| {
                let ragged = if torn {
                    0.08 * ((u - cx) * 5.0).sin()
                } else {
                    0.0
                };
                let q = r(u, v);
                v < cy + b * 0.2 && q <= 1.0 && q > 1.0 - rim - ragged
            });
            if torn {
                self.paint([0, 0, 0], 0.24, |u, v| {
                    v > cy + b
                        && v < cy + b + 3.0
                        && (u - cx).abs() < a * (1.0 - (v - cy - b) / 3.0)
                });
            }
        }

        /// A hole on a scanner with a white backing: paper colour inside, only the shadow of its
        /// rim shows, a crescent `d` mm wide and up to 1.5 mm thick on the side `towards` points to
        /// ((0, -1) the top, (0, 1) the bottom, (-1, 0) the left).
        fn shadow_hole(&mut self, (cx, cy): (f32, f32), d: f32, towards: (f32, f32), dark: f32) {
            let r = d / 2.0;
            let (ox, oy) = (-towards.0 * 1.5, -towards.1 * 1.5);
            self.paint([60, 60, 66], dark, |u, v| {
                let inside = (u - cx).powi(2) + (v - cy).powi(2) <= r * r;
                let shifted = (u - cx - ox).powi(2) + (v - cy - oy).powi(2) <= r * r;
                inside && !shifted
            });
        }

        /// A filled disc of print.
        fn dot(&mut self, (cx, cy): (f32, f32), d: f32) {
            self.paint([20, 20, 25], 1.0, |u, v| {
                (u - cx).powi(2) + (v - cy).powi(2) <= d * d / 4.0
            });
        }

        /// A printed "o": a ring `d` mm wide with a stroke of `t` mm.
        fn ring(&mut self, (cx, cy): (f32, f32), d: f32, t: f32) {
            self.paint([20, 20, 25], 1.0, |u, v| {
                let r = ((u - cx).powi(2) + (v - cy).powi(2)).sqrt();
                r <= d / 2.0 && r >= d / 2.0 - t
            });
        }

        /// Rows of letter-like shapes from (x, y), `size` mm tall, over `width` mm.
        fn text(&mut self, (x, y): (f32, f32), size: f32, width: f32, rows: usize) {
            let stroke = size * 0.13;
            let wid = size * 0.6;
            for row in 0..rows {
                let top = y + row as f32 * size * 1.6;
                self.paint([25, 25, 30], 1.0, |u, v| {
                    if v < top || v >= top + size || u < x || u >= x + width {
                        return false;
                    }
                    let i = ((u - x) / (wid * 1.35)) as usize;
                    let lx = (u - x) - i as f32 * wid * 1.35;
                    if lx >= wid || i % 7 == 6 {
                        return false;
                    }
                    let ly = v - top;
                    lx < stroke || lx > wid - stroke || ly < stroke || ly > size - stroke
                });
            }
        }

        /// The darkest channel value within `r` mm of (x, y) mm.
        fn darkest(&self, (x, y): (f32, f32), r: f32) -> u8 {
            let k = self.k();
            let mut m = 255;
            let (x0, x1) = (((x - r) * k) as u32, ((x + r) * k) as u32);
            let (y0, y1) = (((y - r) * k) as u32, ((y + r) * k) as u32);
            for yy in y0..=y1 {
                for xx in x0..=x1 {
                    m = m.min(*self.img.get_pixel(xx, yy).0.iter().min().unwrap());
                }
            }
            m
        }

        /// Through the scanner's JPEG and back, as a page arrives.
        fn scanned(&self) -> RgbImage {
            let mut out = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80)
                .encode_image(&self.img)
                .unwrap();
            crate::page::decode(&out).unwrap()
        }

        /// The holes removed from the scanned page; the page is kept as filled.
        fn remove(&mut self) -> Vec<Hole> {
            let mut img = self.scanned();
            let holes = remove(&mut img, self.dpi);
            self.img = img;
            holes
        }
    }

    fn a4(dpi: u16) -> Scan {
        Scan::paper(dpi, 210.0, 297.0, None)
    }

    /// Asserts that the holes found lie at `want` (mm), within 1 mm.
    fn assert_at(holes: &[Hole], dpi: u16, want: &[(f32, f32)]) {
        let k = f32::from(dpi) / 25.4;
        let got: Vec<(f32, f32)> = holes.iter().map(|h| (h.x / k, h.y / k)).collect();
        assert_eq!(got.len(), want.len(), "{dpi} dpi: {got:?}");
        for w in want {
            assert!(
                got.iter()
                    .any(|g| (g.0 - w.0).abs() <= 1.0 && (g.1 - w.1).abs() <= 1.0),
                "{dpi} dpi: {w:?} not in {got:?}"
            );
        }
    }

    /// Whether the area of a hole is paper again: nothing darker than the paper's shading.
    fn filled(s: &Scan, at: (f32, f32), r: f32) -> bool {
        s.darkest(at, r) >= 222
    }

    #[test]
    fn two_holes_at_the_left_edge_are_found_and_filled() {
        for dpi in [150, 300, 600] {
            let mut s = a4(dpi);
            s.text((25.0, 30.0), 3.0, 160.0, 30);
            for cy in [108.5, 188.5] {
                s.hole((12.0, cy), 5.5, 5.5, FEEDER, false);
            }
            let holes = s.remove();
            assert_at(&holes, dpi, &[(12.0, 108.5), (12.0, 188.5)]);
            for h in &holes {
                assert!((4.5..=7.0).contains(&h.width_mm), "{h:?}");
            }
            for cy in [108.5, 188.5] {
                assert!(
                    filled(&s, (12.0, cy), 3.5),
                    "{dpi} dpi: {}",
                    s.darkest((12.0, cy), 3.5)
                );
            }
            // the text stays
            assert!(s.darkest((40.0, 31.5), 1.5) < 80);
        }
    }

    #[test]
    fn four_holes_at_the_left_and_us_or_two_holes_at_the_top() {
        // four holes 80 mm apart along the left edge
        let mut s = a4(300);
        for cy in [28.5, 108.5, 188.5, 268.5] {
            s.hole((11.0, cy), 6.0, 6.0, FEEDER, false);
        }
        assert_eq!(s.remove().len(), 4);
        for cy in [28.5, 108.5, 188.5, 268.5] {
            assert!(filled(&s, (11.0, cy), 3.5));
        }

        // a sheet lying across: three holes 108 mm apart at the top edge
        let mut s = Scan::paper(300, 297.0, 210.0, None);
        for cx in [40.5, 148.5, 256.5] {
            s.hole((cx, 10.0), 6.3, 6.3, FEEDER, false);
        }
        assert_at(
            &s.remove(),
            300,
            &[(40.5, 10.0), (148.5, 10.0), (256.5, 10.0)],
        );

        // two holes at the top of a page turned upside down, 2 mm closer to the edge than ISO
        let mut s = a4(300);
        for cx in [65.0, 145.0] {
            s.hole((cx, 297.0 - 10.0), 5.0, 5.0, FEEDER, false);
        }
        assert_eq!(s.remove().len(), 2);
    }

    #[test]
    fn torn_holes_black_holes_and_holes_on_coloured_paper() {
        let mut s = a4(300);
        for cy in [108.5, 188.5] {
            s.hole((12.0, cy), 6.0, 9.5, FEEDER, true);
        }
        let holes = s.remove();
        assert_eq!(holes.len(), 2, "{holes:?}");
        for cy in [108.5, 188.5] {
            assert!(
                filled(&s, (12.0, cy), 3.0),
                "{}",
                s.darkest((12.0, cy), 3.0)
            );
            // the flap below is gone too
            assert!(s.darkest((12.0, cy + 6.0), 1.0) >= 215);
        }

        // a scanner with a black background
        let mut s = a4(300);
        for cy in [108.5, 188.5] {
            s.hole((12.0, cy), 5.5, 5.5, [12, 12, 14], false);
        }
        assert_eq!(s.remove().len(), 2);
        assert!(filled(&s, (12.0, 108.5), 3.5));

        // pale yellow paper: the grey feeder differs in colour more than in brightness
        let mut s = Scan::paper(300, 210.0, 297.0, Some([246, 236, 170]));
        for cy in [108.5, 188.5] {
            s.hole((12.0, cy), 5.5, 5.5, FEEDER, false);
        }
        assert_eq!(s.remove().len(), 2);
        let k = 300.0 / 25.4;
        let p = s.img.get_pixel((12.0 * k) as u32, (108.5 * k) as u32).0;
        assert!(
            p[2] < 195 && p[0] > 230,
            "filled with the paper's yellow: {p:?}"
        );
    }

    /// Whether no pixel within `r` mm of (x, y) mm is darker than the paper's shading.
    fn clean_around(s: &Scan, at: (f32, f32), r: f32) -> bool {
        s.darkest(at, r) >= 226
    }

    #[test]
    fn holes_seen_only_by_their_shadow_on_a_white_backing() {
        // white paper, the backing behind the holes just as white: a thin crescent at the top
        for (dpi, white) in [(300, true), (300, false), (150, true), (600, false)] {
            let mut s = if white {
                Scan::paper(dpi, 210.0, 297.0, Some([252, 252, 252]))
            } else {
                a4(dpi)
            };
            s.text((25.0, 30.0), 3.0, 160.0, 30);
            for cy in [108.5, 188.5] {
                s.shadow_hole((11.5, cy), 5.6, (0.0, -1.0), 0.55);
            }
            let holes = s.remove();
            assert_at(&holes, dpi, &[(11.5, 108.5), (11.5, 188.5)]);
            for cy in [108.5, 188.5] {
                assert!(
                    clean_around(&s, (11.5, cy), 3.5),
                    "{dpi} dpi: {}",
                    s.darkest((11.5, cy), 3.5)
                );
            }
            assert!(s.darkest((40.0, 31.5), 1.5) < 80, "the text stays");
        }
    }

    #[test]
    fn faint_thick_shadows_on_raw_paper_before_cleaning() {
        // as the iX1600 sends a page: paper about 250 with shading and noise, the white backing
        // a little lighter than the paper inside the hole, the rim's shadow thick at its top and
        // faint at its soft edge
        for (dpi, towards) in [(300, (0.0, -1.0)), (300, (0.0, 1.0)), (600, (0.0, -1.0))] {
            let mut s = Scan::paper(dpi, 210.0, 297.0, Some([247, 247, 249]));
            for cy in [109.5, 190.0] {
                let (cx, r) = (11.5, 2.8);
                s.paint([255, 255, 255], 1.0, |u, v| {
                    (u - cx).powi(2) + (v - cy).powi(2) <= r * r
                });
                // the wall of the hole: a wide, soft crescent
                let (ox, oy) = (-towards.0 * 1.9, -towards.1 * 1.9);
                s.paint([90, 90, 96], 0.45, |u, v| {
                    let inside = (u - cx).powi(2) + (v - cy).powi(2) <= r * r;
                    let shifted = (u - cx - ox).powi(2) + (v - cy - oy).powi(2) <= r * r;
                    inside && !shifted
                });
                s.paint([150, 150, 156], 0.3, |u, v| {
                    let d = ((u - cx).powi(2) + (v - cy).powi(2)).sqrt();
                    let side = (u - cx) * towards.0 + (v - cy) * towards.1;
                    d <= r + 0.3 && d > r - 0.3 && side > 0.0
                });
            }
            s.text((25.0, 30.0), 3.0, 160.0, 30);
            let before = s.scanned();
            let holes = s.remove();
            assert_at(&holes, dpi, &[(11.5, 109.5), (11.5, 190.0)]);
            for cy in [109.5, 190.0] {
                assert!(
                    clean_around(&s, (11.5, cy), 3.5),
                    "{dpi} dpi: {}",
                    s.darkest((11.5, cy), 3.5)
                );
            }
            // nothing changed away from the holes
            let k = f32::from(dpi) / 25.4;
            for (x, y, p) in s.img.enumerate_pixels() {
                if p != before.get_pixel(x, y) {
                    let (u, v) = (x as f32 / k, y as f32 / k);
                    let near = [109.5, 190.0]
                        .iter()
                        .any(|cy| (u - 11.5).powi(2) + (v - cy).powi(2) <= 5.0f32.powi(2));
                    assert!(near, "{dpi} dpi: changed at ({u:.1}, {v:.1}) mm");
                }
            }
        }
    }

    #[test]
    fn shadow_holes_of_a_page_fed_the_other_way_or_turned() {
        // the page turned half way: holes at the right edge, their shadow at the bottom
        let mut s = a4(300);
        for cy in [108.5, 188.5] {
            s.shadow_hole((210.0 - 11.0, cy), 5.5, (0.0, 1.0), 0.5);
        }
        assert_at(&s.remove(), 300, &[(199.0, 108.5), (199.0, 188.5)]);

        // turned a quarter: holes at the top edge, the shadow on their left
        let mut s = Scan::paper(300, 297.0, 210.0, None);
        for cx in [108.5, 188.5] {
            s.shadow_hole((cx, 12.0), 5.8, (-1.0, 0.0), 0.5);
        }
        assert_at(&s.remove(), 300, &[(108.5, 12.0), (188.5, 12.0)]);
    }

    #[test]
    fn arcs_that_are_print_stay() {
        let mut s = a4(300);
        // a lone shadow-like arc with no partner
        s.shadow_hole((11.5, 60.0), 5.6, (0.0, -1.0), 0.55);
        // two arcs 80 mm apart, but inside a word: letters right next to them
        for cy in [120.0, 200.0] {
            s.shadow_hole((12.0, cy), 5.6, (0.0, -1.0), 0.9);
            s.text((15.5, cy - 2.5), 3.0, 20.0, 1);
        }
        // rings ("O") 80 mm apart near the other edge: whole circles, no arcs
        s.ring((198.0, 100.0), 5.6, 0.6);
        s.ring((198.0, 180.0), 5.6, 0.6);
        // half-filled discs ("D" shapes) 80 mm apart
        for cy in [40.0, 120.0] {
            s.paint([20, 20, 25], 1.0, |u, v| {
                (u - 198.0).powi(2) + (v - cy).powi(2) <= 2.8f32.powi(2) && v < cy
            });
        }
        let before = s.scanned();
        let holes = s.remove();
        assert!(holes.is_empty(), "{holes:?}");
        assert!(s.img == before);
    }

    #[test]
    fn faint_holes_with_a_shadow_are_found() {
        // the feeder barely darker than the paper: the rim's shadow shows the hole
        let mut s = a4(300);
        for cy in [108.5, 188.5] {
            s.hole((12.0, cy), 5.5, 5.5, [236, 238, 241], false);
        }
        assert_eq!(s.remove().len(), 2);
        assert!(filled(&s, (12.0, 108.5), 3.5));
    }

    #[test]
    fn text_in_the_margin_beside_the_holes_stays() {
        let mut s = a4(300);
        // a note written in the margin between the holes and print starting 18 mm in
        s.text((6.0, 130.0), 2.5, 12.0, 6);
        s.text((18.0, 40.0), 3.0, 170.0, 50);
        for cy in [108.5, 188.5] {
            s.hole((12.0, cy), 5.5, 5.5, FEEDER, false);
        }
        let before = s.scanned();
        let holes = s.remove();
        assert_eq!(holes.len(), 2);
        // nothing but the holes changed
        let k = 300.0 / 25.4;
        let mut changed = 0;
        for (x, y, p) in s.img.enumerate_pixels() {
            if p != before.get_pixel(x, y) {
                let (u, v) = (x as f32 / k, y as f32 / k);
                let near = [108.5, 188.5]
                    .iter()
                    .any(|cy| (u - 12.0).powi(2) + (v - cy).powi(2) <= 4.0f32.powi(2));
                assert!(near, "changed at ({u:.1}, {v:.1}) mm");
                changed += 1;
            }
        }
        assert!(changed > 0);
        assert!(s.darkest((10.0, 131.0), 1.0) < 80, "the note stays");
    }

    #[test]
    fn dots_letters_and_a_lone_disc_near_the_edge_stay() {
        let mut s = a4(300);
        // bullets of a list, 12 mm from the edge
        for i in 0..10 {
            s.dot((12.0, 40.0 + i as f32 * 8.0), 2.0);
        }
        // a large "o" and an "O" in a heading at the edge, 80 mm apart
        s.ring((12.0, 150.0), 5.5, 0.8);
        s.ring((12.0, 230.0), 5.5, 0.8);
        // one filled disc of a hole's size with no partner (a logo dot)
        s.dot((14.0, 270.0), 5.5);
        // discs in a row at a spacing no punch uses
        s.dot((200.0, 30.0), 5.5);
        s.dot((200.0, 125.0), 5.5);
        let before = s.scanned();
        let holes = s.remove();
        assert!(holes.is_empty(), "{holes:?}");
        assert!(s.img == before, "the page stays as it is");

        // a row of seven discs along an edge is print, even where two are 80 mm apart
        let mut s = a4(300);
        for i in 0..7 {
            s.dot((12.0, 20.0 + i as f32 * 40.0), 5.5);
        }
        assert!(s.remove().is_empty());
    }

    #[test]
    fn a_photo_stays_as_it_is() {
        let k = 300.0 / 25.4;
        let (w, h) = ((150.0 * k) as u32, (100.0 * k) as u32);
        let img = RgbImage::from_fn(w, h, |x, y| {
            let (u, v) = (x as f32 / k, y as f32 / k);
            Rgb([
                (128.0 + 100.0 * (u / 9.0).sin()) as u8,
                (128.0 + 90.0 * (v / 7.0).cos()) as u8,
                (128.0 + 80.0 * ((u + v) / 5.0).sin()) as u8,
            ])
        });
        let mut s = Scan { dpi: 300, img };
        // dark round spots in the picture, where holes would be
        for cy in [20.0, 100.0 - 20.0] {
            s.dot((12.0, cy), 5.5);
        }
        let before = s.scanned();
        assert!(s.remove().is_empty());
        assert!(s.img == before);
    }

    #[test]
    fn a_page_takes_little_time() {
        let mut s = a4(300);
        s.text((25.0, 30.0), 3.0, 160.0, 40);
        for cy in [108.5, 188.5] {
            s.hole((12.0, cy), 5.5, 5.5, FEEDER, false);
        }
        let mut img = s.scanned();
        let started = std::time::Instant::now();
        assert_eq!(remove(&mut img, 300).len(), 2);
        let took = started.elapsed();
        eprintln!("A4 at 300 dpi: {} ms", took.as_millis());
        assert!(took < std::time::Duration::from_millis(1500), "{took:?}");
    }

    #[test]
    fn tiny_pages_have_no_holes() {
        let mut img = RgbImage::from_pixel(5, 5, Rgb([250, 250, 250]));
        assert!(remove(&mut img, 300).is_empty());
        let mut img = RgbImage::new(0, 0);
        assert!(remove(&mut img, 300).is_empty());
    }
}
