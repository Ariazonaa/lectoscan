//! The paper on a backing that is clearly not white (the grey-green one of a ScanSnap S1500, a
//! black lid): [`crate::crop`] looks for paper on the nearly white one of an iX1600.
//!
//! The scan's outermost pixels tell the backing's colour. Coming from each side, the paper begins
//! where it is no darker than that and of another colour, and those places have to lie on four straight lines at right
//! angles. Two of them may be wavy or lie outside the scan: the others tell the turn. Cut is only what is plain backing: with anything else beside the paper the scan stays
//! whole.

use image::{Rgb, RgbImage, imageops};

use crate::crop::Paper;

/// Pixels the search works with per mm.
const PER_MM: f32 = 3.0;
/// Width of the feeders all of this was measured on.
const FEEDER_MM: f32 = 221.0;
/// A backing lighter than this counts as white.
const NOT_WHITE: f32 = 205.0;
/// Steps a pixel of the backing may be off its colour, in any channel.
const NOISE: i32 = 16;
/// Steps the paper may be darker than the backing where its shadow fades out on it. It has another
/// colour then.
const SHADED: f32 = 4.0;
/// Share of the scan's outermost pixels that show the backing.
const RING: f32 = 0.7;
/// Share of the places found along a side that lie on its line.
const ON_LINE: f32 = 0.6;
/// How far a place may be off the line (mm).
const OFF_LINE_MM: f32 = 0.6;
/// Largest turn, and how much a side may differ from it (degrees): a sheet slips while it is fed,
/// and then its ends are not square to its sides.
const MAX_TURN: f32 = 12.0;
const SAME_TURN: f32 = 0.8;
/// How far a side that is not straight may go in and out (mm), and how far a corner of the paper may
/// lie outside the scan.
const WAVES_MM: f32 = 10.0;
const OUTSIDE_MM: f32 = 8.0;
/// Shortest side of paper looked for (mm).
const MIN_SIDE_MM: f32 = 25.0;
/// The paper's shadow reaches this far (mm).
const SHADOW_MM: f32 = 3.0;
/// Farther out, up to here (mm), it only dims the backing, to this share at most.
const SOFT_SHADOW_MM: f32 = 8.0;
const DIMMED: f32 = 0.6;
/// Share of what lies beside the paper that may be dust.
const DUST: f32 = 0.003;
/// How far inside the paper a side without print is cut (mm): no line of shadow stays.
const INSIDE_MM: f32 = 0.6;

/// A straight side: `at + slope * along`.
#[derive(Clone, Copy)]
struct Line {
    at: f32,
    slope: f32,
}

fn luma(p: Rgb<u8>) -> f32 {
    let [r, g, b] = p.0.map(f32::from);
    0.299 * r + 0.587 * g + 0.114 * b
}

fn is_plain(p: Rgb<u8>, backing: Rgb<u8>) -> bool {
    p.0.iter()
        .zip(backing.0)
        .all(|(&a, b)| (i32::from(a) - i32::from(b)).abs() <= NOISE)
}

/// Whether a pixel is the backing with less light on it: darker, of the same colour.
fn dimmed(p: Rgb<u8>, backing: Rgb<u8>) -> bool {
    let share = luma(p) / luma(backing).max(1.0);
    share >= DIMMED
        && p.0
            .iter()
            .zip(backing.0)
            .all(|(&a, b)| (f32::from(a) - f32::from(b) * share).abs() <= NOISE as f32)
}

fn median(v: &mut [f32]) -> Option<f32> {
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied()
}

/// The line most of the places `(along, at)` lie on.
fn line(places: &[(f32, f32)], off: f32, least: usize) -> Option<Line> {
    if places.len() < least.max(8) {
        return None;
    }
    let half = places.len() / 2;
    let mut slopes: Vec<f32> = places[..places.len() - half]
        .iter()
        .zip(&places[half..])
        .map(|(a, b)| (b.1 - a.1) / (b.0 - a.0))
        .collect();
    let slope = median(&mut slopes)?;
    let mut ats: Vec<f32> = places.iter().map(|p| p.1 - slope * p.0).collect();
    let mut l = Line {
        at: median(&mut ats)?,
        slope,
    };
    let mut on = 0;
    for _ in 0..3 {
        let good: Vec<&(f32, f32)> = places
            .iter()
            .filter(|p| (p.1 - l.at - l.slope * p.0).abs() <= off)
            .collect();
        on = good.len();
        let n = on as f32;
        let (mx, my) = good
            .iter()
            .fold((0.0, 0.0), |s, p| (s.0 + p.0 / n, s.1 + p.1 / n));
        let (xy, xx) = good.iter().fold((0.0, 0.0), |s, p| {
            (s.0 + (p.0 - mx) * (p.1 - my), s.1 + (p.0 - mx).powi(2))
        });
        if on < 8 || xx <= 0.0 {
            return None;
        }
        l = Line {
            at: my - xy / xx * mx,
            slope: xy / xx,
        };
    }
    (on as f32 >= ON_LINE * places.len() as f32).then_some(l)
}

/// The paper found, and its sides.
struct Found {
    paper: Paper,
    /// Left, right, top and bottom in the reduced scan, where the cut begins.
    lines: [Line; 4],
    /// Where the paper begins along each side that is not straight.
    wavy: [Option<Vec<f32>>; 4],
    backing: Rgb<u8>,
    /// Pixels of the scan for one of the reduced scan.
    scale: (f32, f32),
    colour: Rgb<u8>,
}

/// How far inside the paper a place is, seen from side `k`.
fn inside(l: &Line, k: usize, x: f32, y: f32) -> f32 {
    let (along, at) = if k < 2 { (y, x) } else { (x, y) };
    let d = (at - l.at - l.slope * along) * l.slope.atan().cos();
    if k.is_multiple_of(2) { d } else { -d }
}

/// The paper in the scan, as it is to be cut (see [`find`]).
pub(crate) fn paper(rgb: &RgbImage) -> Option<Paper> {
    Some(find(rgb)?.paper)
}

/// The paper cut out straight, and where it lay. Backing left in a corner of the cut, where the
/// paper is not square, takes the paper's colour.
pub(crate) fn cut(rgb: &RgbImage) -> Option<(RgbImage, Paper)> {
    let f = find(rgb)?;
    let p = f.paper;
    let mut out = crate::crop::cut_filled(rgb, &p, f.colour);
    let (s, c) = p.angle.to_radians().sin_cos();
    let (w, h) = (p.width / 2.0, p.height / 2.0);
    for (i, j, px) in out.enumerate_pixels_mut() {
        let (u, v) = (i as f32 + 0.5 - w, j as f32 + 0.5 - h);
        let x = (p.cx + u * c - v * s) / f.scale.0;
        let y = (p.cy + u * s + v * c) / f.scale.1;
        // between the waves only what is plain backing: nothing on the paper is painted over
        let waved = || {
            is_plain(*px, f.backing)
                && f.wavy.iter().enumerate().any(|(k, from)| {
                    let (along, at) = if k < 2 { (y, x) } else { (x, y) };
                    let from = from.as_ref().and_then(|v| v.get(along.max(0.0) as usize));
                    from.is_some_and(|&b| {
                        if k.is_multiple_of(2) {
                            at < b + 2.0
                        } else {
                            at > b - 2.0
                        }
                    })
                })
        };
        if (0..4).any(|k| inside(&f.lines[k], k, x, y) < 0.0) || waved() {
            *px = f.colour;
        }
    }
    Some((out, p))
}

/// Looks for the paper; `None` when the backing is white, no paper is found
/// for sure, or something else lies beside it.
fn find(rgb: &RgbImage) -> Option<Found> {
    let (fw, fh) = rgb.dimensions();
    let scale = (FEEDER_MM * PER_MM / fw as f32).min(1.0);
    let (w, h) = (
        (fw as f32 * scale).round() as u32,
        (fh as f32 * scale).round() as u32,
    );
    if w < 60 || h < 60 {
        return None;
    }
    let small = imageops::thumbnail(rgb, w, h);
    let mut ring: [Vec<f32>; 3] = Default::default();
    let mut edge = Vec::new();
    for (x, y, p) in small.enumerate_pixels() {
        if x < 2 || y < 2 || x + 2 >= w || y + 2 >= h {
            edge.push(*p);
            for (r, c) in ring.iter_mut().zip(p.0) {
                r.push(c.into());
            }
        }
    }
    let [r, g, b] = ring.each_mut().map(|c| median(c).unwrap_or(255.0) as u8);
    let backing = Rgb([r, g, b]);
    let base = luma(backing);
    if base > NOT_WHITE {
        return None;
    }
    let plain = |p: Rgb<u8>| is_plain(p, backing);
    let light = |x: u32, y: u32| {
        let p = *small.get_pixel(x, y);
        !plain(p) && luma(p) >= base - SHADED
    };
    let shown = edge.iter().filter(|p| plain(**p)).count();
    if (shown as f32) < RING * edge.len() as f32 {
        return None;
    }
    // where the paper begins, seen from the left, right, top and bottom
    let begins = |along: u32, k: usize| -> Option<f32> {
        let long = if k < 2 { w } else { h };
        let at = |i: u32| if k.is_multiple_of(2) { i } else { long - 1 - i };
        let is = |i: u32| {
            if k < 2 {
                light(at(i), along)
            } else {
                light(along, at(i))
            }
        };
        let i = (0..long - 2).find(|&i| (i..i + 3).all(is))?;
        Some(if k.is_multiple_of(2) {
            i as f32
        } else {
            (long - i) as f32
        })
    };
    let least = (MIN_SIDE_MM * PER_MM) as usize;
    let places: [Vec<(f32, f32)>; 4] = std::array::from_fn(|k| {
        (0..if k < 2 { h } else { w })
            .filter_map(|i| Some((i as f32 + 0.5, begins(i, k)?)))
            .collect()
    });
    // where the paper runs out of the scan there is no edge
    let ends = [0.0, w as f32, 0.0, h as f32];
    let free = |k: usize| -> Vec<(f32, f32)> {
        let shown = |p: &&(f32, f32)| (p.1 - ends[k]).abs() > 1.5;
        places[k].iter().filter(shown).copied().collect()
    };
    let turn_of = |l: &Line, k: usize| {
        let t = l.slope.atan().to_degrees();
        if k < 2 { -t } else { t }
    };
    let straight: [Option<Line>; 4] =
        std::array::from_fn(|k| line(&free(k), OFF_LINE_MM * PER_MM, least));
    // the longer sides tell the turn best
    let pair = |a: usize| {
        let t: Vec<f32> = (a..a + 2)
            .filter_map(|k| Some(turn_of(straight[k].as_ref()?, k)))
            .collect();
        (!t.is_empty()).then(|| t.iter().sum::<f32>() / t.len() as f32)
    };
    let turn = if h > w {
        pair(0).or_else(|| pair(2))
    } else {
        pair(2).or_else(|| pair(0))
    }?;
    if turn.abs() > MAX_TURN {
        return None;
    }
    let straight: [Option<Line>; 4] =
        std::array::from_fn(|k| straight[k].filter(|l| (turn_of(l, k) - turn).abs() <= SAME_TURN));
    if straight.iter().flatten().count() < 2 {
        return None;
    }
    // a wavy or creased side, or one out of the scan, is cut at its outermost place
    let mut lines = [Line {
        at: 0.0,
        slope: 0.0,
    }; 4];
    let mut wavy: [Option<Vec<f32>>; 4] = Default::default();
    for k in 0..4 {
        if let Some(l) = straight[k] {
            lines[k] = l;
            continue;
        }
        let slope = (if k < 2 { -turn } else { turn }).to_radians().tan();
        // past the paper's corner the other sides are seen
        let next = if k < 2 { 2 } else { 0 };
        let on = |p: &&(f32, f32)| {
            let (x, y) = if k < 2 { (p.1, p.0) } else { (p.0, p.1) };
            (next..next + 2).all(|n| straight[n].is_none_or(|l| inside(&l, n, x, y) > 2.0))
        };
        let seen: Vec<(f32, f32)> = places[k].iter().filter(on).copied().collect();
        let mut off: Vec<f32> = seen.iter().map(|p| p.1 - slope * p.0).collect();
        off.sort_by(f32::total_cmp);
        let mut shown: Vec<f32> = free(k)
            .iter()
            .filter(on)
            .map(|p| p.1 - slope * p.0)
            .collect();
        shown.sort_by(f32::total_cmp);
        if off.len() < least {
            return None;
        }
        if let (Some(a), Some(b)) = (
            shown.get(shown.len() / 50),
            shown.iter().nth_back(shown.len() / 50),
        ) && b - a > WAVES_MM * PER_MM
        {
            return None;
        }
        let at = if k.is_multiple_of(2) {
            off[0]
        } else {
            off[off.len() - 1]
        };
        lines[k] = Line { at, slope };
        let mut from = vec![ends[k]; if k < 2 { h } else { w } as usize];
        for p in &seen {
            from[p.0 as usize] = p.1;
        }
        // up to the corners as next to them
        if let (Some(a), Some(b)) = (seen.first(), seen.last()) {
            from[..a.0 as usize].fill(a.1);
            from[b.0 as usize..].fill(b.1);
        }
        wavy[k] = Some(from);
    }
    let (s, c) = turn.to_radians().sin_cos();
    let corner = |side: Line, end: Line| {
        let y = (end.at + end.slope * side.at) / (1.0 - end.slope * side.slope);
        (side.at + side.slope * y, y)
    };
    let corners = |lines: &[Line; 4]| {
        [
            corner(lines[0], lines[2]),
            corner(lines[1], lines[2]),
            corner(lines[0], lines[3]),
            corner(lines[1], lines[3]),
        ]
    };
    let out = OUTSIDE_MM * PER_MM;
    if corners(&lines)
        .iter()
        .any(|&(x, y)| x < -out || y < -out || x > w as f32 + out || y > h as f32 + out)
    {
        return None;
    }
    // what is cut away has to be plain backing, next to the paper also its shadow; and how much of
    // the strip along each side is paper without print
    let (mut beside, mut foreign) = (0u32, 0u32);
    let mut strip = [(0u32, 0u32); 4];
    let mut colours: [Vec<f32>; 3] = Default::default();
    for (x, y, p) in small.enumerate_pixels() {
        let deep: [f32; 4] =
            std::array::from_fn(|k| inside(&lines[k], k, x as f32 + 0.5, y as f32 + 0.5));
        let depth = deep.iter().copied().fold(f32::MAX, f32::min);
        if depth < -1.0 {
            beside += 1;
            let dark = luma(*p) < base;
            let shadow = dark
                && (depth > -SHADOW_MM * PER_MM
                    || depth > -SOFT_SHADOW_MM * PER_MM && dimmed(*p, backing));
            foreign += u32::from(!plain(*p) && !shadow);
        } else if depth > 0.7 {
            for (n, d) in strip.iter_mut().zip(deep) {
                if d < (INSIDE_MM + 0.7) * PER_MM {
                    n.0 += 1;
                    if light(x, y) {
                        n.1 += 1;
                        colours
                            .iter_mut()
                            .zip(p.0)
                            .for_each(|(v, c)| v.push(c.into()));
                    }
                }
            }
        }
    }
    if foreign as f32 > DUST * beside as f32 {
        return None;
    }
    for (k, (all, paper)) in strip.into_iter().enumerate() {
        if wavy[k].is_none() && paper as f32 >= 0.99 * all as f32 {
            lines[k].at += INSIDE_MM * PER_MM * if k.is_multiple_of(2) { 1.0 } else { -1.0 };
        }
    }
    // the outermost place of each side in the paper's directions
    let [lt, rt, lb, rb] = corners(&lines).map(|(x, y)| (x * c + y * s, -x * s + y * c));
    let (u0, u1) = (lt.0.min(lb.0), rt.0.max(rb.0));
    let (v0, v1) = (lt.1.min(rt.1), lb.1.max(rb.1));
    if u1 - u0 < least as f32 || v1 - v0 < least as f32 {
        return None;
    }
    let (u, v) = ((u0 + u1) / 2.0, (v0 + v1) / 2.0);
    let (kx, ky) = (fw as f32 / w as f32, fh as f32 / h as f32);
    Some(Found {
        paper: Paper {
            angle: turn,
            width: (u1 - u0) * kx,
            height: (v1 - v0) * ky,
            cx: (u * c - v * s) * kx,
            cy: (u * s + v * c) * ky,
        },
        lines,
        wavy,
        backing,
        scale: (kx, ky),
        colour: Rgb(colours.each_mut().map(|v| median(v).unwrap_or(255.0) as u8)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crop::{Cropped, crop_image, crop_or_clear, paper_cut};

    const S1500: [u8; 3] = [170, 187, 188];
    const SHEET: (f32, f32) = (2520.0, 3280.0);

    /// A scan of 2608 x 3453 with noise: white paper turned by `deg`, dark bars on it and a shadow
    /// above it. `extra` paints on it in the paper's directions, from its top left corner.
    fn scan(backing: [u8; 3], deg: f32, extra: impl Fn(f32, f32) -> Option<[u8; 3]>) -> RgbImage {
        let (s, c) = deg.to_radians().sin_cos();
        let mut n = 7u32;
        RgbImage::from_fn(2608, 3453, |x, y| {
            let (dx, dy) = (x as f32 - 1304.0, y as f32 - 1740.0);
            let u = dx * c + dy * s + SHEET.0 / 2.0;
            let v = -dx * s + dy * c + SHEET.1 / 2.0;
            let on = u >= 0.0 && v >= 0.0 && u < SHEET.0 && v < SHEET.1;
            let bar = on
                && (300.0..2200.0).contains(&u)
                && (200.0..3000.0).contains(&v)
                && v % 400.0 < 60.0;
            let shadow = !on && (-14.0..0.0).contains(&v) && u >= 0.0 && u < SHEET.0;
            let p = extra(u, v).unwrap_or(match (bar, on, shadow) {
                (true, ..) => [60, 60, 60],
                // the shadow fades out on the paper, as on an S1500
                (_, true, _) if v < 120.0 => {
                    let f = v / 120.0;
                    [178.0 + 48.0 * f, 192.0 + 51.0 * f, 209.0 + 42.0 * f].map(|b| b as u8)
                }
                (_, true, _) => [226, 243, 251],
                (.., true) => backing.map(|b| b / 2),
                _ => backing,
            });
            n = n.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let noise = (n >> 16) as i32 % 9 - 4;
            Rgb(p.map(|b| (i32::from(b) + noise).clamp(0, 255) as u8))
        })
    }

    #[test]
    fn a_sheet_on_a_dark_backing_is_cut_out_straight() {
        for backing in [S1500, [12, 12, 14], [120, 120, 120]] {
            for deg in [-1.1, 0.0, 0.7] {
                let img = scan(backing, deg, |_, _| None);
                let p = paper(&img).unwrap_or_else(|| panic!("{backing:?} {deg}"));
                assert!((p.angle - deg).abs() < 0.08, "{} for {deg}", p.angle);
                for (is, was) in [(p.width, SHEET.0), (p.height, SHEET.1)] {
                    assert!((-22.0..=2.0).contains(&(is - was)), "{is} for {was}");
                }
                let out = crop_image(&img).unwrap();
                assert_eq!(paper_cut(&img), Some(p));
                // no backing and no shadow stays, at no side
                let (w, h) = out.dimensions();
                for i in 0..w.min(h) {
                    for (x, y) in [(i, 1), (i, h - 2), (1, i), (w - 2, i)] {
                        let l = luma(*out.get_pixel(x, y));
                        assert!(
                            l > 186.0 || backing[0] < 100 && l > 150.0,
                            "{backing:?} {deg}: {l} at {x},{y}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_sheet_that_slipped_leaves_no_backing_in_the_corners() {
        // its ends stand 0.4 degrees off its sides
        let img = scan(S1500, -1.0, |u, v| {
            let on = u >= 0.0 && u < SHEET.0 && v >= 0.0 && v < SHEET.1;
            (on && v > SHEET.1 - 0.007 * u).then_some(S1500)
        });
        let (out, p) = cut(&img).unwrap();
        assert!((p.angle + 1.0).abs() < 0.08, "{p:?}");
        let (w, h) = out.dimensions();
        for (x, y) in (0..w).flat_map(|x| [(x, h - 2), (x, h - 12)]) {
            let l = luma(*out.get_pixel(x, y));
            assert!(l > 215.0, "{l} at {x},{y} of {w}x{h}");
        }
    }

    /// Askew enough to run out of the scan at the top right and at the bottom left, with a wavy
    /// leading edge: an S1500 has only a few millimetres beside the paper.
    #[test]
    fn a_sheet_that_runs_out_of_the_scan_and_has_a_wavy_end_is_cut_straight() {
        for deg in [-1.3, -2.0, 1.6] {
            let img = scan(S1500, deg, |u, v| {
                let wave = 34.0 + 34.0 * (u / 210.0).sin();
                (v > -20.0 && v < wave).then_some(S1500)
            });
            let (out, p) = cut(&img).unwrap_or_else(|| panic!("{deg}"));
            assert!((p.angle - deg).abs() < 0.15, "{} for {deg}", p.angle);
            // nothing of the sheet is lost
            assert!(
                p.width > SHEET.0 - 22.0 && p.height > SHEET.1 - 22.0,
                "{p:?}"
            );
            assert!(
                p.width < SHEET.0 + 40.0 && p.height < SHEET.1 + 12.0,
                "{p:?}"
            );
            // no backing stays in the waves (below them the bars have soft edges as grey as that)
            let left = out.enumerate_pixels().filter(|(_, y, p)| {
                let [r, g, b] = p.0.map(i32::from);
                *y < 150 && (r - 170).abs() < 9 && (g - 187).abs() < 9 && (b - 188).abs() < 9
            });
            let n = left.count();
            assert!(n < 400, "{n} pixels of backing for {deg}");
        }
    }

    #[test]
    fn a_wide_soft_shadow_is_no_second_sheet() {
        // 5 mm above the sheet it begins, as on an S1500
        let img = scan(S1500, 0.1, |u, v| {
            ((-60.0..0.0).contains(&v) && u >= 0.0 && u < SHEET.0)
                .then(|| S1500.map(|b| (f32::from(b) * (0.92 - (v + 60.0) / 300.0)) as u8))
        });
        let p = paper(&img).unwrap();
        assert!((p.height - SHEET.1).abs() < 22.0, "{p:?}");
        // a grey slip there has the same light on it, but no soft end
        let img = scan(S1500, 0.1, |u, v| {
            ((-90.0..-6.0).contains(&v) && (500.0..1500.0).contains(&u)).then_some([60, 66, 67])
        });
        assert_eq!(paper(&img), None);
    }

    #[test]
    fn print_up_to_the_edge_stays() {
        // a black bar along the whole top and a mark at the right edge
        let img = scan(S1500, -1.1, |u, v| {
            let on = u >= 0.0 && v >= 0.0 && u < SHEET.0 && v < SHEET.1;
            (on && (v < 70.0 && u > 900.0 || u > SHEET.0 - 40.0 && (900.0..1100.0).contains(&v)))
                .then_some([20, 20, 20])
        });
        let Some(p) = paper(&img) else { return };
        assert!(
            p.width > SHEET.0 - 12.0 && p.height > SHEET.1 - 12.0,
            "{p:?}"
        );
    }

    #[test]
    fn with_something_beside_the_paper_the_scan_stays_whole() {
        // a second slip above the sheet, nearly as dark as the backing; print on the backing
        for colour in [[205, 190, 120], [235, 235, 235], [90, 60, 60]] {
            let mut img = scan(S1500, 0.0, |_, v| (v > 1500.0).then_some(S1500));
            for y in 2200..3000 {
                for x in 600..1300 {
                    img.put_pixel(x, y, Rgb(colour));
                }
            }
            assert_eq!(paper(&img), None, "{colour:?}");
        }
    }

    #[test]
    fn torn_paper_and_other_shapes_stay_whole() {
        let torn = scan(S1500, 0.0, |u, v| {
            (v > 2500.0 + 300.0 * (u / 170.0).sin() + u / 4.0).then_some(S1500)
        });
        assert_eq!(paper(&torn), None);
        let empty = RgbImage::from_pixel(2608, 3453, Rgb(S1500));
        assert_eq!(paper(&empty), None);
        assert_eq!(crop_or_clear(&empty), Cropped::Whole);
    }

    #[test]
    fn a_white_backing_is_left_to_the_other_search() {
        assert_eq!(paper(&scan([232, 234, 236], 0.7, |_, _| None)), None);
    }
}
