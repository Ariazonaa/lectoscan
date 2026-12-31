//! Finding the paper in a scan and cutting it out straight.
//!
//! The iX1600 delivers the full feeder width (about 22 cm); a business card sits somewhere in it,
//! often slightly askew. Paper and background are both nearly white, but the paper's edge shows as
//! a thin line. We look for the four straight edge lines, turn the image so they are upright and
//! cut along them. A sheet whose leading edge cannot be seen (only the scanner's glow in front of
//! it) ends where its side lines end, also when its trailing edge is the only line across (the
//! nearly empty back of a letter). A blank back side shows only its two side edges (before and
//! after the paper the background is as white as the paper): then only the width is cut, as for a
//! torn-off receipt, whose torn ends are no straight lines and can run out of the scan's end. Grey
//! recycled paper, as dark as the feeder, shows its sides only as shadow lines. A sheet lying so
//! close to a side of the scan that no feeder shows beyond that side counts by its other side and
//! the long straight line of its edge. A dark or colourful object (a plastic bank card) is not
//! lighter than the feeder at all: it counts when each of its four edges is a clear step down
//! from the light feeder, straight along most of its length. Coloured paper (a light cyan
//! sticky note, a pale green form) can be only a little darker than the feeder in grey: where
//! grey finds nothing, the same search runs again on a grey that also shows colour, in which such
//! paper is a clear step down from the neutral feeder, as a card. A white envelope with handwriting
//! on it (points but no straight line near its invisible leading edge) counts by its sides and
//! the shadow under its trailing edge. A straight sheet lying against one side of the feed (fed
//! without the paper guides) runs on to the scan's border there: it is cut by its other three
//! edges, and the cut keeps that side at the scan's border. Without clear edges, or when the
//! paper sticks out of the scan at a side turned or at both sides, the page stays as it is. The
//! cut keeps about 1 mm of the feeder around a straight sheet and 3 mm around a turned one. A
//! turn of up to 6 degrees is looked for, in a short scan up to 12 for a small object with four
//! straight edges (a card, a note, a receipt not torn off). A coloured note whose edges are wavy is
//! cut around its colour when nothing else lies on the scan (see [`coloured_note`]). A
//! sheet of light neutral paper of A5 size or larger is cut about 1 mm inside the paper instead
//! at every edge that has no print near it (see [`trims`]): no shadow line stays there. Where
//! an edge keeps its margin, dark dirt in it (the dark backing and its shadow under the
//! trailing edge of a sheet fed without the guides, dust beside it) is painted in the feeder's
//! colour, but only what is proven to lie beyond the paper: past a shadow line found along the
//! edge (see [`prove_beyond`]). Nothing on the paper's side of that line is ever painted; where
//! it cannot be proven, the dirt stays. Grey recycled paper up to about 28 steps darker than the feeder counts by the
//! shadow lines along both its sides when the scanner's glow lies in front of its leading edge;
//! its faint edges are looked for once more with a lower threshold. Where a turned sheet runs
//! off the scan's side the page stays whole, but the dark shadow line under its trailing edge
//! is painted in the feeder's colour where it is proven the same way (see [`crop_or_clear`]):
//! after cleaning the background it would stay as a black line.

use image::{GrayImage, Rgb, RgbImage};

/// Where the paper lies in a scan (full-resolution pixels).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Paper {
    /// How far the paper is turned, in degrees (positive: clockwise on screen).
    pub angle: f32,
    /// Paper size along its own edges.
    pub width: f32,
    /// Paper size along its own edges.
    pub height: f32,
    /// Centre of the paper in the scan.
    pub cx: f32,
    /// Centre of the paper in the scan.
    pub cy: f32,
}

/// Why a page could not be looked at.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CropError {
    /// The JPEG could not be read.
    #[error("image unreadable: {0}")]
    Decode(String),
    /// The cut-out could not be written as JPEG.
    #[error("image cannot be encoded: {0}")]
    Encode(String),
}

/// Quality for re-encoding a cut-out page.
pub(crate) const QUALITY: u8 = 85;
/// Gradient strength that counts as an edge (0..255 grey steps over two pixels).
const EDGE: f32 = 15.0;
/// Where nothing is found with [`EDGE`], the paper is looked for once more with fainter edges:
/// grey recycled paper rises only about 20 steps out of the shadow along its side, which the
/// blur leaves below [`EDGE`].
const FAINT_EDGE: f32 = 9.0;
/// Largest skew looked for, in tenths of a degree.
const MAX_TENTHS: i32 = 60;
/// …and for a small object (a card, a receipt) that is not found within it: nothing guides it
/// in the feeder.
const FAR_TENTHS: i32 = 120;
/// The search for it runs this much further: a card turned beyond [`FAR_TENTHS`] is then seen to
/// be, instead of being cut at the wrong angle with the last turn tried.
const PAST_FAR_TENTHS: i32 = 40;
/// A corner of it may lie this share of the scan's width (4 mm; measured: 2.4 mm on two cards
/// turned by 9 degrees) before the scan's start or past its end: the scan begins where the paper
/// is first seen, and all that was scanned of the object lies in the cut all the same.
const MAX_CORNER_OFF: f32 = 0.018;
/// A corner of a sheet fed askew may lie this share of the scan's width (6 mm; measured: 1 to
/// 5.6 mm on 9 of 14 letters turned by 1 to 2.4 degrees) beyond the scan's side when both its
/// sides show as real edges with the feeder beyond them.
const MAX_SIDE_OFF: f32 = 0.0272;
/// Found turned by this much (degrees) or more, it can be turned further: its edges, spread over
/// the bins at the end of the first range, can still give four lines there.
const NEAR_LIMIT: f32 = 5.0;
/// Where nothing was found, such an object is looked for only in a scan no longer than this share
/// of its width (265 mm; the scan ends shortly after the paper, so a page of A4 never takes the
/// time)…
const MAX_FAR_LENGTH: f32 = 1.2;
/// …and is no wider than this share of it (110 mm).
const MAX_FAR_WIDTH: f32 = 0.5;
/// Inside each side edge the paper may be at most this much darker than the background outside
/// (negative: a little noise is allowed).
const MIN_STEP: f32 = -1.0;
/// Without top and bottom edges (blank back) the paper must be at least this much lighter than
/// the background at both sides (white paper on the grey feeder: 5-9).
const MIN_SIDE_STEP: f32 = 3.0;
/// The background outside the paper is at least this light (0..255)…
const MIN_BACKGROUND: f32 = 200.0;
/// …and this even (standard deviation of its grey values).
const MAX_BACKGROUND_SPREAD: f32 = 12.0;
/// Share of all edge points that may lie outside the paper (noise, dust).
const MAX_OUTSIDE: f32 = 0.02;
/// An edge line must run along at least this share of the paper's side.
const MIN_LINE: f32 = 0.25;
/// Smallest paper side as a share of the scan's width: the iX1600 takes paper from 50.8 mm, the
/// scan is the feeder's full width of about 221 mm (0.23).
const MIN_PAPER: f32 = 0.2;
/// Without top and bottom edges (blank back) each side line must run along at least this share
/// of the scan's length. The scan ends shortly after the paper: a card fills about 3/4 of it.
const MIN_SIDE_RUN: f32 = 0.5;
/// Paper is at least this much lighter than the feeder around it (0..255): used to move an edge
/// outwards past a faint paper border (white card on the light feeder).
const MIN_PAPER_STEP: f32 = 3.0;
/// The side lines show where the paper ends only if the paper is at least this much lighter
/// than the feeder next to both (0..255; greyish recycled paper: 2-4, white paper: 5-13). Next to
/// a text column there is paper on both sides.
const MIN_ENDS_STEP: f32 = 1.5;
/// Grey recycled paper may be at most this much darker than the feeder next to its sides
/// (0..255; measured: up to 6). Darker paper or a filled area is not taken for a sheet.
const MAX_GREY_STEP: f32 = 8.0;
/// The line under a trailing edge that is cleared in a scan that stays whole (see [`end_line`])
/// runs along at least this share of the width.
const END_LINE_RUN: f32 = 0.9;
/// Darker grey paper, up to this much darker than the feeder (measured: recycled paper 15-20),
/// counts with the same shadow line along a plain margin when the scanner's glow lies in front
/// of its leading edge (see [`glow`]): a grey area printed on a page has no such glow around it.
const MAX_DARK_GREY_STEP: f32 = 28.0;
/// Its shadow line, in the blurred small image (see [`edge_points`]), is at least this much
/// darker than the paper (measured: 7-9; 20 at full resolution, but only 4-6 px wide).
const MIN_GREY_SHADOW: f32 = 5.0;
/// That glow is at least this much lighter (0..255) than the feeder in the blurred small image
/// (measured: 6-11; 9-18 at full resolution, but only 10-20 px wide).
const MIN_GLOW: f32 = 5.0;
/// At full resolution it is a band no wider than this share of the scan's width (3 mm; measured
/// with its soft outer side: 2 to 2.7 mm)…
const MAX_GLOW: f32 = 0.0136;
/// …and ends at the paper with a step down of at least this much (measured: 5-8 within 6 px;
/// paper as white as the glow shows none).
const MIN_GLOW_STEP: f32 = 3.0;
/// Its edge is a shadow line at least this much darker than the paper and the feeder (measured:
/// about 20).
const MIN_SHADOW: f32 = 8.0;
/// …over at least this share of the scan's width (0.25 mm; measured: 4-6 px at 300 dpi).
const MIN_SHADOW_RUN: f32 = 0.0011;
/// The margin next to that line is plain: nine tenths of it at most this much darker than the
/// paper (measured: 2-5; next to a text column: 40 and more).
const MAX_MARGIN_PRINT: f32 = 6.0;
/// An edge is moved outwards by at most this share of the paper's side.
const MAX_WIDEN: f32 = 0.15;
/// Beside paper darker than the feeder by at most this share of the scan's width (4 mm): enough
/// for print close to a corner of a sheet whose turn was measured a little wrong.
const MAX_WIDEN_DARKER: f32 = 0.018;
/// Feeder background left on each side of the paper when cutting, as a share of the scan's width
/// (about 3 mm of the 221 mm feeder): a little background never hurts, a cut into the paper does.
/// A residual error of 0.2 degrees in the turn moves a corner of an A4 sheet by about 1 mm.
const MARGIN: f32 = 0.0136;
/// An edge is moved inwards onto the dark line just outside the paper (see [`tighten`]) by at
/// most this share of the scan's width (about 4 mm).
const MAX_TIGHTEN: f32 = 0.018;
/// That line must be at least this much darker (0..255) than the paper after it and than where
/// the look starts.
const DIP: f32 = 2.0;
/// A sheet found turned by less than this (degrees) lies straight in the feeder…
const STRAIGHT: f32 = 0.5;
/// …and keeps only about 1 mm of the feeder on each side: there is no turn left to correct
/// whose small error could move a corner.
const STRAIGHT_MARGIN: f32 = 0.0045;
/// An end of a straight sheet put onto the paper's own end in front of a dark strip (see
/// [`paper_ends`]) keeps this much instead (about 0.2 mm): for a turn found a tenth of a degree
/// off, whose corner it would cut otherwise.
const END_MARGIN: f32 = 0.0008;
/// A dark object (a plastic card) is at least this much darker (0..255) than the feeder just
/// outside each of its four edges (measured on a dark bank card: 55-60 at its lightest side; a
/// mid-green card: about 90). The edge of a text block, blurred, is far less.
const DARK_STEP: f32 = 30.0;
/// Each edge line of a dark object runs along at least this share of its side: a card's
/// rounded corners (3 mm on 54 mm) leave out only its ends.
const MIN_DARK_RUN: f32 = 0.6;
/// Colour (largest minus smallest channel, 0..255) up to this is neutral: the feeder measured
/// 5-10, white and grey paper about the same, JPEG noise at sharp edges a little more.
const NEUTRAL_CHROMA: f32 = 20.0;
/// The colour grey (see [`colour_grey`]) is this much darker for every step of colour beyond
/// [`NEUTRAL_CHROMA`]: a light cyan sticky note (colour about 80) becomes about 120 darker, a
/// pale yellow or pink sheet (colour 35-65) 30-90, so each lies a clear [`DARK_STEP`] below
/// the feeder.
const CHROMA_WEIGHT: f32 = 2.0;
/// The colour grey is looked at only when at least this share of the scan is coloured (a 76 mm
/// sticky note fills about a quarter of a 221 x 91 mm scan).
const MIN_COLOURED: f32 = 0.01;
/// Colour fills at least this share of the rectangle around a coloured note (see
/// [`coloured_note`]): writing on it and its waves leave out little.
const MIN_FILLED: f32 = 0.85;
/// …and the shadow under its end runs along at least this share of its width.
const END_SHADE: f32 = 0.7;
/// A margin of the cut holds dirt (see [`clear_margins`]) where its pixels are this much darker
/// (0..255) than the feeder: the dark backing (60-90 on the device, the feeder about 240), the
/// shadow line right under a trailing edge, dust. The shadow ramps along a sheet's sides reach
/// about 45 at the paper, a few more with the JPEG's noise.
const DIRT: f32 = 70.0;
/// …at least this many of them (full-resolution pixels at 300 dpi).
const MIN_DIRT: f32 = 4.0;
/// The shadow along a sheet's side is at most this much darker (0..255) than the feeder
/// (measured: 27 to 41 on 12 letters); print at the paper's edge is darker.
const SOFT_SHADOW: u8 = 50;
/// What is cleared starts this many px past the innermost pixel of the shadow line: the JPEG's
/// blur can darken the paper's last pixel or two as much as the line, so those stay.
const KEEP_BY_LINE: f32 = 2.0;
/// The grey of plain paper varies by this much (0..255) at most from its median.
const PAPER_SPREAD: f32 = 6.0;
/// A sheet's edge with no print near it is cut this share of the scan's width (1 mm) inside the
/// paper (see [`trims`])…
const TRIM: f32 = 0.0045;
/// …at most this much (3 mm) deeper at one end of the edge than at the other (a turn found a
/// little off: the cut is straight)…
const MAX_SLANT: f32 = 0.0136;
/// …and keeps this much (0.5 mm) from the first print…
const TRIM_SAFETY: f32 = 0.0023;
/// …and the sheet at least this large (mm, shorter and longer side): A5 and larger, no card,
/// photo or receipt.
const TRIM_MIN_SIDES: (f32, f32) = (100.0, 185.0);
/// Print is at least this much darker (0..255) than the paper (the paper's own texture and the
/// JPEG's blur next to a shadow line reach about 30)…
const PRINT_STEP: f32 = 40.0;
/// …or at least this coloured (largest minus smallest channel).
const PRINT_CHROMA: f32 = 40.0;
/// A margin is cleared only where its shadow line is proven along at least this share of the
/// edge (see [`prove_beyond`]): half of it, so that marks printed at the paper's edge and an
/// uneven band do not keep the rest; what is painted lies past the line fitted through them.
const MIN_PROVEN: f32 = 0.5;
/// The dark backing and the shadow under a trailing edge reach at most this share of the scan's
/// width beyond the paper (about 2.5 mm; measured: 1-2 mm).
const MAX_BAND: f32 = 0.0113;
/// The line under a trailing edge that is not proven with the usual steps (paper that was folded
/// or handled gets up to 17 darker towards its end, as dark as a faint shadow): only what is
/// darker than the paper by this much is the line…
const BLACK_STEP: f32 = 30.0;
/// …and it is at least this much darker somewhere (measured: 140; a side's shadow reaches 45).
const BLACK_LINE: f32 = 90.0;
/// …over no more than this share of the scan's width (1.4 mm; measured: 0.9 mm): a bar printed
/// to the paper's end, with the line under it, is thicker…
const MAX_BLACK: f32 = 0.0062;
/// …and it lies no further than this from the edge found (2.4 mm; measured: 1.5 mm).
const MAX_BLACK_OFF: f32 = 0.011;
/// Print along the paper's end next to its shadow is told from it by two even levels (each 3 px
/// or more within this range) one after the other from the paper outwards…
const EVEN: f32 = 6.0;
/// …this far apart, the first darker than the paper by [`PRINT_STEP`]. A shadow has only one:
/// its core, darkest at the paper, rises 3 at most over 5 px, then 10 and more per px
/// (measured under all sheets and cards at 300 dpi).
const BAR_STEP: f32 = 15.0;
/// …at this share of the points along the edge.
const MIN_BAR: f32 = 0.2;
/// Where a sheet lying against a side of the feed is looked for, as shares of the scan's width
/// in from that border: 2 to 3 mm of the 221 mm feeder. Paper that runs on to the border, or
/// whose edge comes within 2 mm of it, lies there along its whole length; beside a sheet with
/// feeder beyond its side lie the feeder and the shadow under its edge.
const TOUCH_STRIP: (f32, f32) = (0.009, 0.0136);
/// Pieces along the sheet's length in which that strip is looked at: each must be paper.
const TOUCH_PIECES: usize = 12;

fn decode(jpeg: &[u8]) -> Result<RgbImage, CropError> {
    image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
        .map(|i| i.to_rgb8())
        .map_err(|e| CropError::Decode(e.to_string()))
}

/// The grey an iX1500 fills the rest of the scan with behind a short sheet (seen by an owner,
/// scansnack pull request 39): exactly this value, without the noise everything scanned has.
const FILL: u8 = 128;
/// A pixel of it may be off by this much after the JPEG…
const FILL_OFF: u8 = 2;
/// …and by this much in the rows next to the scanned part, which share its JPEG blocks: at most
/// this many rows, nearly all of whose pixels are.
const FILL_EDGE: (u8, u32, f32) = (12, 16, 0.9);
/// Fewer millimetres of it are not looked at.
const FILL_MM: f32 = 3.0;

/// `rgb` without the grey fill at its ends (see [`FILL`]) and how many rows were taken off the
/// top; `None` when it has none. The fill looks like one more edge across the whole scan, darker
/// than the paper: with it no paper is found.
pub(crate) fn without_fill(rgb: &RgbImage) -> Option<(RgbImage, u32)> {
    let (w, h) = rgb.dimensions();
    let near = |p: &Rgb<u8>, off: u8| p.0.iter().all(|c| c.abs_diff(FILL) <= off);
    let row = |y: u32| (0..w).map(move |x| rgb.get_pixel(x, y));
    let flat = |y: u32| row(y).all(|p| near(p, FILL_OFF));
    let edge = |y: u32| {
        let n = row(y).filter(|p| near(p, FILL_EDGE.0)).count();
        n as f32 >= FILL_EDGE.2 * w as f32
    };
    let least = (FILL_MM * w as f32 / 221.0) as usize;
    // how many rows of it there are, from one end inwards
    let depth = |rows: &mut dyn Iterator<Item = u32>| -> u32 {
        let rows: Vec<u32> = rows.collect();
        let n = rows.iter().take_while(|y| flat(**y)).count();
        if n < least.max(1) {
            return 0;
        }
        let more = rows[n..].iter().take(FILL_EDGE.1 as usize);
        (n + more.take_while(|y| edge(**y)).count()) as u32
    };
    let (top, end) = (depth(&mut (0..h)), depth(&mut (0..h).rev()));
    // nothing but fill is no scan of a sheet
    if top + end == 0 || top + end + least as u32 >= h {
        return None;
    }
    let part = image::imageops::crop_imm(rgb, 0, top, w, h - top - end).to_image();
    Some((part, top))
}

/// How the sheet's edge is told from a block of print (see [`only_print`]): the shadow along it is
/// at least this many grey steps darker than the feeder…
const EDGE_SHADOW: f32 = 6.0;
/// …or what lies inside is not as light as the feeder, give or take this much…
const AS_LIGHT: f32 = 8.0;
/// …on more than this share of the edge.
const GAPS: f32 = 0.2;

/// Whether the edges of `p` may be those of a block of print on a sheet as light as the feeder,
/// whose own edges do not show: no shadow lies along them, and on two sides or more there are gaps
/// between what is dark inside. Cutting there would take the sheet's margin and could touch the
/// print.
fn only_print(rgb: &RgbImage, p: &Paper) -> bool {
    let mm = rgb.width() as f32 / 221.0;
    let (sin, cos) = p.angle.to_radians().sin_cos();
    let at = |u: f32, v: f32| -> Option<f32> {
        let (x, y) = (p.cx + u * cos - v * sin, p.cy + u * sin + v * cos);
        if x < 0.0 || y < 0.0 {
            return None;
        }
        let px = rgb.get_pixel_checked(x as u32, y as u32)?;
        Some(f32::from(image::Pixel::to_luma(px)[0]))
    };
    // the grey values along side `k`, `off` millimetres outside its edge
    let along = |k: usize, off: f32| -> Vec<f32> {
        let (half, across) = (p.width / 2.0, p.height / 2.0);
        let (length, out) = if k < 2 {
            (across, half)
        } else {
            (half, across)
        };
        let out = (out + off * mm) * if k.is_multiple_of(2) { -1.0 } else { 1.0 };
        let n = (length * 1.6) as i32;
        let point = |i: i32| {
            let t = i as f32 - length * 0.8;
            if k < 2 { at(out, t) } else { at(t, out) }
        };
        (0..n).filter_map(point).collect()
    };
    let median = |mut v: Vec<f32>| -> Option<f32> {
        v.sort_by(f32::total_cmp);
        v.get(v.len() / 2).copied()
    };
    let Some(feeder) = median((0..4).flat_map(|k| along(k, 4.0)).collect()) else {
        return false;
    };
    let shadow = (0..4).any(|k| {
        let dark = |off| median(along(k, off)).is_some_and(|v| v <= feeder - EDGE_SHADOW);
        dark(0.3) || dark(0.6)
    });
    let gaps = (0..4)
        .filter(|k| {
            let inside: Vec<f32> = [-0.6, -1.2, -1.8]
                .iter()
                .flat_map(|o| along(*k, *o))
                .collect();
            let light = inside
                .iter()
                .filter(|v| (**v - feeder).abs() < AS_LIGHT)
                .count();
            light as f32 > GAPS * inside.len() as f32
        })
        .count();
    !shadow && gaps >= 2
}

/// The paper in a scan whose fill was taken off, unless it may be no more than the print on it.
/// Other scanners' paper stands out from the feeder: there the check would only leave light sheets
/// uncut.
fn paper_before_fill(part: &RgbImage) -> Option<Paper> {
    let (p, _) = locate_rgb(part)?;
    (!only_print(part, &p)).then_some(p)
}

/// `p`, found in a scan without its first `top` rows, in the whole scan.
fn lower(p: Paper, top: u32) -> Paper {
    Paper {
        cy: p.cy + top as f32,
        ..p
    }
}

/// Finds the paper in a scanned page; `None` if there are no clear paper edges or the paper
/// already fills the page.
pub fn find_paper(jpeg: &[u8]) -> Result<Option<Paper>, CropError> {
    let rgb = decode(jpeg)?;
    Ok(match without_fill(&rgb) {
        Some((part, top)) => paper_before_fill(&part).map(|p| lower(p, top)),
        None => locate_rgb(&rgb).map(|(p, _)| p),
    })
}

/// The paper in a decoded scan: looked for in grey first, then (only where that finds nothing
/// and the scan holds clearly coloured parts) in the colour grey (see [`colour_grey`]). Neutral
/// pages and everything found in grey come out exactly as before. Where neither finds it, grey
/// is looked at once more with fainter edges (see [`FAINT_EDGE`]). With it what of the margins
/// is proven to lie beyond the paper and may be cleared (see [`clear_margins`]): only for light
/// paper found in grey. Last, in a short scan where nothing is found or only near the
/// largest turn, the same three looks for a small object turned further (see [`FAR_TENTHS`]).
fn locate_rgb(rgb: &RgbImage) -> Option<(Paper, Clear)> {
    let luma = image::DynamicImage::ImageRgb8(rgb.clone()).to_luma8();
    let colour = std::cell::OnceCell::new();
    let look = |turns: i32| {
        locate_with(&luma, EDGE, turns)
            .or_else(|| {
                let colour = colour.get_or_init(|| colour_grey(rgb, &luma)).as_ref()?;
                Some((locate_with(colour, EDGE, turns)?.0, Clear::default()))
            })
            .or_else(|| locate_with(&luma, FAINT_EDGE, turns))
    };
    let short = rgb.height() as f32 <= MAX_FAR_LENGTH * rgb.width() as f32;
    let near = look(MAX_TENTHS);
    // a sheet found near the largest turn is looked at again at any length: a long receipt too
    // can be turned further
    if near
        .as_ref()
        .map_or(!short, |(p, _)| p.angle.abs() < NEAR_LIMIT)
    {
        return near;
    }
    look(FAR_TENTHS)
        .or(near)
        .or_else(|| Some((coloured_note(rgb, &luma)?, Clear::default())))
}

/// A small sheet of coloured paper whose edges are no straight lines (a sticky note that curled
/// waves by a millimetre): the smallest rectangle, turned by up to [`FAR_TENTHS`], around all
/// colour in the scan. Looked for last, and only taken when nothing can be lost by it: the
/// colour fills [`MIN_FILLED`] of the rectangle, which is as large as a card or a note, and past
/// [`MARGIN`] around it lies only the plain neutral feeder, not a single darker spot. The shadow
/// under one end of it tells the sheet from a coloured area printed on a white page.
fn coloured_note(rgb: &RgbImage, luma: &GrayImage) -> Option<Paper> {
    if !has_colour(rgb) {
        return None;
    }
    let full = (rgb.width() as f32, rgb.height() as f32);
    let w = full.0;
    let f = rgb.width().max(rgb.height()).div_ceil(800).max(1);
    let step = f as f32;
    // the cells of f x f px: their mean colour, and their darkest pixel
    let mut coloured = Vec::new();
    let mut plain = Vec::new();
    for sy in 0..rgb.height() / f {
        for sx in 0..rgb.width() / f {
            let (mut sum, mut darkest) = ([0u32; 3], 255u8);
            for (x, y) in (0..f * f).map(|k| (sx * f + k % f, sy * f + k / f)) {
                for (a, b) in sum.iter_mut().zip(rgb.get_pixel(x, y).0) {
                    *a += u32::from(b);
                }
                darkest = darkest.min(luma.get_pixel(x, y)[0]);
            }
            let [r, g, b] = sum.map(|v| v as f32 / (f * f) as f32);
            let at = (
                (sx as f32 + 0.5) * step - full.0 / 2.0,
                (sy as f32 + 0.5) * step - full.1 / 2.0,
            );
            if r.max(g).max(b) - r.min(g).min(b) > NEUTRAL_CHROMA {
                coloured.push(at);
            } else {
                plain.push((at, f32::from(darkest)));
            }
        }
    }
    let least = (MIN_PAPER * w / step).powi(2) * MIN_FILLED;
    if (coloured.len() as f32) < least {
        return None;
    }
    let frame = |(x, y): (f32, f32), (s, c): (f32, f32)| (x * c + y * s, -x * s + y * c);
    let around = |angle: f32| {
        let turn = angle.to_radians().sin_cos();
        let (us, vs): (Vec<f32>, Vec<f32>) = coloured.iter().map(|&p| frame(p, turn)).unzip();
        let ((u0, u1), (v0, v1)) = (range(&us), range(&vs));
        let half = step / 2.0;
        Edges {
            angle,
            u0: u0 - half,
            u1: u1 + half,
            v0: v0 - half,
            v1: v1 + half,
            sides_only: false,
        }
    };
    let area = |e: &Edges| (e.u1 - e.u0) * (e.v1 - e.v0);
    // every half degree: a rectangle around everything loses nothing by a turn a little off
    // (looked for further than taken, as in `locate_with`)
    let half_degrees = (FAR_TENTHS + PAST_FAR_TENTHS) / 5;
    let e = (-half_degrees..=half_degrees)
        .map(|k| around(k as f32 / 2.0))
        .min_by(|a, b| area(a).total_cmp(&area(b)))?;
    let sides = [e.u1 - e.u0, e.v1 - e.v0];
    if 10.0 * e.angle.abs() > FAR_TENTHS as f32
        || sides
            .iter()
            .any(|&l| !(MIN_PAPER * w..=MAX_FAR_WIDTH * w).contains(&l))
        || (coloured.len() as f32) * step * step < MIN_FILLED * area(&e)
    {
        return None;
    }
    // past the margin nothing but the feeder
    let turn = e.angle.to_radians().sin_cos();
    let m = MARGIN * w;
    let out = |p: (f32, f32)| {
        let (u, v) = frame(p, turn);
        (e.u0 - u).max(u - e.u1).max(e.v0 - v).max(v - e.v1)
    };
    let beyond: Vec<f32> = plain
        .iter()
        .filter(|(p, _)| out(*p) > m)
        .map(|(_, g)| *g)
        .collect();
    let feeder = median(beyond.clone())?;
    if feeder < MIN_BACKGROUND || beyond.iter().any(|&g| g < feeder - 2.0 * MIN_SHADOW) {
        return None;
    }
    // the shadow under one end: dark in most columns within the margin past it
    let columns = ((e.u1 - e.u0) / step) as usize + 1;
    let mut shaded = [vec![false; columns], vec![false; columns]];
    for &(p, g) in &plain {
        let (u, v) = frame(p, turn);
        let past = [e.v0 - v, v - e.v1].map(|d| (-m..=m).contains(&d));
        if g < feeder - DIRT && (e.u0..e.u1).contains(&u) {
            for (end, near) in shaded.iter_mut().zip(past) {
                end[((u - e.u0) / step) as usize] |= near;
            }
        }
    }
    let most =
        |end: &Vec<bool>| end.iter().filter(|&&d| d).count() as f32 >= END_SHADE * columns as f32;
    if !shaded.iter().any(most) {
        return None;
    }
    finish(e, full)
}

/// Whether at least [`MIN_COLOURED`] of a scan is coloured (see [`colour_grey`]), judged on
/// every eighth pixel each way: a scan without colour holds no coloured paper.
pub(crate) fn has_colour(rgb: &RgbImage) -> bool {
    let (mut seen, mut coloured) = (0usize, 0usize);
    for y in (0..rgb.height()).step_by(8) {
        for x in (0..rgb.width()).step_by(8) {
            let [r, g, b] = rgb.get_pixel(x, y).0;
            seen += 1;
            if f32::from(r.max(g).max(b) - r.min(g).min(b)) > NEUTRAL_CHROMA {
                coloured += 1;
            }
        }
    }
    coloured as f32 >= MIN_COLOURED * seen as f32
}

/// Grey that also shows colour: each pixel's grey, darkened by [`CHROMA_WEIGHT`] for every step
/// of colour (the largest minus the smallest of its three channels) beyond [`NEUTRAL_CHROMA`].
/// Coloured paper (a light cyan sticky note: grey about 212, colour about 80, on the feeder at
/// 236-245 with colour 5-10) is barely darker than the feeder in grey but far darker in this:
/// its edges become clear steps down from the feeder, as a plastic card's. Neutral pixels keep
/// their grey. `None` when less than [`MIN_COLOURED`] of the scan is coloured: then it is the
/// grey image itself.
fn colour_grey(rgb: &RgbImage, luma: &GrayImage) -> Option<GrayImage> {
    let mut coloured = 0usize;
    let out = GrayImage::from_fn(rgb.width(), rgb.height(), |x, y| {
        let [r, g, b] = rgb.get_pixel(x, y).0;
        let chroma = f32::from(r.max(g).max(b) - r.min(g).min(b));
        let excess = chroma - NEUTRAL_CHROMA;
        let grey = f32::from(luma.get_pixel(x, y)[0]);
        if excess <= 0.0 {
            return image::Luma([grey as u8]);
        }
        coloured += 1;
        image::Luma([(grey - CHROMA_WEIGHT * excess).max(0.0) as u8])
    });
    let total = rgb.width() as f32 * rgb.height() as f32;
    (coloured as f32 >= MIN_COLOURED * total).then_some(out)
}

/// Cuts the paper out straight. Returns the new JPEG with its size, or `None` when the page
/// should stay as it is.
pub fn crop_jpeg(jpeg: &[u8]) -> Result<Option<(Vec<u8>, u32, u32)>, CropError> {
    let rgb = decode(jpeg)?;
    let Some(out) = crop_image(&rgb) else {
        return Ok(None);
    };
    let (w, h) = (out.width(), out.height());
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, QUALITY)
        .encode_image(&out)
        .map_err(|e| CropError::Encode(e.to_string()))?;
    Ok(Some((bytes, w, h)))
}

/// [`crop_jpeg`] on a decoded scan: the cut-out, or `None` when the page should stay as it is.
pub fn crop_image(rgb: &RgbImage) -> Option<RgbImage> {
    Some(crop_planned(rgb)?.0)
}

/// [`crop_image`] and [`paper_cut`] in one: the cut-out and where it lay.
fn crop_planned(rgb: &RgbImage) -> Option<(RgbImage, Paper)> {
    if let Some((part, top)) = without_fill(rgb) {
        paper_before_fill(&part)?;
        let (out, p) = crop_scanned(&part)?;
        return Some((out, lower(p, top)));
    }
    crop_scanned(rgb)
}

/// [`crop_planned`] for a scan without fill.
fn crop_scanned(rgb: &RgbImage) -> Option<(RgbImage, Paper)> {
    if let Some(found) = crate::backing::cut(rgb) {
        return Some(found);
    }
    if let Some(found) = crate::carrier::cut(rgb) {
        return Some(found);
    }
    crop_found(rgb, locate_rgb(rgb)?)
}

/// [`crop_planned`] for the paper `found` (see [`locate_rgb`]).
fn crop_found(rgb: &RgbImage, found: (Paper, Clear)) -> Option<(RgbImage, Paper)> {
    let (p, clear) = plan_found(rgb, found)?;
    // a letter with nothing proven past its ends: it was cut only by its sides, or the end
    // found lies past the shadow line (the line is then still in the cut)
    let mm = rgb.width() as f32 / 221.0;
    let (short, long) = (p.width.min(p.height), p.width.max(p.height));
    let cleared = if clear.beyond[2].is_none()
        && clear.beyond[3].is_none()
        && short >= TRIM_MIN_SIDES.0 * mm
        && long >= TRIM_MIN_SIDES.1 * mm
    {
        clear_end(rgb)
    } else {
        None
    };
    let mut out = cut(cleared.as_ref().unwrap_or(rgb), &p);
    if clear.beyond.iter().any(Option::is_some) {
        paint_margins(&mut out, rgb, &p, &clear);
    }
    Some((out, p))
}

/// What becomes of a scan (see [`crop_or_clear`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Cropped {
    /// The paper cut out straight.
    Cut(RgbImage),
    /// The scan as large as it is, with the dark shadow line under the sheet's trailing edge
    /// painted in the feeder's colour: the sheet runs off the scan's side. Or the scan without the
    /// grey the scanner filled its end with, where no sheet was found.
    Cleared(RgbImage),
    /// The scan stays as it is.
    Whole,
}

/// [`crop_image`], and for a sheet that cannot be cut because it runs off the scan's side, the
/// scan with the shadow line under its trailing edge cleared.
pub fn crop_or_clear(rgb: &RgbImage) -> Cropped {
    crop_or_clear_planned(rgb).0
}

/// [`crop_or_clear`] with the place of the cut, when there is one.
fn crop_or_clear_planned(rgb: &RgbImage) -> (Cropped, Option<Paper>) {
    if let Some((c, p)) = crop_planned(rgb) {
        return (Cropped::Cut(c), Some(p));
    }
    if let Some((part, _)) = without_fill(rgb) {
        // a sheet as light as the feeder: at least the fill goes, and nothing of the sheet
        let out = clear_end(&part).unwrap_or(part);
        return (Cropped::Cleared(out), None);
    }
    match clear_end(rgb) {
        Some(out) => (Cropped::Cleared(out), None),
        None => (Cropped::Whole, None),
    }
}

/// [`crop_or_clear`] for a photo: cut at its edges, without the margin of feeder around it (see
/// [`crate::photo_edges`]).
pub fn crop_photo(rgb: &RgbImage) -> Cropped {
    match photo_planned(rgb) {
        Some((out, _)) => Cropped::Cut(out),
        None => crop_or_clear(rgb),
    }
}

/// Where [`crop_photo`] cuts.
pub fn photo_cut(rgb: &RgbImage) -> Option<Paper> {
    Some(photo_planned(rgb)?.1)
}

fn photo_planned(rgb: &RgbImage) -> Option<(RgbImage, Paper)> {
    if let Some((part, top)) = without_fill(rgb) {
        paper_before_fill(&part)?;
        let (out, p) = photo_scanned(&part)?;
        return Some((out, lower(p, top)));
    }
    photo_scanned(rgb)
}

/// [`photo_planned`] for a scan without fill.
fn photo_scanned(rgb: &RgbImage) -> Option<(RgbImage, Paper)> {
    if let Some(found) = crate::backing::cut(rgb) {
        return Some(found);
    }
    if let Some(found) = crate::carrier::cut(rgb) {
        return Some(found);
    }
    let found = locate_rgb(rgb)?;
    let paper = found.0;
    let (out, p) = crop_found(rgb, found)?;
    // from the paper's edges to the cut's, in the paper's own directions
    let (s, c) = p.angle.to_radians().sin_cos();
    let (dx, dy) = (p.cx - paper.cx, p.cy - paper.cy);
    let (du, dv) = (dx * c + dy * s, -dx * s + dy * c);
    let (mu, mv) = (
        (p.width - paper.width) / 2.0,
        (p.height - paper.height) / 2.0,
    );
    let Some(feeder) = around(rgb, &p) else {
        return Some((out, p));
    };
    let feeder = f32::from(image::Pixel::to_luma(&feeder)[0]);
    let margin = [mu - du, mu + du, mv - dv, mv + dv];
    let mm = rgb.width() as f32 / 221.0;
    let [l, r, t, b] = crate::photo_edges::trims(&out, margin, feeder, mm);
    let (w, h) = (out.width() - l - r, out.height() - t - b);
    let out = image::imageops::crop_imm(&out, l, t, w, h).to_image();
    let [l, r, t, b] = [l, r, t, b].map(|n| n as f32);
    let (u, v) = ((l - r) / 2.0, (t - b) / 2.0);
    let p = Paper {
        width: p.width - l - r,
        height: p.height - t - b,
        cx: p.cx + u * c - v * s,
        cy: p.cy + u * s + v * c,
        ..p
    };
    Some((out, p))
}

/// The scan with the shadow line under the sheet's trailing edge cleared (see [`end_line`]);
/// `None` when there is none.
fn clear_end(rgb: &RgbImage) -> Option<RgbImage> {
    let gray = image::DynamicImage::ImageRgb8(rgb.clone()).to_luma8();
    let beyond = [EDGE, FAINT_EDGE]
        .into_iter()
        .find_map(|edge| end_line(&gray, edge))?;
    let mut out = rgb.clone();
    paint_end(&mut out, &beyond);
    Some(out)
}

/// The shadow line under the trailing edge of a sheet in a scan that stays whole (the sheet
/// runs off the scan's side, see [`plain_surroundings`]): the four lines found with the edge
/// points stronger than `edge` are a sheet's size; at one end a straight line across the
/// whole width (or a slanted shadow line, see [`slant_shift`]), past the paper's end there a
/// shadow line proven along the width (see [`prove_beyond`]) and from there to the scan's end
/// only the plain feeder; before the other end the scanner's glow (see [`glow_ends`]), or that
/// feeder clearly darker than the paper, or the line is black and fades out like a shadow (see
/// [`fades_out`]). A page without the feeder around it has none of these.
fn end_line(gray: &GrayImage, edge: f32) -> Option<Beyond> {
    let (pts, small) = edge_points(gray, edge);
    if pts.len() < 50 {
        return None;
    }
    let full = (gray.width() as f32, gray.height() as f32);
    let bin = small.f;
    let min_side = MIN_PAPER * full.0;
    let (e, _, _) = search(&pts, bin, None, MAX_TENTHS)?;
    let found = e;
    let e = to_scan_edges(e, full, min_side);
    let whole = e == found;
    if e.u1 - e.u0 < min_side || e.v1 - e.v0 < min_side {
        return None;
    }
    let lit = glow_ends(&e, &small, full);
    let feeder = feeder_level(&e, &small, full)?;
    // the plain paper 5 to 8 mm in from the middle of the sheet's sides
    let w = full.0;
    let paper = median(
        ((0.023 * w) as i32..=(0.036 * w) as i32)
            .step_by(4)
            .flat_map(|d| {
                [(e.u0, 1.0f32), (e.u1, -1.0)].map(|(pos, inward)| {
                    median(edge_line(gray, &e, true, pos + inward * d as f32, 4.0))
                })
            })
            .flatten()
            .collect(),
    )?;
    // the trailing end: a straight line across (or a slanted shadow line, see
    // [`slant_shift`]), a shadow line proven past the paper's end there, and from there to the
    // scan's end only the plain feeder; before the other end the scanner's glow, or the plain
    // feeder past this end clearly darker than the paper (a page without the feeder around it
    // is as light as its paper there)
    [(3, true), (2, false)].into_iter().find_map(|(k, bottom)| {
        let tight = tighten(e, gray, [bottom, !bottom]);
        let straight = edge_run(&e, &pts, bin, k) >= END_LINE_RUN;
        let beyond = prove_beyond(gray, &tight, k, feeder, !straight)?;
        let end = if bottom { tight.v1 } else { tight.v0 };
        let out = if bottom { 1.0 } else { -1.0 };
        // past the line (at its end furthest out, where it is slanted)
        let (s, c) = e.angle.to_radians().sin_cos();
        let reach = [e.u0, e.u1]
            .map(|t| (beyond.fit.0 + beyond.fit.1 * t - end) * out)
            .into_iter()
            .fold(0.0f32, f32::max);
        let from = end + out * (reach + MAX_BAND * w + 2.0 * bin);
        let past = |x: f32, y: f32| (-x * s + y * c - from) * out > 0.0;
        let marks = pts.iter().filter(|(x, y)| past(*x, *y)).count();
        let mut g = Vec::new();
        for sy in 0..small.h {
            for sx in 0..small.w {
                let x = (sx as f32 + 0.5) * bin - full.0 / 2.0;
                let y = (sy as f32 + 0.5) * bin - full.1 / 2.0;
                if past(x, y) {
                    g.push(small.px[sy * small.w + sx]);
                }
            }
        }
        let n = g.len() as f32;
        if n < 64.0 || marks as f32 > MAX_OUTSIDE * pts.len() as f32 {
            return None;
        }
        let mean = g.iter().sum::<f32>() / n;
        let spread = (g.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / n).sqrt();
        if mean < MIN_BACKGROUND || spread > MAX_BACKGROUND_SPREAD {
            return None;
        }
        (whole && (lit[usize::from(!bottom)] || mean <= paper - 2.0 * MIN_PAPER_STEP)
            || fades_out(gray, &beyond, paper.min(feeder)))
        .then_some(beyond)
    })
}

/// `e` reaching to the scan's border where only one of two edges facing each other was found:
/// the sheet runs off the scan at the other side along its whole length, or its blank other end
/// is as light as the feeder. What lies past the end found is then told by the shadow's shape
/// alone (see [`fades_out`]).
fn to_scan_edges(mut e: Edges, full: (f32, f32), min_side: f32) -> Edges {
    let reach = |a: &mut f32, b: &mut f32, len: f32| {
        if *b - *a < min_side {
            if *a + *b < 0.0 {
                *b = len / 2.0;
            } else {
                *a = -len / 2.0;
            }
        }
    };
    reach(&mut e.u0, &mut e.u1, full.0);
    reach(&mut e.v0, &mut e.v1, full.1);
    e
}

/// Whether the line proven in `beyond` is the shadow under a trailing edge by its shape, next to
/// paper of grey `base`: black (see [`BLACK_LINE`]), sharp towards the paper (2 px at most) and
/// fading out away from it (4 px or more; measured: 0-1 px and 5-8 px), at 3 of 4 points along the
/// proven line ([`prove_line`] has made sure that it is long enough). A printed bar is as sharp on both
/// sides.
fn fades_out(gray: &GrayImage, beyond: &Beyond, base: f32) -> bool {
    let (w, h) = (gray.width() as f32, gray.height() as f32);
    let (s, c) = beyond.angle.to_radians().sin_cos();
    let grey = |t: f32, n: f32| {
        let (u, v) = if beyond.side { (n, t) } else { (t, n) };
        let x = w / 2.0 + u * c - v * s;
        let y = h / 2.0 + u * s + v * c;
        (x >= 0.0 && y >= 0.0 && x < w && y < h)
            .then(|| f32::from(gray.get_pixel(x as u32, y as u32)[0]))
    };
    let (dark, black) = shadow_levels(base, true);
    let light = base - 2.0 * MIN_SHADOW;
    let len = (2.0 * MAX_BAND * w) as i32;
    let (mut seen, mut shadow) = (0, 0);
    for (i, &n) in beyond.inner.iter().enumerate().step_by(8) {
        if n.is_nan() {
            continue;
        }
        seen += 1;
        // from 8 px inside the paper outwards
        let g: Option<Vec<f32>> = (-8..=len)
            .map(|d| grey(beyond.t0 + i as f32, n + beyond.out * d as f32))
            .collect();
        let Some(g) = g else { continue };
        let Some(first) = g.iter().position(|&v| v < black) else {
            continue;
        };
        let inner = g[..first].iter().rev().take_while(|&&v| v < dark).count();
        let Some(end) = g[first..].iter().position(|&v| v >= light) else {
            continue;
        };
        let last = g[first..first + end]
            .iter()
            .rposition(|&v| v < black)
            .unwrap_or(0);
        shadow += usize::from(inner <= 2 && end - 1 - last >= 4);
    }
    seen > 0 && shadow * 4 >= seen * 3
}

/// Paints in `rgb` what `beyond` (see [`end_line`]) proves to lie past the paper's end in the
/// feeder's colour, where it is darker than that: the shadow line and the feeder past it. The
/// feeder's colour is that of the scan past the line.
fn paint_end(rgb: &mut RgbImage, beyond: &Beyond) {
    use image::Pixel;
    let (w, h) = (rgb.width() as f32, rgb.height() as f32);
    let (s, c) = beyond.angle.to_radians().sin_cos();
    let frame = |x: u32, y: u32| {
        let (dx, dy) = (x as f32 + 0.5 - w / 2.0, y as f32 + 0.5 - h / 2.0);
        (dx * c + dy * s, -dx * s + dy * c)
    };
    let mut around: [Vec<u8>; 3] = Default::default();
    for y in (0..rgb.height()).step_by(2) {
        for x in (0..rgb.width()).step_by(2) {
            let (u, v) = frame(x, y);
            if beyond.past_fit(u, v, MAX_BAND * w) {
                for (a, b) in around.iter_mut().zip(rgb.get_pixel(x, y).0) {
                    a.push(b);
                }
            }
        }
    }
    if around[0].len() < 64 {
        return;
    }
    let feeder = Rgb(around.map(|mut a| {
        a.sort_unstable();
        a[a.len() / 2]
    }));
    let level = feeder.to_luma()[0];
    for y in 0..rgb.height() {
        for x in 0..rgb.width() {
            let (u, v) = frame(x, y);
            if beyond.holds(u, v) && rgb.get_pixel(x, y).to_luma()[0] < level {
                rgb.put_pixel(x, y, feeder);
            }
        }
    }
}

/// What [`crop_image`] cuts out of a decoded scan: the paper with its margin; `None` when the
/// page stays as it is.
pub fn paper_cut(rgb: &RgbImage) -> Option<Paper> {
    if let Some((part, top)) = without_fill(rgb) {
        paper_before_fill(&part)?;
        return Some(lower(paper_cut(&part)?, top));
    }
    if let Some(paper) = crate::backing::paper(rgb).or_else(|| crate::carrier::paper(rgb)) {
        return Some(paper);
    }
    Some(plan(rgb)?.0)
}

/// The cut of a decoded scan and what of its margins is painted (see [`crop_image`]): the
/// paper found with its margin of feeder; each edge of a sheet of light paper that has no print
/// near it is put [`TRIM`] inside the paper instead (see [`trims`]), and its margin is not
/// painted.
fn plan(rgb: &RgbImage) -> Option<(Paper, Clear)> {
    plan_found(rgb, locate_rgb(rgb)?)
}

/// [`plan`] for the paper found.
fn plan_found(rgb: &RgbImage, (paper, mut clear): (Paper, Clear)) -> Option<(Paper, Clear)> {
    let Some(sheet) = clear.sheet.take() else {
        return Some((with_margin(paper, rgb), clear));
    };
    let luma = image::DynamicImage::ImageRgb8(rgb.clone()).to_luma8();
    let inside = trims(rgb, &luma, &sheet);
    // a side that keeps its margin (a mark printed at the paper's edge) keeps the shadow along
    // it too, which turns into a broken line once the background is made white: painted where
    // it is proven to lie beyond the paper
    let mm = rgb.width() as f32 / 221.0;
    let (a, b) = (sheet.e.u1 - sheet.e.u0, sheet.e.v1 - sheet.e.v0);
    if a.min(b) >= TRIM_MIN_SIDES.0 * mm && a.max(b) >= TRIM_MIN_SIDES.1 * mm {
        for k in 0..2 {
            if inside[k].is_none() && clear.beyond[k].is_none() {
                clear.beyond[k] = prove_beyond(&luma, &sheet.e, k, sheet.feeder, false);
            }
        }
    }
    if inside.iter().all(Option::is_none) {
        return Some((with_margin(paper, rgb), clear));
    }
    let e = sheet.e;
    let m = rgb.width() as f32
        * if e.angle.abs() < STRAIGHT {
            STRAIGHT_MARGIN
        } else {
            MARGIN
        };
    let at = [e.u0 - m, e.u1 + m, e.v0 - m, e.v1 + m];
    let [u0, u1, v0, v1] = std::array::from_fn(|k| inside[k].unwrap_or(at[k]));
    let cut = Edges {
        u0,
        u1,
        v0,
        v1,
        ..e
    };
    for (k, t) in inside.iter().enumerate() {
        if t.is_some() {
            clear.beyond[k] = None;
        }
    }
    clear.centre = ((u0 + u1) / 2.0, (v0 + v1) / 2.0);
    Some((
        paper_of(&cut, (rgb.width() as f32, rgb.height() as f32)),
        clear,
    ))
}

/// The paper `p` found in `rgb` with the margin of feeder the cut keeps around it.
fn with_margin(mut p: Paper, rgb: &RgbImage) -> Paper {
    let share = if p.angle.abs() < STRAIGHT {
        STRAIGHT_MARGIN
    } else {
        MARGIN
    };
    let m = share * rgb.width() as f32;
    p.width += 2.0 * m;
    // a blank back keeps the scan's own length: there is nothing to add
    if p.height < 0.97 * rgb.height() as f32 {
        p.height += 2.0 * m;
    }
    p
}

/// The feeder's colour: that of the scan around the cut `p` (the median of each channel); `None`
/// without enough of it.
fn around(rgb: &RgbImage, p: &Paper) -> Option<Rgb<u8>> {
    let (s, c) = p.angle.to_radians().sin_cos();
    let mut around: [Vec<u8>; 3] = Default::default();
    for y in (0..rgb.height()).step_by(4) {
        for x in (0..rgb.width()).step_by(4) {
            let (dx, dy) = (x as f32 + 0.5 - p.cx, y as f32 + 0.5 - p.cy);
            let (u, v) = (dx * c + dy * s, -dx * s + dy * c);
            if u.abs() > p.width / 2.0 + 2.0 || v.abs() > p.height / 2.0 + 2.0 {
                let px = rgb.get_pixel(x, y).0;
                for (a, b) in around.iter_mut().zip(px) {
                    a.push(b);
                }
            }
        }
    }
    if around[0].len() < 64 {
        return None;
    }
    Some(Rgb(around.map(|mut a| {
        a.sort_unstable();
        a[a.len() / 2]
    })))
}

/// Paints in the cut-out `out` (the cut `p` of `rgb`) what `clear` proves to lie beyond the
/// paper (see [`clear_margins`]) in the feeder's colour, where it is darker than that: the dark
/// backing under a trailing edge, its shadow, dust. Nothing on the paper's side of a proven
/// shadow line is touched; the margin keeps its size. The feeder's colour is that of the scan
/// around the cut (the median of each channel); without enough of it the cut stays as it is.
fn paint_margins(out: &mut RgbImage, rgb: &RgbImage, p: &Paper, clear: &Clear) {
    use image::Pixel;
    let Some(feeder) = around(rgb, p) else {
        return;
    };
    let level = feeder.to_luma()[0];
    let (ow, oh) = (out.width() as f32, out.height() as f32);
    let (um, vm) = clear.centre;
    for (i, j, px) in out.enumerate_pixels_mut() {
        // in the frame of the edges found
        let (u, v) = (
            i as f32 + 0.5 - ow / 2.0 + um,
            j as f32 + 0.5 - oh / 2.0 + vm,
        );
        let g = px.to_luma()[0];
        let clears = |b: &Beyond| {
            b.holds(u, v) && (g.saturating_add(SOFT_SHADOW) >= level || !b.marked(u, v))
        };
        if g < level && clear.beyond.iter().flatten().any(clears) {
            *px = feeder;
        }
    }
}

/// Edge points of a downscaled copy, in full-resolution units relative to the image centre.
/// The blurred, downscaled grey image the edges come from.
struct Small {
    px: Vec<f32>,
    w: usize,
    h: usize,
    /// Full-resolution pixels per small pixel.
    f: f32,
}

impl Small {
    /// Grey value at a full-resolution point given relative to the image centre in the frame
    /// turned by (s, c); `None` outside the image.
    fn at(&self, full: (f32, f32), u: f32, v: f32, (s, c): (f32, f32)) -> Option<f32> {
        let x = (full.0 / 2.0 + u * c - v * s) / self.f - 0.5;
        let y = (full.1 / 2.0 + u * s + v * c) / self.f - 0.5;
        if x < 0.0 || y < 0.0 || x >= (self.w - 1) as f32 || y >= (self.h - 1) as f32 {
            return None;
        }
        Some(self.px[y.round() as usize * self.w + x.round() as usize])
    }
}

fn edge_points(gray: &GrayImage, edge: f32) -> (Vec<(f32, f32)>, Small) {
    let (w, h) = gray.dimensions();
    let f = w.max(h).div_ceil(800).max(1);
    let (sw, sh) = ((w / f) as usize, (h / f) as usize);
    // box-average f x f blocks
    let mut small = vec![0f32; sw * sh];
    for sy in 0..sh {
        for sx in 0..sw {
            let mut sum = 0u32;
            for y in 0..f {
                for x in 0..f {
                    sum += u32::from(gray.get_pixel(sx as u32 * f + x, sy as u32 * f + y)[0]);
                }
            }
            small[sy * sw + sx] = sum as f32 / (f * f) as f32;
        }
    }
    // 3x3 blur
    let at = |v: &Vec<f32>, x: isize, y: isize| {
        let x = x.clamp(0, sw as isize - 1) as usize;
        let y = y.clamp(0, sh as isize - 1) as usize;
        v[y * sw + x]
    };
    let mut blur = vec![0f32; sw * sh];
    for y in 0..sh as isize {
        for x in 0..sw as isize {
            let mut s = 0.0;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    s += at(&small, x + dx, y + dy);
                }
            }
            blur[y as usize * sw + x as usize] = s / 9.0;
        }
    }
    let ff = f as f32;
    let (hw, hh) = (w as f32 / 2.0, h as f32 / 2.0);
    let mut pts = Vec::new();
    let m = 3;
    for y in m..sh.saturating_sub(m) {
        for x in m..sw.saturating_sub(m) {
            let (xi, yi) = (x as isize, y as isize);
            let gx = at(&blur, xi + 1, yi) - at(&blur, xi - 1, yi);
            let gy = at(&blur, xi, yi + 1) - at(&blur, xi, yi - 1);
            if gx.hypot(gy) > edge {
                pts.push(((x as f32 + 0.5) * ff - hw, (y as f32 + 0.5) * ff - hh));
            }
        }
    }
    (
        pts,
        Small {
            px: blur,
            w: sw,
            h: sh,
            f: ff,
        },
    )
}

/// Outermost lines (start of the first, end of the last histogram bin with enough points) along
/// one axis, plus how far each of them runs: the number of bin-sized steps along the line
/// (`along`, the points' other coordinate) that hold at least one of its points. Both come with
/// their [`range`]; `bins` is room for each value's bin, used again from turn to turn. A line counts
/// by its length, not by its points: the dark shadow under a trailing edge gives two or three
/// points per step (both its flanks), a thin side line one, and the turn is chosen by the most
/// line length (see [`search`]).
fn lines(
    vals: &[f32],
    (lo, hi): (f32, f32),
    along: &[f32],
    (a_lo, a_hi): (f32, f32),
    other_extent: f32,
    bin: f32,
    bins: &mut Vec<u32>,
) -> Option<(f32, f32, usize, usize)> {
    bins.clear();
    bins.extend(vals.iter().map(|v| ((v - lo) / bin) as u32));
    let n = ((hi - lo) / bin).floor() as usize + 1;
    let mut hist = vec![0usize; n];
    for k in bins.iter() {
        hist[*k as usize] += 1;
    }
    let need = (0.15 * other_extent / bin).max(8.0) as usize;
    let first = hist.iter().position(|&c| c >= need)?;
    let last = hist.iter().rposition(|&c| c >= need)?;
    // a slanted edge spreads over neighbouring bins: count three of them
    let steps = ((a_hi - a_lo) / bin).floor() as usize + 1;
    let (mut at_first, mut at_last) = (vec![false; steps], vec![false; steps]);
    let (first_bins, last_bins) = (first..first + 3, last.saturating_sub(2)..last + 1);
    for (k, a) in bins.iter().zip(along) {
        let k = *k as usize;
        let (f, l) = (first_bins.contains(&k), last_bins.contains(&k));
        if f || l {
            let step = ((a - a_lo) / bin) as usize;
            at_first[step] |= f;
            at_last[step] |= l;
        }
    }
    let run = |hit: Vec<bool>| hit.into_iter().filter(|&h| h).count();
    Some((
        lo + first as f32 * bin,
        lo + (last + 1) as f32 * bin,
        run(at_first),
        run(at_last),
    ))
}

/// The smallest and the largest of `vals`, eight at a time: this runs for every turn tried.
fn range(vals: &[f32]) -> (f32, f32) {
    let (mut lo, mut hi) = ([f32::INFINITY; 8], [f32::NEG_INFINITY; 8]);
    let (eights, rest) = vals.as_chunks::<8>();
    for eight in eights {
        for i in 0..8 {
            lo[i] = if eight[i] < lo[i] { eight[i] } else { lo[i] };
            hi[i] = if eight[i] > hi[i] { eight[i] } else { hi[i] };
        }
    }
    (
        lo.iter().chain(rest).copied().fold(f32::INFINITY, f32::min),
        hi.iter()
            .chain(rest)
            .copied()
            .fold(f32::NEG_INFINITY, f32::max),
    )
}

/// Paper edges found at one turn: `u` across, `v` along the feed, relative to the image centre in
/// the turned frame.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Edges {
    angle: f32,
    u0: f32,
    u1: f32,
    v0: f32,
    v1: f32,
    /// Only the two side edges were found; `v0..v1` is the scan's whole length.
    sides_only: bool,
}

/// Tries every turn up to `turns` tenths of a degree and keeps the one whose outermost lines run
/// the longest together (see [`lines`]): at the paper's own turn its straight edges each fall into a few bins. A thick
/// shadow line a little out of square with the sides (an envelope's trailing edge) must not
/// outweigh both sides by its many points. With `length` (the scan's) only the side lines count
/// and the edges span that length. Returns the edges with the line length (in bins) on the
/// weakest side and on the weaker of top and bottom.
fn search(
    pts: &[(f32, f32)],
    bin: f32,
    length: Option<f32>,
    turns: i32,
) -> Option<(Edges, usize, usize)> {
    let (xs, ys): (Vec<f32>, Vec<f32>) = pts.iter().copied().unzip();
    let mut us = vec![0f32; pts.len()];
    let mut vs = vec![0f32; pts.len()];
    let mut bins = Vec::with_capacity(pts.len());
    let mut best: Option<(usize, Edges, usize, usize)> = None;
    // 0, +0.1, -0.1, +0.2, ...: on equal scores the smaller skew wins
    for k in 0..=2 * turns {
        let tenths = if k % 2 == 1 { (k + 1) / 2 } else { -(k / 2) };
        let angle = tenths as f32 / 10.0;
        let (s, c) = angle.to_radians().sin_cos();
        for ((u, x), y) in us.iter_mut().zip(&xs).zip(&ys) {
            *u = x * c + y * s;
        }
        for ((v, x), y) in vs.iter_mut().zip(&xs).zip(&ys) {
            *v = -x * s + y * c;
        }
        let (ru, rv) = (range(&us), range(&vs));
        let tall = length.unwrap_or(rv.1 - rv.0);
        let Some((u0, u1, nu0, nu1)) = lines(&us, ru, &vs, rv, tall, bin, &mut bins) else {
            continue;
        };
        let (v0, v1, nv0, nv1) = match length {
            Some(l) => (-l / 2.0, l / 2.0, 0, 0),
            None => match lines(&vs, rv, &us, ru, ru.1 - ru.0, bin, &mut bins) {
                Some(found) => found,
                None => continue,
            },
        };
        let score = nu0 + nu1 + nv0 + nv1;
        if best.is_none_or(|b| score > b.0) {
            let e = Edges {
                angle,
                u0,
                u1,
                v0,
                v1,
                sides_only: length.is_some(),
            };
            best = Some((score, e, nu0.min(nu1), nv0.min(nv1)));
        }
    }
    best.map(|(_, e, nu, nv)| (e, nu, nv))
}

/// The paper in a grey scan (see [`locate_rgb`]) from the edge points stronger than `edge`, and
/// the sides whose margin is cleared. Turned by up to `turns` tenths of a degree; with more than
/// [`MAX_TENTHS`] only a small object turned further than that, all four edges of which are found.
fn locate_with(gray: &GrayImage, edge: f32, turns: i32) -> Option<(Paper, Clear)> {
    let (w, h) = gray.dimensions();
    let (pts, small) = edge_points(gray, edge);
    let bin = small.f;
    if pts.len() < 50 {
        return None;
    }
    // the scan is as wide as the feeder (about 221 mm) and the smallest paper the iX1600 takes
    // is 50.8 mm: anything narrower or shorter is not a sheet (a text block, a logo).
    let min_side = MIN_PAPER * w as f32;
    let full = (w as f32, h as f32);
    let far = turns > MAX_TENTHS;
    let tried = if far { turns + PAST_FAR_TENTHS } else { turns };
    let found = search(&pts, bin, None, tried);
    if far
        && !found.is_some_and(|(e, _, _)| {
            (MAX_TENTHS + 1..=turns).contains(&((10.0 * e.angle.abs()).round() as i32))
                && e.u1 - e.u0 <= MAX_FAR_WIDTH * w as f32
        })
    {
        return None;
    }
    let four = found.filter(|&(e, nu, nv)| {
        e.u1 - e.u0 >= min_side
            && e.v1 - e.v0 >= min_side
            // share of each side covered by its line, the weakest counts
            && (nu as f32 / ((e.v1 - e.v0) / bin)).min(nv as f32 / ((e.u1 - e.u0) / bin))
                >= MIN_LINE
    });
    // a sheet lying against one side of the feed (fed without the paper guides): the paper runs
    // on to the scan's border there, so the outermost line found on that side is print, and
    // cutting at it would cut into the paper
    if let Some((e, _, _)) = found {
        match against_side(e, &pts, &small, gray) {
            Touching::No => {}
            Touching::Cut(e) => return plain(e, full),
            Touching::Whole => return None,
        }
    }
    if let Some((e, _, _)) = four {
        // turned that far, light paper must show at one side at least (print can run along the
        // other), or a page whose edges cannot be seen would be cut at its text
        let shows = |(pos, inward)| real_side(&e, &small, full, pos, inward);
        if (!far || [(e.u0, 1.0), (e.u1, -1.0)].into_iter().any(shows))
            && let Some((paper, clear)) = light_sheet(e, &pts, &small, gray)
        {
            // a band of the backing proven under an end: its outer edge, a little out of square
            // with the paper, can have turned the paper found. Looked at again without the
            // points beyond the paper's end, the paper's own edge there is the line. That look
            // is taken only when it proves the same ends and is no smaller (nothing of the paper
            // may go); otherwise the first stays.
            let bin = small.f;
            let (s, c) = paper.angle.to_radians().sin_cos();
            let kept: Vec<(f32, f32)> = pts
                .iter()
                .copied()
                .filter(|(x, y)| {
                    let v = -x * s + y * c;
                    !(clear[2].is_some() && v < paper.v0 - 2.0 * bin
                        || clear[3].is_some() && v > paper.v1 + 2.0 * bin)
                })
                .collect();
            let again = (clear[2].is_some() || clear[3].is_some())
                .then(|| search(&kept, bin, None, turns))
                .flatten()
                .filter(|(a, _, _)| {
                    a.angle != paper.angle
                        && (a.angle - paper.angle).abs() <= 0.5
                        && (a.u1 - a.u0 - (e.u1 - e.u0)).abs() <= 2.0 * bin
                })
                .and_then(|(a, _, _)| light_sheet(a, &kept, &small, gray));
            let same =
                |a: &[Option<Beyond>; 4]| (2..4).all(|k| a[k].is_some() == clear[k].is_some());
            let (paper, clear) = match again {
                Some((a, again))
                    if same(&again)
                        && a.u1 - a.u0 >= paper.u1 - paper.u0 - 1.0
                        && a.v1 - a.v0 >= paper.v1 - paper.v0 - 1.0 =>
                {
                    (a, again)
                }
                _ => (paper, clear),
            };
            return cleared_with(paper, clear, &small, full);
        }
        // darker than the feeder: a plastic card or dark card stock, whose edges are clear
        // steps. It needs neither widening (nothing lighter than the feeder lies around it) nor
        // tightening onto a shadow (that merges with the dark object).
        if let Some(d) = dark_object(e, &pts, &small, gray) {
            return plain(d, full);
        }
    }
    if far {
        return runs_out(&pts, &small, gray, tried, turns);
    }
    // the only line across is one end of the sheet: the nearly empty back of a letter, with no
    // print to give a line at its other end, where the light feeder shows no edge either (only
    // the glow). Both lines found across are then the two sides of the shadow under the
    // trailing edge, and the other end lies where the side lines end.
    if four.is_none()
        && let Some((e, _, nv)) = found
        && e.u1 - e.u0 >= min_side
        && e.v1 - e.v0 < min_side
        && nv as f32 / ((e.u1 - e.u0) / bin) >= MIN_LINE
        && let Some((e, settled)) = one_end(e, &pts, &small, full)
        && e.v1 - e.v0 >= min_side
        && is_paper(&e, &pts, &small, full)
    {
        // the end taken from the side lines stays where they end: a faint dip a little into
        // the paper behind the glow is no border
        return cleared(
            tighten(widen(e, &small, full, settled), gray, settled),
            &small,
            gray,
        );
    }
    // the lines across are no edges, but the sides run from end to end: a white envelope with
    // its leading edge in the glow and handwriting spread over its upper half, which gives a
    // band of points but no straight line
    if four.is_none()
        && let Some((e, _, _)) = found
        && e.u1 - e.u0 >= min_side
        && let Some((e, settled)) = sides_and_end(e, &pts, &small, full)
        && e.v1 - e.v0 >= min_side
        && is_paper(&e, &pts, &small, full)
    {
        return cleared(
            tighten(widen(e, &small, full, settled), gray, settled),
            &small,
            gray,
        );
    }
    // no usable top and bottom: a blank back side, where the feeder's leading and trailing
    // background is as white as the paper, or a torn-off receipt, whose torn ends are no
    // straight lines and whose end can run out of the scan. The sides still run along the grey
    // feeder: if both are clear lines over most of the scan's length, the width is cut and the
    // page straightened; the length stays as scanned.
    let (e, nu, _) = search(&pts, bin, Some(full.1), turns)?;
    if e.u1 - e.u0 < min_side || (nu as f32) < MIN_SIDE_RUN * full.1 / bin {
        return None;
    }
    let reach = scan_ends(&e, &pts, bin, full);
    // four lines were found but are no paper: that is a sheet running out of the scan's end
    // only if its sides run on to that end. Otherwise the page stays as it is (the lines can
    // be a sheet measured at a wrong turn, which the sides alone would cut too long).
    if four.is_some() && reach == [false, false] {
        return None;
    }
    if !is_paper(&e, &pts, &small, full) {
        return None;
    }
    let e = tighten(widen(e, &small, full, [false, false]), gray, [false; 2]);
    plain(cover_ends(e, full, reach), full)
}

/// A receipt turned further than [`MAX_TENTHS`] that runs out of the scan at one end or both: its
/// corners there lie further outside than those of a sheet whose four edges were seen, and the
/// line found across is print (a logo). As for a receipt turned less, its two sides alone
/// decide: each clearly lighter than the feeder beyond it, along most of the scan's length. The
/// cut holds all that was scanned between them at the ends it runs out of. Looked for up to
/// `tried` tenths of a degree, taken up to `turns`.
fn runs_out(
    pts: &[(f32, f32)],
    small: &Small,
    gray: &GrayImage,
    tried: i32,
    turns: i32,
) -> Option<(Paper, Clear)> {
    let full = (gray.width() as f32, gray.height() as f32);
    let bin = small.f;
    let (e, nu, _) = search(pts, bin, Some(full.1), tried)?;
    let width = e.u1 - e.u0;
    if !(MAX_TENTHS + 1..=turns).contains(&((10.0 * e.angle.abs()).round() as i32))
        || !(MIN_PAPER * full.0..=MAX_FAR_WIDTH * full.0).contains(&width)
        || (nu as f32) < MIN_SIDE_RUN * full.1 / bin
    {
        return None;
    }
    let reach = scan_ends(&e, pts, bin, full);
    if reach == [false, false] || !is_paper(&e, pts, small, full) {
        return None;
    }
    let e = tighten(widen(e, small, full, [false, false]), gray, [false; 2]);
    plain(cover_ends(e, full, reach), full)
}

/// [`finish`] for paper whose margins stay as scanned.
fn plain(e: Edges, full: (f32, f32)) -> Option<(Paper, Clear)> {
    Some((finish(e, full)?, Clear::default()))
}

/// [`finish`] with what of the margins of `e` is proven to lie beyond the paper.
fn cleared_with(
    e: Edges,
    beyond: [Option<Beyond>; 4],
    small: &Small,
    full: (f32, f32),
) -> Option<(Paper, Clear)> {
    let centre = ((e.u0 + e.u1) / 2.0, (e.v0 + e.v1) / 2.0);
    let sheet = feeder_level(&e, small, full).map(|feeder| Sheet {
        e,
        lit: glow_beyond(&e, small, full),
        feeder,
    });
    Some((
        finish(e, full)?,
        Clear {
            centre,
            beyond,
            sheet,
        },
    ))
}

/// The four edges `e` found as a sheet of light paper: its ends from the side lines where they
/// tell (see [`side_ends`]), checked to be paper (see [`is_paper`]), widened and tightened onto
/// the paper, and what of each margin with dirt in it is proven to lie beyond the paper (see
/// [`clear_margins`]).
fn light_sheet(
    e: Edges,
    pts: &[(f32, f32)],
    small: &Small,
    gray: &GrayImage,
) -> Option<(Edges, [Option<Beyond>; 4])> {
    let full = (gray.width() as f32, gray.height() as f32);
    let (paper, settled) = side_ends(e, pts, small, full);
    if !is_paper(&paper, pts, small, full) {
        return None;
    }
    let wide = widen(paper, small, full, settled);
    let e = tighten(wide, gray, [false; 2]);
    let Some(feeder) = feeder_level(&e, small, full) else {
        return Some((e, Default::default()));
    };
    let e = off_light(e, &wide, &paper, gray, feeder);
    if paper_past_sides(&e, gray, feeder) || shadow_past_sides(&e, gray, feeder) {
        return None;
    }
    let e = past_glow(e, gray, feeder);
    Some((e, clear_margins(&e, gray, feeder)))
}

/// Whether the paper of `e` goes on past one of its side lines (in 1 row of 10, for 1 mm or
/// more before the scan's border): then that line is no side of the sheet (print, a mark, the
/// end of what the scanner saw), and the sheet's own side lies at or beyond the border. Only
/// paper that differs from the `feeder` (grey paper) can be told from it there: its grey within
/// [`PAPER_SPREAD`] (the shadow along a real side, a ramp, passes that only for a few pixels).
fn paper_past_sides(e: &Edges, gray: &GrayImage, feeder: f32) -> bool {
    let w = gray.width() as f32;
    let full = (w, gray.height() as f32);
    let (s, c) = e.angle.to_radians().sin_cos();
    let Some(paper) = side_grey(e, gray) else {
        return false;
    };
    if feeder - paper < MIN_SHADOW + MIN_PAPER_STEP {
        return false;
    }
    let run = (0.0045 * w).ceil() as usize;
    [(e.u0, -1.0f32), (e.u1, 1.0)]
        .into_iter()
        .any(|(pos, out)| {
            let (mut rows, mut on) = (0, 0);
            let mut v = e.v0 + 0.05 * (e.v1 - e.v0);
            while v < e.v1 - 0.05 * (e.v1 - e.v0) {
                rows += 1;
                // from just past the line to the scan's border (the shadow along a real side passes
                // the paper's grey only for a few pixels)
                let mut d = 4.0;
                let mut length = 0;
                loop {
                    let u = pos + out * d;
                    let x = full.0 / 2.0 + u * c - v * s;
                    let y = full.1 / 2.0 + u * s + v * c;
                    if x < 0.0 || y < 0.0 || x >= full.0 || y >= full.1 {
                        break;
                    }
                    let g = f32::from(gray.get_pixel(x as u32, y as u32)[0]);
                    length = if (g - paper).abs() <= PAPER_SPREAD {
                        length + 1
                    } else {
                        0
                    };
                    if length >= run {
                        on += 1;
                        break;
                    }
                    d += 1.0;
                }
                v += 8.0;
            }
            rows > 0 && on * 10 >= rows
        })
}

/// Whether a sheet's shadow line lies further out than one of the side lines of `e`: in 1 row
/// of 4, past 1 mm or more as light as the paper or the `feeder`, a run at least
/// [`MIN_SHADOW_RUN`] wide and twice [`MIN_SHADOW`] darker than both. Then that line is no side
/// of the sheet but the edge of its text: paper almost as grey as the feeder shows no step at
/// its own side, whose shadow stays below [`EDGE`], and looks the same on both sides of the
/// text's edge, so nothing else tells (see [`paper_past_sides`] for darker paper). Beyond a
/// real side only its own shadow lies, right at the line, and then the plain feeder.
fn shadow_past_sides(e: &Edges, gray: &GrayImage, feeder: f32) -> bool {
    let w = gray.width() as f32;
    let Some(paper) = side_grey(e, gray) else {
        return false;
    };
    let base = paper.min(feeder);
    let light = (STRAIGHT_MARGIN * w).ceil() as usize;
    let dark = (MIN_SHADOW_RUN * w).ceil() as usize;
    [(e.u0, -1.0f32), (e.u1, 1.0)]
        .into_iter()
        .any(|(pos, out)| {
            let (mut rows, mut shaded) = (0, 0);
            let mut v = e.v0 + 0.05 * (e.v1 - e.v0);
            while v < e.v1 - 0.05 * (e.v1 - e.v0) {
                rows += 1;
                let (mut lit, mut run) = (0, 0);
                let line = (0..).map_while(|d| grey_at(gray, e, pos + out * d as f32, v));
                for g in line {
                    if lit < light {
                        lit = if g >= base - MIN_SHADOW { lit + 1 } else { 0 };
                        continue;
                    }
                    run = if g <= base - 2.0 * MIN_SHADOW {
                        run + 1
                    } else {
                        0
                    };
                    if run >= dark {
                        shaded += 1;
                        break;
                    }
                }
                v += 8.0;
            }
            shaded * 4 >= rows && rows > 0
        })
}

/// Moves each end of `e` (after [`tighten`]) back in over light that is no paper, where the scan
/// proves it. [`widen`] takes every strip lighter than the feeder for paper: at a leading edge
/// also the scanner's glow in front of it (see [`behind_glow`]), under a trailing edge the
/// feeder's light rim past the shadow. That rim is known by the black line between it and the
/// paper: `found` is the edge before widening, and from there [`tighten`] finds a line
/// [`BLACK_LINE`] darker than the `feeder`, with paper clearly lighter than the rim after it (a
/// frame printed near a card's border has the same white on both sides). An end never moves past
/// anything darker than the feeder (see [`Rows`]).
fn off_light(e: Edges, wide: &Edges, found: &Edges, gray: &GrayImage, feeder: f32) -> Edges {
    let mut out = e;
    let from_found = std::cell::OnceCell::new();
    for (k, inward) in [(2, 1.0f32), (3, -1.0)] {
        let pos = |e: &Edges| if k == 2 { e.v0 } else { e.v1 };
        let mut at = pos(&e);
        // widened, and no shadow line found from there
        let rim = (pos(found) - pos(wide)) * inward;
        if rim > 0.0 && at == pos(wide) {
            let tight = pos(from_found.get_or_init(|| tighten(*found, gray, [false; 2])));
            let rows = Rows::new(gray, &e, at, inward);
            let line = (tight - at) * inward;
            let past = line + (STRAIGHT_MARGIN * gray.width() as f32).ceil();
            let lightest = (0..=rim as i32)
                .filter_map(|d| rows.median(d as f32))
                .fold(0.0, f32::max);
            if line > rim
                && rows.median(line).is_some_and(|g| g <= feeder - BLACK_LINE)
                && rows
                    .median(past)
                    .is_some_and(|g| g >= lightest + 2.0 * MIN_PAPER_STEP)
                && rows.first_dark(rim, feeder).is_none()
            {
                at = tight;
            }
        }
        if let Some(d) = behind_glow(&Rows::new(gray, &e, at, inward), gray, feeder) {
            at += inward * d;
        }
        if k == 2 {
            out.v0 = at;
        } else {
            out.v1 = at;
        }
    }
    out
}

/// How far in from an end the paper begins, when the end lies on the outer side of the
/// scanner's glow: the plain feeder up to the end, then a band at least [`MIN_GLOW`] lighter
/// than it and no wider than [`MAX_GLOW`], then a sharp step down ([`MIN_GLOW_STEP`]) to paper
/// that is still no darker than the feeder. Print in the way (a dark block reaching a card's
/// border) stops it, and so do the shadows beside the paper: beside the glow there are none, a
/// white border of the paper itself has them. `None` without all that: paper as light as the glow shows no step.
fn behind_glow(rows: &Rows, gray: &GrayImage, feeder: f32) -> Option<f32> {
    let px = gray.width() as f32 / 2608.0;
    // the plain feeder 0.7 to 1.4 mm out; a shadow line there is a trailing edge
    for d in [-16.0f32, -12.0, -8.0] {
        let g = rows.median(d * px)?;
        if !(feeder - MIN_PAPER_STEP..feeder + MIN_PAPER_STEP).contains(&g) {
            return None;
        }
    }
    let levels: Vec<f32> = (0..=(MAX_GLOW * gray.width() as f32).ceil() as i32)
        .map_while(|d| rows.median(d as f32))
        .collect();
    let sharp = (6.0 * px).ceil() as usize;
    let mut peak = f32::NEG_INFINITY;
    for (d, &g) in levels.iter().enumerate() {
        if g < feeder - MIN_PAPER_STEP {
            return None;
        }
        let glow = peak >= feeder + MIN_GLOW;
        // the step: from the band's own light down within half a millimetre
        if glow && g <= peak - MIN_GLOW_STEP {
            let before = levels[d.saturating_sub(sharp)];
            if before < peak - 1.0 {
                return None;
            }
            let after = &levels[d..levels.len().min(d + sharp)];
            let (foot, low) = after.iter().enumerate().min_by(|a, b| a.1.total_cmp(b.1))?;
            if *low < feeder {
                return None;
            }
            let to = (d + foot) as f32;
            let dark = rows.first_dark(to, feeder).unwrap_or(to);
            return Some(rows.first_shaded(to, feeder).map_or(dark, |s| s.min(dark)));
        }
        peak = peak.max(g);
    }
    None
}

/// The rows of the scan from an end of the paper inwards, over the paper's width.
struct Rows<'a> {
    gray: &'a GrayImage,
    e: &'a Edges,
    pos: f32,
    inward: f32,
}

impl<'a> Rows<'a> {
    fn new(gray: &'a GrayImage, e: &'a Edges, pos: f32, inward: f32) -> Self {
        Self {
            gray,
            e,
            pos,
            inward,
        }
    }

    fn row(&self, d: f32, step: f32) -> Vec<f32> {
        edge_line(self.gray, self.e, false, self.pos + self.inward * d, step)
    }

    /// The median of the row `d` px in.
    fn median(&self, d: f32) -> Option<f32> {
        median(self.row(d, 4.0))
    }

    /// The first row up to `to` px in with a shadow at both its ends: there the paper is.
    fn first_shaded(&self, to: f32, feeder: f32) -> Option<f32> {
        let reach = (0.006 * self.gray.width() as f32).ceil() as i32;
        (0..to.ceil() as i32).map(|d| d as f32).find(|&d| {
            let v = self.pos + self.inward * d;
            [self.e.u0, self.e.u1].into_iter().all(|u| {
                (-reach..=reach).any(|q| {
                    grey_at(self.gray, self.e, u + q as f32, v)
                        .is_some_and(|g| g < feeder - 2.0 * MIN_SHADOW)
                })
            })
        })
    }

    /// The first row up to `to` px in with print in it: with the rows before it at least
    /// [`MIN_DIRT`] pixels darker than the `feeder` by twice [`MIN_SHADOW`].
    fn first_dark(&self, to: f32, feeder: f32) -> Option<f32> {
        let mut dark = 0;
        (0..to.ceil() as i32).map(|d| d as f32).find(|&d| {
            dark += self
                .row(d, 1.0)
                .iter()
                .filter(|&&g| g < feeder - 2.0 * MIN_SHADOW)
                .count();
            dark as f32 >= MIN_DIRT
        })
    }
}

/// The grey of the scan at `u`, `v` in the frame of `e`; `None` off the scan.
fn grey_at(gray: &GrayImage, e: &Edges, u: f32, v: f32) -> Option<f32> {
    let (w, h) = (gray.width() as f32, gray.height() as f32);
    let (s, c) = e.angle.to_radians().sin_cos();
    let (x, y) = (w / 2.0 + u * c - v * s, h / 2.0 + u * s + v * c);
    (x >= 0.0 && y >= 0.0 && x < w && y < h)
        .then(|| f32::from(gray.get_pixel(x as u32, y as u32)[0]))
}

/// The grey of the paper of `e` along its two sides, 5 to 8 mm in.
fn side_grey(e: &Edges, gray: &GrayImage) -> Option<f32> {
    let w = gray.width() as f32;
    let mut levels = Vec::new();
    for d in ((0.023 * w) as i32..=(0.036 * w) as i32).step_by(4) {
        levels.extend(median(edge_line(gray, e, true, e.u0 + d as f32, 4.0)));
        levels.extend(median(edge_line(gray, e, true, e.u1 - d as f32, 4.0)));
    }
    median(levels)
}

/// Moves each end of grey paper darker than the `feeder` in past what is lighter than the paper
/// there: the scanner's glow in front of the leading edge runs straight into such paper, with
/// no dip that [`tighten`] could find, and the fainter edges (see [`FAINT_EDGE`]) can put the
/// end on the glow's outer side. At most [`MAX_TIGHTEN`]; ends of lighter paper stay, also where
/// print across a white card (a headline, a bar) makes it look grey there: its sides are not.
fn past_glow(e: Edges, gray: &GrayImage, feeder: f32) -> Edges {
    let w = gray.width() as f32;
    if side_grey(&e, gray).is_none_or(|g| g >= feeder - MIN_PAPER_STEP) {
        return e;
    }
    let steps = (MAX_TIGHTEN * w).ceil() as i32;
    let line = |pos: f32| full_line(gray, e.angle, false, pos, e.u0, e.u1);
    let mut out = e;
    for (pos, inward) in [(e.v0, 1.0f32), (e.v1, -1.0)] {
        // the plain paper 5 to 8 mm in
        let (a, b) = ((0.023 * w) as i32, (0.036 * w) as i32);
        let inside: Vec<f32> = (a..=b)
            .step_by(4)
            .filter_map(|d| line(pos + inward * d as f32))
            .collect();
        let Some(paper) = median(inside) else {
            continue;
        };
        if paper >= feeder - MIN_PAPER_STEP {
            continue;
        }
        let Some(d) = (0..=steps)
            .find(|&d| line(pos + inward * d as f32).is_none_or(|g| g <= paper + MIN_PAPER_STEP))
        else {
            continue;
        };
        if inward > 0.0 {
            out.v0 = pos + d as f32;
        } else {
            out.v1 = pos - d as f32;
        }
    }
    out
}

/// [`finish`] for light paper, with what of each margin with dirt in it is proven to lie
/// beyond the paper (see [`clear_margins`]).
fn cleared(e: Edges, small: &Small, gray: &GrayImage) -> Option<(Paper, Clear)> {
    let full = (gray.width() as f32, gray.height() as f32);
    let Some(feeder) = feeder_level(&e, small, full) else {
        return plain(e, full);
    };
    let beyond = clear_margins(&e, gray, feeder);
    cleared_with(e, beyond, small, full)
}

/// Whether the side lines run on to the scan's top and its bottom end: there the paper itself
/// runs out of the scan (a receipt torn off at the end of the feed).
fn scan_ends(e: &Edges, pts: &[(f32, f32)], bin: f32, full: (f32, f32)) -> [bool; 2] {
    let (s, c) = e.angle.to_radians().sin_cos();
    // edge points stop a few small pixels before the image's border (blur and gradient)
    let near = 6.0 * bin;
    let mut reach = [false, false];
    for (x, y) in pts {
        let u = x * c + y * s;
        if (e.u0 - bin..=e.u0 + 3.0 * bin).contains(&u)
            || (e.u1 - 3.0 * bin..=e.u1 + bin).contains(&u)
        {
            reach[0] |= *y <= -full.1 / 2.0 + near;
            reach[1] |= *y >= full.1 / 2.0 - near;
        }
    }
    reach
}

/// Lengthens a turned sides-only cut at the ends in `reach` so that it holds every scanned pixel
/// between its side lines: a band of the scan's own length, turned, leaves out a corner of the
/// scan at each end, and where the paper runs out of the scan that corner is paper.
fn cover_ends(e: Edges, full: (f32, f32), reach: [bool; 2]) -> Edges {
    let (s, c) = e.angle.to_radians().sin_cos();
    // along the paper, a point on the scan's end line `y` lies at (y - s * u) / c
    let at = |y: f32, u: f32| (y - s * u) / c;
    let mut out = e;
    if reach[0] {
        out.v0 =
            e.v0.min(at(-full.1 / 2.0, e.u0))
                .min(at(-full.1 / 2.0, e.u1));
    }
    if reach[1] {
        out.v1 = e.v1.max(at(full.1 / 2.0, e.u0)).max(at(full.1 / 2.0, e.u1));
    }
    out
}

/// The paper from its final edges; `None` when it (nearly) fills the scan and is straight.
fn finish(edges: Edges, full: (f32, f32)) -> Option<Paper> {
    let Edges {
        angle,
        u0,
        u1,
        v0,
        v1,
        ..
    } = edges;
    let (width, height) = (u1 - u0, v1 - v0);
    // nothing worth cutting: the paper (nearly) fills the scan and is straight
    if angle.abs() < 0.3 && width > 0.97 * full.0 && height > 0.97 * full.1 {
        return None;
    }
    Some(paper_of(&edges, full))
}

/// The paper (or cut) of the edges `e`.
fn paper_of(e: &Edges, full: (f32, f32)) -> Paper {
    let (s, c) = e.angle.to_radians().sin_cos();
    let (um, vm) = ((e.u0 + e.u1) / 2.0, (e.v0 + e.v1) / 2.0);
    Paper {
        angle: e.angle,
        width: e.u1 - e.u0,
        height: e.v1 - e.v0,
        cx: full.0 / 2.0 + um * c - vm * s,
        cy: full.1 / 2.0 + um * s + vm * c,
    }
}

fn median(mut v: Vec<f32>) -> Option<f32> {
    if v.len() < 8 {
        return None;
    }
    v.sort_by(f32::total_cmp);
    Some(v[v.len() / 2])
}

/// Median grey just inside and just outside a side line at `pos` (2-3 mm off it, past its
/// shadow), along the paper's length.
fn side_band(
    e: &Edges,
    small: &Small,
    full: (f32, f32),
    pos: f32,
    inward: f32,
) -> Option<(f32, f32)> {
    match side_band_parts(e, small, full, pos, inward) {
        (Some(i), Some(o)) => Some((i, o)),
        _ => None,
    }
}

/// [`side_band`] with each half on its own: the outside is `None` when it lies (mostly) beyond
/// the scan's border.
fn side_band_parts(
    e: &Edges,
    small: &Small,
    full: (f32, f32),
    pos: f32,
    inward: f32,
) -> (Option<f32>, Option<f32>) {
    band_parts(e, small, full, true, pos, inward)
}

/// [`side_band_parts`] for any edge line: along the paper's length at `u = pos` (`across`, a
/// side), else across it at `v = pos` (its top or bottom).
fn band_parts(
    e: &Edges,
    small: &Small,
    full: (f32, f32),
    across: bool,
    pos: f32,
    inward: f32,
) -> (Option<f32>, Option<f32>) {
    let sc = e.angle.to_radians().sin_cos();
    let bin = small.f;
    let (lo, hi) = if across { (e.v0, e.v1) } else { (e.u0, e.u1) };
    let at = |off: f32, t: f32| {
        let (u, v) = if across { (off, t) } else { (t, off) };
        small.at(full, u, v, sc)
    };
    let (mut inside, mut outside) = (Vec::new(), Vec::new());
    for k in 1..40 {
        let t = lo + (hi - lo) * (0.1 + 0.8 * k as f32 / 40.0);
        for d in [6.0f32, 7.0, 8.0, 9.0] {
            if let Some(g) = at(pos + inward * d * bin, t) {
                inside.push(g);
            }
            if let Some(g) = at(pos - inward * d * bin, t) {
                outside.push(g);
            }
        }
    }
    (median(inside), median(outside))
}

/// Whether both side lines are the paper's edges, each judged by `edge(pos, inward)`. A sheet
/// can lie so close to the scan's border that the feeder beyond a side line lies off the scan:
/// that side cannot be judged by its look. It counts when the other side passes and it is a long
/// straight edge line (see [`long_side`]). If the sheet really sticks out there, its corners lie
/// outside the scan, which [`is_paper`] rejects on its own.
fn sides_hold(
    e: &Edges,
    pts: &[(f32, f32)],
    small: &Small,
    full: (f32, f32),
    edge: impl Fn(f32, f32) -> bool,
) -> bool {
    let [left, right] = [(e.u0, 1.0f32), (e.u1, -1.0)].map(|(pos, inward)| {
        match side_band_parts(e, small, full, pos, inward) {
            (Some(_), None) => None,
            _ => Some(edge(pos, inward)),
        }
    });
    match (left, right) {
        (Some(l), Some(r)) => l && r,
        (None, Some(true)) => long_side(e, pts, small.f, full, true),
        (Some(true), None) => long_side(e, pts, small.f, full, false),
        _ => false,
    }
}

/// Whether the left (or right) side line is a long straight edge: its edge points run along at
/// least [`MIN_SIDE_RUN`] of the scan's length, as the side lines of a blank back must. Print
/// near the border (a short rule, the ragged edge of a text column) does not.
fn long_side(e: &Edges, pts: &[(f32, f32)], bin: f32, full: (f32, f32), left: bool) -> bool {
    let (s, c) = e.angle.to_radians().sin_cos();
    // the points of a side line lie in the first bins from its outer border (as in `side_ends`)
    let band = if left {
        e.u0 - bin..=e.u0 + 3.0 * bin
    } else {
        e.u1 - 3.0 * bin..=e.u1 + bin
    };
    // rows along the line that carry at least one of its points
    let rows = (2.0 * full.1 / bin).ceil() as usize + 1;
    let mut hit = vec![false; rows];
    for (x, y) in pts {
        if band.contains(&(x * c + y * s)) {
            let r = ((-x * s + y * c + full.1) / bin).floor();
            if r >= 0.0 && (r as usize) < rows {
                hit[r as usize] = true;
            }
        }
    }
    hit.iter().filter(|&&h| h).count() as f32 >= MIN_SIDE_RUN * full.1 / bin
}

/// Whether a side line at `pos` is the edge of grey paper: recycled paper can be as grey as the
/// feeder or a little darker, so there is no step lighter than the feeder to tell its edge
/// from print. Its edge is a clear shadow line instead, darker than both the paper and the
/// feeder, and the paper next to it (2-3 mm in, the margin) is plain. The edge of a text block
/// has print there; a filled area or a photo on a page without background has no shadow line
/// and is either much darker or not plain.
fn grey_side(e: &Edges, small: &Small, full: (f32, f32), pos: f32, inward: f32) -> bool {
    let Some((i, o)) = side_band(e, small, full, pos, inward) else {
        return false;
    };
    if i - o < -MAX_GREY_STEP {
        return false;
    }
    let sc = e.angle.to_radians().sin_cos();
    let bin = small.f;
    let mut inside = Vec::new();
    let mut darkest = f32::INFINITY;
    for d in -3..=9 {
        let mut across = Vec::new();
        for k in 1..40 {
            let t = e.v0 + (e.v1 - e.v0) * (0.1 + 0.8 * k as f32 / 40.0);
            if let Some(g) = small.at(full, pos + inward * d as f32 * bin, t, sc) {
                across.push(g);
                if d >= 6 {
                    inside.push(g);
                }
            }
        }
        if d <= 3
            && let Some(m) = median(across)
        {
            darkest = darkest.min(m);
        }
    }
    if inside.len() < 16 {
        return false;
    }
    inside.sort_by(f32::total_cmp);
    // plain: (almost) nothing in the margin is clearly darker than the paper
    let plain = inside[inside.len() / 10] >= i - MAX_MARGIN_PRINT;
    plain && darkest <= i.min(o) - MIN_SHADOW
}

/// Takes the paper's top and bottom from where its side lines end. On the light feeder the
/// leading edge of a sheet can be invisible (no shadow there, only the scanner's bright glow in
/// front of it): then the outermost line found across is print, and print above it (a
/// letterhead) makes the page look like no paper at all. The side lines still run from one end of
/// the paper to the other. Only for real sides, the paper clearly lighter than the feeder next to
/// both (a text column has no such step), and only where they reach the line found across or
/// beyond it. Returns which ends (top, bottom) were taken from the sides: widening there would
/// run on into the glow, which is lighter than the feeder too.
fn side_ends(e: Edges, pts: &[(f32, f32)], small: &Small, full: (f32, f32)) -> (Edges, [bool; 2]) {
    if e.sides_only || !real_sides(&e, pts, small, full) {
        return (e, [false, false]);
    }
    let bin = small.f;
    let (top, bottom) = side_span(&e, pts, bin);
    let mut out = e;
    let mut settled = [false, false];
    if top <= e.v0 + 2.0 * bin {
        out.v0 = e.v0.min(top);
        settled[0] = true;
    }
    if bottom >= e.v1 - 2.0 * bin {
        out.v1 = e.v1.max(bottom);
        settled[1] = true;
    }
    (out, settled)
}

/// Whether both side lines of `e` are a sheet's own (see [`real_side`]).
fn real_sides(e: &Edges, pts: &[(f32, f32)], small: &Small, full: (f32, f32)) -> bool {
    sides_hold(e, pts, small, full, |pos, inward| {
        real_side(e, small, full, pos, inward)
    })
}

/// Whether the side line of `e` at `pos` is a sheet's own: the paper next to it clearly lighter
/// than the feeder, or grey with its shadow line (see [`grey_side`]). The edge of a text column
/// has paper on both sides.
fn real_side(e: &Edges, small: &Small, full: (f32, f32), pos: f32, inward: f32) -> bool {
    matches!(side_band(e, small, full, pos, inward), Some((i, o)) if i - o >= MIN_ENDS_STEP)
        || grey_side(e, small, full, pos, inward)
}

/// Where the edge points of the two side lines start and end along the paper.
fn side_span(e: &Edges, pts: &[(f32, f32)], bin: f32) -> (f32, f32) {
    span_of(e, pts, bin, [true, true])
}

/// [`side_span`] of the left, the right or both side lines (`which`).
fn span_of(e: &Edges, pts: &[(f32, f32)], bin: f32, which: [bool; 2]) -> (f32, f32) {
    let (s, c) = e.angle.to_radians().sin_cos();
    let (mut top, mut bottom) = (f32::INFINITY, f32::NEG_INFINITY);
    for (x, y) in pts {
        let u = x * c + y * s;
        // the points of each side line lie in the first bins from its outer border
        if (which[0] && (e.u0 - bin..=e.u0 + 3.0 * bin).contains(&u))
            || (which[1] && (e.u1 - 3.0 * bin..=e.u1 + bin).contains(&u))
        {
            let v = -x * s + y * c;
            top = top.min(v);
            bottom = bottom.max(v);
        }
    }
    (top, bottom)
}

/// A sheet whose only line across is one of its ends (`e` spans just that line): the side lines
/// run from it to the other end, which is taken from where they end. Only for real sides, judged
/// along their whole length as in [`side_ends`], each a long straight line (see [`long_side`]),
/// and only when the line across lies at one end of them. Returns the edges and which end (top,
/// bottom) was taken from the sides.
fn one_end(
    e: Edges,
    pts: &[(f32, f32)],
    small: &Small,
    full: (f32, f32),
) -> Option<(Edges, [bool; 2])> {
    let bin = small.f;
    let (top, bottom) = side_span(&e, pts, bin);
    let settled = [top < e.v0 - 2.0 * bin, bottom > e.v1 + 2.0 * bin];
    if settled[0] == settled[1] {
        return None;
    }
    let e = Edges {
        v0: e.v0.min(top),
        v1: e.v1.max(bottom),
        ..e
    };
    long_real_sides(&e, pts, small, full).then_some((e, settled))
}

/// Whether the side lines of `e` are a sheet's sides from one end of it to the other: real
/// sides, judged along their whole length as in [`side_ends`], each a long straight line (see
/// [`long_side`]).
fn long_real_sides(e: &Edges, pts: &[(f32, f32)], small: &Small, full: (f32, f32)) -> bool {
    real_sides(e, pts, small, full)
        && long_side(e, pts, small.f, full, true)
        && long_side(e, pts, small.f, full, false)
}

/// A sheet whose sides are clear lines from end to end but whose lines across are no edges:
/// its leading edge cannot be seen (only the glow in front of it) and the print or handwriting
/// on it gives no straight line there either, only a band of points that the line search takes
/// for one. Its ends are taken from where the side lines end, as in [`side_ends`]: only for long
/// real sides (see [`long_real_sides`]) whose ends both lie inside the scan, and only when at
/// least one end is a clear line across (the shadow under the trailing edge, running along
/// [`MIN_LINE`] of the width at least): without one, two lines along the page are no sheet.
/// Returns the edges and which ends (top, bottom) were taken from the sides alone.
fn sides_and_end(
    e: Edges,
    pts: &[(f32, f32)],
    small: &Small,
    full: (f32, f32),
) -> Option<(Edges, [bool; 2])> {
    let bin = small.f;
    if scan_ends(&e, pts, bin, full) != [false, false] {
        return None;
    }
    let (top, bottom) = side_span(&e, pts, bin);
    let e = Edges {
        v0: top,
        v1: bottom,
        ..e
    };
    let line = [2, 3].map(|k| edge_run(&e, pts, bin, k) >= MIN_LINE);
    if line == [false, false] || !long_real_sides(&e, pts, small, full) {
        return None;
    }
    Some((e, line.map(|l| !l)))
}

/// What [`against_side`] found.
#[derive(Debug)]
enum Touching {
    /// The paper does not run on to a side of the scan.
    No,
    /// It runs on to one side and lies straight: its edges, the touching side placed so that it
    /// lies exactly on the scan's border once [`paper_cut`] adds its margin.
    Cut(Edges),
    /// It runs on to a side but cannot be cut safely (turned, wider than the scan, no clear line
    /// across, or more than the plain feeder beyond its edges): the page stays as it is.
    Whole,
}

/// A sheet lying against one side of the feed, as when it is fed without the paper guides: on
/// that side the paper runs on to the scan's border (or comes within 2 mm of it) along its whole
/// length, so no edge line shows there and the outermost line found is print. The other side
/// must be a clear edge (see [`clear_side`]). The strip 2 to 3 mm in from the touching border
/// must be paper along the sheet's whole length, and the line found on that side must have
/// paper beyond it and be no paper edge itself (see [`runs_to_border`]).
///
/// A straight sheet is cut by its other three edges: the ends where the other side line ends
/// (the leading edge in the glow) or at the line found across (the shadow under the trailing
/// edge), at least one of them a clear line. The touching side stays exactly on the scan's
/// border: nothing of the paper is cut off, at most a strip of feeder stays. A turned sheet
/// that runs on to a side stays as it is, as before: its side leaves the scan somewhere along
/// its length, and where that is cannot be told. So does a sheet wider than the scan, which
/// runs on to both sides, judged against the feeder after its trailing edge: the lines found
/// at its sides are print.
fn against_side(e: Edges, pts: &[(f32, f32)], small: &Small, gray: &GrayImage) -> Touching {
    let full = (gray.width() as f32, gray.height() as f32);
    let bin = small.f;
    if e.sides_only {
        return Touching::No;
    }
    let Some(left) = [true, false].into_iter().find(|&left| {
        clear_side(&e, pts, small, full, !left).is_some_and(|levels| {
            let span = span_of(&e, pts, bin, [!left, left]);
            runs_to_border(&e, small, full, left, levels, span)
        })
    }) else {
        // too wide: paper beyond the lines found at both sides, up to both borders
        let wide = trailing_levels(&e, pts, small, full).is_some_and(|levels| {
            [true, false]
                .into_iter()
                .all(|left| runs_to_border(&e, small, full, left, levels, (e.v0, e.v1)))
        });
        return if wide { Touching::Whole } else { Touching::No };
    };
    if e.angle.abs() >= STRAIGHT {
        // a line found within a few millimetres of the border can be the paper's own edge,
        // which the other rules judge; a line further in, with paper beyond it, is print
        let (pos, inward) = if left { (e.u0, 1.0) } else { (e.u1, -1.0) };
        let near = side_band_parts(&e, small, full, pos, inward).1.is_none();
        return if near { Touching::No } else { Touching::Whole };
    }
    // an end lies where the other side's line runs on beyond the line found across (the
    // leading edge in the glow, with the letterhead as the outermost line), else at that line
    let (top, bottom) = span_of(&e, pts, bin, [!left, left]);
    let mut out = e;
    let settled = [top < e.v0 - 2.0 * bin, bottom > e.v1 + 2.0 * bin];
    if settled[0] {
        out.v0 = top;
    }
    if settled[1] {
        out.v1 = bottom;
    }
    let border = border_at(&out, full, left, true);
    if left {
        out.u0 = border;
    } else {
        out.u1 = border;
    }
    // at least one end is a clear line across (the shadow under the trailing edge)
    let line = [2, 3].map(|k| !settled[k - 2] && edge_run(&out, pts, bin, k) >= MIN_LINE);
    if line == [false, false] {
        return Touching::Whole;
    }
    // only the plain feeder lies beyond the edges (judged before they are moved onto the
    // paper: the far flank of the shadow under the trailing edge lies beyond it then), with
    // the touching side where the border lies furthest in: a turned cut reaches beyond the
    // scan at one end of that side
    let mut inner = out;
    let border_in = border_at(&out, full, left, false);
    if left {
        inner.u0 = border_in;
    } else {
        inner.u1 = border_in;
    }
    if !plain_surroundings(&inner, pts, small, full) {
        return Touching::Whole;
    }
    let out = tighten(widen(out, small, full, settled), gray, settled);
    let mut out = paper_ends(out, gray);
    // the margin added later must not move the touching side off the scan
    let m = STRAIGHT_MARGIN * full.0;
    if left {
        out.u0 = border + m;
    } else {
        out.u1 = border - m;
    }
    Touching::Cut(out)
}

/// Moves the top and the bottom of a straight sheet's cut onto the paper's own end where the
/// scan is darker than the paper beyond it: the soft shadow under the trailing edge running
/// into a strip of the dark backing, which [`tighten`] (made for a dark line before the light
/// feeder) leaves in. From the end found, inwards at most twice [`MAX_TIGHTEN`], the cut ends
/// after the outermost line along which some of the paper still shows (a tenth of the line as
/// light as the plain paper 5 to 8 mm in, within [`MIN_PAPER_STEP`]: a turn found a little off
/// moves the paper's end along the line). Such an end keeps only [`END_MARGIN`] instead of the
/// usual margin, so no grey bar stays under the page. An end that is not darker than the paper
/// (the glow in front of the leading edge) stays as it is.
fn paper_ends(e: Edges, gray: &GrayImage) -> Edges {
    let full = (gray.width() as f32, gray.height() as f32);
    let steps = (2.0 * MAX_TIGHTEN * full.0).ceil() as i32;
    let m = STRAIGHT_MARGIN * full.0;
    let mut out = e;
    let mut ends = [None, None];
    for (k, (pos, dir)) in [(e.v0, 1.0f32), (e.v1, -1.0)].into_iter().enumerate() {
        // the plain paper a little in: the median of lines 5 to 8 mm in (print rows between
        // them change little: each line is a median across the page already)
        let (a, b) = ((0.023 * full.0) as i32, (0.036 * full.0) as i32);
        let inside: Vec<f32> = (a..=b)
            .step_by(4)
            .filter_map(|d| line_share(gray, &e, pos + dir * d as f32, 0.5))
            .collect();
        let Some(paper) = median(inside) else {
            continue;
        };
        let light =
            |v: f32| line_share(gray, &e, v, 0.9).is_none_or(|g| g >= paper - MIN_PAPER_STEP);
        if light(pos) {
            continue;
        }
        // the first line in from the end that shows paper again, kept in the cut (a line at
        // `v` covers the pixel row from `v` to `v + 1`)
        if let Some(d) = (1..=steps).find(|&d| light(pos + dir * d as f32)) {
            ends[k] = Some(pos + dir * d as f32 + (1.0 - dir) / 2.0);
        }
    }
    // the margin `paper_cut` adds to a sheet shorter than the scan: such an end keeps only
    // `END_MARGIN` of it
    let snapped = ends.iter().flatten().count() as f32;
    let keep = END_MARGIN * full.0;
    let h = ends[1].unwrap_or(e.v1) - ends[0].unwrap_or(e.v0);
    let take = if h - snapped * (m - keep) < 0.97 * full.1 {
        m - keep
    } else {
        0.0
    };
    if let Some(v) = ends[0] {
        out.v0 = v + take;
    }
    if let Some(v) = ends[1] {
        out.v1 = v - take;
    }
    out
}

/// The grey of a line across the paper of `e` at `v`, at full resolution: the value that the
/// share `q` of its points (from 2 % to 98 % of the width) are darker than. `None` when the
/// line lies mostly off the scan.
fn line_share(gray: &GrayImage, e: &Edges, v: f32, q: f32) -> Option<f32> {
    let full = (gray.width() as f32, gray.height() as f32);
    let (s, c) = e.angle.to_radians().sin_cos();
    let mut g = Vec::new();
    for k in 0..128 {
        let u = e.u0 + (e.u1 - e.u0) * (0.02 + 0.96 * k as f32 / 127.0);
        let x = full.0 / 2.0 + u * c - v * s;
        let y = full.1 / 2.0 + u * s + v * c;
        if x >= 0.0 && y >= 0.0 && x < full.0 && y < full.1 {
            g.push(f32::from(gray.get_pixel(x as u32, y as u32)[0]));
        }
    }
    if g.len() < 32 {
        return None;
    }
    g.sort_by(f32::total_cmp);
    Some(g[((g.len() - 1) as f32 * q).round() as usize])
}

/// Where the scan's left (or right) border lies across the paper of `e` (its `u`), at the end
/// of the paper where it lies furthest out: an edge there holds every scanned pixel on that
/// side. With `outer` false, where it lies furthest in.
fn border_at(e: &Edges, full: (f32, f32), left: bool, outer: bool) -> f32 {
    let (s, c) = e.angle.to_radians().sin_cos();
    let x = if left { -full.0 / 2.0 } else { full.0 / 2.0 };
    // a point on the border at `v` along the paper lies at u = (x + v s) / c
    let [a, b] = [e.v0, e.v1].map(|v| (x + v * s) / c);
    if left == outer { a.min(b) } else { a.max(b) }
}

/// The paper and the feeder beside the left (or right) side line of `e` when it is a clear
/// paper edge: the paper at least [`MIN_PAPER_STEP`] lighter than the feeder beyond it, a long
/// straight line (see [`long_side`]).
fn clear_side(
    e: &Edges,
    pts: &[(f32, f32)],
    small: &Small,
    full: (f32, f32),
    left: bool,
) -> Option<(f32, f32)> {
    let (pos, inward) = if left { (e.u0, 1.0) } else { (e.u1, -1.0) };
    let (Some(paper), Some(feeder)) = side_band_parts(e, small, full, pos, inward) else {
        return None;
    };
    (paper - feeder >= MIN_PAPER_STEP && long_side(e, pts, small.f, full, left))
        .then_some((paper, feeder))
}

/// [`clear_side`] for the line found at the bottom of `e`: the paper before it and the feeder
/// after the trailing edge, when that line runs along [`MIN_LINE`] of the width at least. The
/// paper is looked at a little further in, past the wide shadow under the trailing edge.
fn trailing_levels(
    e: &Edges,
    pts: &[(f32, f32)],
    small: &Small,
    full: (f32, f32),
) -> Option<(f32, f32)> {
    let (_, Some(feeder)) = band_parts(e, small, full, false, e.v1, -1.0) else {
        return None;
    };
    let (Some(paper), _) = band_parts(e, small, full, false, e.v1 - 6.0 * small.f, -1.0) else {
        return None;
    };
    (paper - feeder >= MIN_PAPER_STEP && edge_run(e, pts, small.f, 3) >= MIN_LINE)
        .then_some((paper, feeder))
}

/// Whether the paper of `e` runs on to the scan's left (or right) border along its length
/// `top..bottom` (`span`, along the paper), as [`against_side`] describes: the line found on
/// that side has paper beyond it and is no paper edge, and the strip [`TOUCH_STRIP`] in from
/// the border is as light as paper (`levels`: paper and feeder elsewhere) in each of
/// [`TOUCH_PIECES`] pieces along it.
fn runs_to_border(
    e: &Edges,
    small: &Small,
    full: (f32, f32),
    left: bool,
    (paper, feeder): (f32, f32),
    (top, bottom): (f32, f32),
) -> bool {
    let bin = small.f;
    // as light as paper: closer to the paper than to the feeder
    let light = (feeder + MIN_PAPER_STEP).max(paper - (paper - feeder) / 3.0);
    // the line found on this side has paper beyond it and is no paper edge
    let (pos, inward) = if left { (e.u0, 1.0) } else { (e.u1, -1.0) };
    if let (Some(i), Some(o)) = side_band_parts(e, small, full, pos, inward)
        && (o < light || i - o >= MIN_ENDS_STEP || grey_side(e, small, full, pos, inward))
    {
        return false;
    }
    // the paper's length in the scan's rows at this border
    let (s, c) = e.angle.to_radians().sin_cos();
    let x = if left { -full.0 / 2.0 } else { full.0 / 2.0 };
    let row = |v: f32| ((full.1 / 2.0 + (v + x * s) / c) / bin).clamp(0.0, (small.h - 1) as f32);
    let (r0, r1) = (row(top), row(bottom));
    let trim = 0.03 * (r1 - r0);
    let (r0, r1) = (r0 + trim, r1 - trim);
    if r1 - r0 < MIN_PAPER * full.0 / bin {
        return false;
    }
    // the strip's columns in the small image
    let (a, b) = (
        (TOUCH_STRIP.0 * full.0 / bin).floor() as usize,
        (TOUCH_STRIP.1 * full.0 / bin).ceil() as usize,
    );
    let cols: Vec<usize> = (a..b.max(a + 1))
        .map(|k| if left { k } else { small.w - 1 - k })
        .collect();
    (0..TOUCH_PIECES).all(|k| {
        let lo = r0 + (r1 - r0) * k as f32 / TOUCH_PIECES as f32;
        let hi = r0 + (r1 - r0) * (k + 1) as f32 / TOUCH_PIECES as f32;
        let mut g = Vec::new();
        for r in lo.round() as usize..hi.round() as usize {
            for &col in &cols {
                g.push(small.px[r * small.w + col]);
            }
        }
        median(g).is_some_and(|m| m >= light)
    })
}

/// Moves each edge outwards while the strip just beyond it is still paper: lighter than the
/// feeder. A white card's border on the light feeder can be too faint to count as an edge; then
/// the outermost line found is print close to the border (a text line), and cutting there would
/// cut into the paper. A shadow under the paper is darker than the feeder and stops nothing.
/// The ends in `settled` (top, bottom) are already known from the side lines and stay.
/// Around paper darker than the feeder (see [`darker_sheet`]) what is lighter than the feeder is
/// the glow or the feeder itself: there an edge moves by [`MAX_WIDEN_DARKER`] at most.
fn widen(e: Edges, small: &Small, full: (f32, f32), settled: [bool; 2]) -> Edges {
    let bin = small.f;
    let sc = e.angle.to_radians().sin_cos();
    let Some(feeder) = feeder_level(&e, small, full) else {
        return e;
    };
    let most = if darker_sheet(&e, small, full) {
        MAX_WIDEN_DARKER * full.0
    } else {
        f32::INFINITY
    };
    // median grey of a strip parallel to an edge (its middle 80 %); `None` when mostly off the scan
    let strip = |across: bool, pos: f32, lo: f32, hi: f32| {
        let mut g = Vec::new();
        for k in 0..32 {
            let t = lo + (hi - lo) * (0.1 + 0.8 * k as f32 / 31.0);
            let (u, v) = if across { (pos, t) } else { (t, pos) };
            if let Some(px) = small.at(full, u, v, sc) {
                g.push(px);
            }
        }
        if g.len() < 16 { None } else { median(g) }
    };
    // the feeder gets lighter towards one side: what is no lighter than the scan's first and last
    // rows are in the same columns is feeder, not paper
    let shaded = shading(&e, small, full);
    let bare = |pos: f32, lo: f32, hi: f32, g: f32| {
        let Some(shaded) = &shaded else { return false };
        let there = (0..32).filter_map(|k| {
            let v = lo + (hi - lo) * (0.1 + 0.8 * k as f32 / 31.0);
            let x = pos * sc.1 - v * sc.0 + full.0 / 2.0;
            shaded.get((x / bin) as usize).copied()
        });
        median(there.collect()).is_some_and(|f| g < f + MIN_PAPER_STEP)
    };
    // how far (full pixels) the paper continues beyond `pos` in direction `dir`
    let reach = |across: bool, pos: f32, dir: f32, lo: f32, hi: f32, side: f32| {
        let steps = ((MAX_WIDEN * side).min(most) / bin).ceil() as i32;
        let mut moved = 0.0;
        for k in 1..=steps {
            let p = pos + dir * k as f32 * bin;
            match strip(across, p, lo, hi) {
                Some(g) if g >= feeder + MIN_PAPER_STEP && !(across && bare(p, lo, hi, g)) => {
                    moved = k as f32 * bin;
                }
                _ => break,
            }
        }
        moved
    };
    let (w, h) = (e.u1 - e.u0, e.v1 - e.v0);
    let mut out = e;
    out.u0 -= reach(true, e.u0, -1.0, e.v0, e.v1, w);
    out.u1 += reach(true, e.u1, 1.0, e.v0, e.v1, w);
    if !e.sides_only && !settled[0] {
        out.v0 -= reach(false, e.v0, -1.0, e.u0, e.u1, h);
    }
    if !e.sides_only && !settled[1] {
        out.v1 += reach(false, e.v1, 1.0, e.u0, e.u1, h);
    }
    out
}

/// Whether `e` is a sheet darker than the feeder: the glow lies in front of it, both its sides
/// are the shadow lines of such paper (see [`dark_grey_side`]), and next to both the paper is
/// darker than the feeder beyond.
fn darker_sheet(e: &Edges, small: &Small, full: (f32, f32)) -> bool {
    glow(e, small, full)
        && [(e.u0, 1.0), (e.u1, -1.0)]
            .into_iter()
            .all(|(pos, inward)| {
                dark_grey_side(e, small, full, pos, inward)
                    && matches!(side_band(e, small, full, pos, inward),
                    Some((i, o)) if o - i >= MIN_PAPER_STEP)
            })
}

/// The feeder's grey in each column of the small image, from the scan's first and last rows (the
/// darker of the two). `None` when those may show the paper of `e` or something as light: when
/// they are not clearly darker than it is.
fn shading(e: &Edges, small: &Small, full: (f32, f32)) -> Option<Vec<f32>> {
    const ROWS: usize = 2;
    if small.h < 8 * ROWS {
        return None;
    }
    let mean = |rows: std::ops::Range<usize>, x: usize| {
        rows.map(|y| small.px[y * small.w + x]).sum::<f32>() / ROWS as f32
    };
    let columns: Vec<f32> = (0..small.w)
        .map(|x| mean(0..ROWS, x).min(mean(small.h - ROWS..small.h, x)))
        .collect();
    let sc = e.angle.to_radians().sin_cos();
    let mut inside = Vec::new();
    for k in 0..40 * 40 {
        let (i, j) = ((k % 40) as f32 / 39.0, (k / 40) as f32 / 39.0);
        let (u, v) = (e.u0 + (e.u1 - e.u0) * i, e.v0 + (e.v1 - e.v0) * j);
        inside.extend(small.at(full, u, v, sc));
    }
    // print only darkens it: the paper is among the lighter ones
    inside.sort_by(f32::total_cmp);
    let paper = *inside.get(inside.len() * 3 / 4)?;
    let lightest = columns.iter().copied().fold(0.0, f32::max);
    (lightest + MIN_PAPER_STEP < paper).then_some(columns)
}

/// The feeder's grey around the paper of `e`: the median of everything a little away from it.
fn feeder_level(e: &Edges, small: &Small, full: (f32, f32)) -> Option<f32> {
    let bin = small.f;
    let (s, c) = e.angle.to_radians().sin_cos();
    let mut outside = Vec::new();
    for sy in 0..small.h {
        for sx in 0..small.w {
            let x = (sx as f32 + 0.5) * bin - full.0 / 2.0;
            let y = (sy as f32 + 0.5) * bin - full.1 / 2.0;
            let (u, v) = (x * c + y * s, -x * s + y * c);
            let m = 3.0 * bin;
            if u < e.u0 - m || u > e.u1 + m || (!e.sides_only && (v < e.v0 - m || v > e.v1 + m)) {
                outside.push(small.px[sy * small.w + sx]);
            }
        }
    }
    median(outside)
}

/// What of the margins of light paper (`e`, after [`tighten`]) is proven to lie beyond the
/// paper and may be cleared: the cut keeps [`MARGIN`] (or [`STRAIGHT_MARGIN`]) of the feeder
/// beyond each edge, and under a sheet fed without the paper guides that can hold a band of the
/// dark backing and its shadow under the trailing edge, or specks of dust beside a side. Only a
/// margin with dirt (at least [`MIN_DIRT`] of its pixels [`DIRT`] darker than the `feeder`) is
/// looked at, and only what [`prove_beyond`] proves is cleared. The edges stay where they are:
/// the cut is never moved onto the paper.
fn clear_margins(e: &Edges, gray: &GrayImage, feeder: f32) -> [Option<Beyond>; 4] {
    let w = gray.width() as f32;
    let m = w * if e.angle.abs() < STRAIGHT {
        STRAIGHT_MARGIN
    } else {
        MARGIN
    };
    let dark = feeder - DIRT;
    // pixels at 300 dpi (a scan 2608 px wide), as many in a scan of another resolution
    let need = (MIN_DIRT * (w / 2608.0).powi(2)).round().max(2.0) as usize;
    let mut out: [Option<Beyond>; 4] = Default::default();
    for (k, (side, pos, inward)) in sides(e).into_iter().enumerate() {
        let mut dirt = 0;
        for d in 0..m.ceil() as i32 {
            dirt += edge_line(gray, e, side, pos - inward * (d as f32 + 0.5), 1.0)
                .iter()
                .filter(|&&g| g < dark)
                .count();
        }
        // a shadow line slanted against the edge found lies partly inside it: no dirt beyond
        // the edge tells of it
        out[k] = prove_beyond(gray, e, k, feeder, dirt < need);
    }
    out
}

/// What of the scan beyond one edge of the paper is proven to lie beyond the paper: per point
/// along the edge (1 px apart), the innermost pixel of its shadow line, in the frame of the
/// edges found (`u` across, `v` along the feed, from the scan's centre).
#[derive(Debug, Clone, PartialEq)]
struct Beyond {
    /// The turn of that frame.
    angle: f32,
    /// The edge runs along the paper's length (left, right); else across it (top, bottom).
    side: bool,
    /// Outwards along the edge's normal: +1 or -1.
    out: f32,
    /// Where along the edge `inner[0]` lies.
    t0: f32,
    /// The innermost pixel of the shadow line at each point (on the normal); NaN where it was
    /// not found.
    inner: Vec<f32>,
    /// Where a mark printed at the paper's edge merges with the line (see [`edge_marks`]), and
    /// 2 mm on either side: there [`KEEP_BY_LINE`] stays, elsewhere the line is cleared up to
    /// its innermost pixel.
    keep: Vec<bool>,
    /// The line fitted through them: `inner ~ fit.0 + fit.1 * t`.
    fit: (f32, f32),
    /// Where the paper's edge waves in from the fitted line and the shadow line with it (see
    /// [`gentle_dips`]): there the line is cleared up to its own innermost pixel.
    dips: Vec<bool>,
    /// Beside a side, the points where something darker than the soft shadow (see
    /// [`SOFT_SHADOW`]) touches the line from the paper: print that runs on past it where the
    /// paper bulges. What is that dark stays there; dust lies apart from the paper.
    marks: Vec<bool>,
}

impl Beyond {
    /// Whether the point `u`, `v` lies beyond the shadow line: from the fitted line (the
    /// paper's straight end, proven along most of the edge) or, where the line was found
    /// further out, from its innermost pixel there. Next to a mark printed at the paper's edge
    /// (see [`edge_marks`]) and along the edge outside the points looked at (the last 0.5 mm
    /// at each end) [`KEEP_BY_LINE`] of it stays.
    fn holds(&self, u: f32, v: f32) -> bool {
        let (t, n) = if self.side { (v, u) } else { (u, v) };
        let fit = self.fit.0 + self.fit.1 * t;
        let k = (t - self.t0).round();
        let (inner, past) = if k >= 0.0 && (k as usize) < self.inner.len() {
            let b = self.inner[k as usize];
            if self.dips[k as usize] {
                (b, 0.0)
            } else if self.keep[k as usize] {
                (
                    if (b - fit) * self.out > 0.0 { b } else { fit },
                    KEEP_BY_LINE,
                )
            } else if !b.is_nan() && (b - fit) * self.out > 0.0 {
                (b, 0.0)
            } else {
                (fit, 0.0)
            }
        } else {
            // the paper reaches as far out here as at the nearest point, if that is further
            let last = self.inner.len().saturating_sub(1);
            let i = if k < 0.0 { 0 } else { last };
            let there = self.fit.0 + self.fit.1 * (self.t0 + i as f32);
            let further = self.inner.get(i).map_or(0.0, |b| (b - there) * self.out);
            (fit + further.max(0.0) * self.out, KEEP_BY_LINE)
        };
        (n - inner) * self.out >= past - 0.25
    }

    /// Whether print touches the line at the point `u`, `v` (see [`Beyond::marks`]).
    fn marked(&self, u: f32, v: f32) -> bool {
        let k = (if self.side { v } else { u } - self.t0).round();
        k >= 0.0 && self.marks.get(k as usize).is_some_and(|&m| m)
    }

    /// Whether the point `u`, `v` lies at least `d` px beyond the fitted line.
    fn past_fit(&self, u: f32, v: f32, d: f32) -> bool {
        let (t, n) = if self.side { (v, u) } else { (u, v) };
        (n - self.fit.0 - self.fit.1 * t) * self.out >= d
    }
}

/// What of the paper of `e` and its margins is proven to lie beyond the paper (see [`Beyond`]).
#[derive(Debug, Clone, Default, PartialEq)]
struct Clear {
    /// The centre of the edges, from which the cut is measured.
    centre: (f32, f32),
    /// Left, right, top, bottom.
    beyond: [Option<Beyond>; 4],
    /// A sheet of light paper found in grey, whose edges may be cut inside it (see [`trims`]).
    sheet: Option<Sheet>,
}

/// A sheet of light paper found in grey (see [`trims`]).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Sheet {
    /// Its edges, after [`tighten`].
    e: Edges,
    /// The scanner's glow lies before its top, its bottom (see [`glow_ends`]).
    lit: [bool; 2],
    /// The feeder's grey around it.
    feeder: f32,
}

/// Where each edge of `sheet` (left, right, top, bottom; in the frame of its edges) is cut
/// inside the paper, up to [`TRIM`] (less where print comes closer), or `None` where it keeps
/// its margin. Only for a sheet of at least
/// [`TRIM_MIN_SIDES`] (no card, photo or receipt: their print or picture runs to the edge) on
/// neutral paper (no coloured paper or photo), and per edge only where the strip from the
/// paper's edge to the cut and [`TRIM_SAFETY`] past it, all along the edge, holds nothing
/// darker than the paper by [`PRINT_STEP`] or coloured (see [`trim_edge`]).
fn trims(rgb: &RgbImage, gray: &GrayImage, sheet: &Sheet) -> [Option<f32>; 4] {
    let e = &sheet.e;
    let mm = gray.width() as f32 / 221.0;
    let (a, b) = (e.u1 - e.u0, e.v1 - e.v0);
    if a.min(b) < TRIM_MIN_SIDES.0 * mm || a.max(b) < TRIM_MIN_SIDES.1 * mm {
        return [None; 4];
    }
    let begins: [Option<Begins>; 4] = std::array::from_fn(|k| paper_begins(rgb, gray, sheet, k));
    std::array::from_fn(|k| {
        let own = begins[k].as_ref()?;
        // how far in from each end of this edge the paper begins (the perpendicular edges'
        // lines at this edge's corners; a side shadow reaches that far into its points)
        let (side, pos, _) = sides(e)[k];
        let ends = if side { [2, 3] } else { [0, 1] };
        let corner = ends.map(|j| begins[j].as_ref().map_or(0.0, |b| b.depth(pos)));
        trim_edge(rgb, gray, sheet, k, own, corner)
    })
}

/// Where the paper begins along edge `k` of a sheet (see [`paper_begins`]).
struct Begins {
    /// The plain paper's grey 5 to 8 mm in.
    paper: f32,
    /// Where it begins at each point (1 px apart from `t0`, the edge's length but 0.5 mm at
    /// each end), as a depth in from the edge; `None` where no shadow was found.
    at: Vec<Option<f32>>,
    /// Where the shadow line found at each point starts (as a depth: negative, out).
    from: Vec<Option<f32>>,
    /// The innermost black pixel of that line at each point (as a depth), if it has one.
    core: Vec<Option<f32>>,
    t0: f32,
    /// The line through them: depth = `line.0 + line.1 * t` (no shadow: the edge itself).
    line: (f32, f32),
}

impl Begins {
    /// Where the paper begins at `t` along the edge (at least at the edge itself).
    fn depth(&self, t: f32) -> f32 {
        (self.line.0 + self.line.1 * t).max(0.0)
    }
}

/// Whether a bar is printed along the paper's end, touching the shadow under it: at
/// [`MIN_BAR`] or more of `points` (where along the edge, and where across it the dark run
/// under the paper starts, 1 px apart) the grey going out (`out`) from there shows the bar's
/// even level and then the shadow's (see [`BAR_STEP`]); `w` is the scan's width. A bar as dark as the shadow, or thinner
/// than 3 px (0.25 mm), is not told from it.
fn printed_bar(
    points: impl Iterator<Item = (f32, Option<f32>)>,
    grey: impl Fn(f32, f32) -> Option<f32>,
    out: f32,
    paper: f32,
    w: f32,
) -> bool {
    // the look is the same at every resolution: in px at 300 dpi (a scan 2608 px wide), from
    // 4 px inside the start to twice the band's width out
    let scale = w / 2608.0;
    let reach = (2.0 * MAX_BAND * 2608.0).ceil() as i32;
    let (mut seen, mut bars) = (0, 0);
    for (t, from) in points.step_by(4) {
        seen += 1;
        let Some(from) = from else { continue };
        // the mean of 5 px along the edge (the JPEG's noise)
        let g: Vec<f32> = (-4..=reach)
            .map_while(|d| {
                let n = from + out * d as f32 * scale;
                let row: Vec<f32> = (-2..=2).filter_map(|k| grey(t + k as f32, n)).collect();
                (row.len() == 5).then(|| row.iter().sum::<f32>() / 5.0)
            })
            .collect();
        bars += usize::from(two_levels(&g, paper));
    }
    bars > 0 && bars as f32 >= MIN_BAR * seen as f32
}

/// Whether `g` (from the `paper` outwards) steps from one even level to another: 3 px within
/// [`EVEN`] darker than the paper by [`PRINT_STEP`] (the bar), at most 3 px between, then 3 px
/// within [`EVEN`] again, [`BLACK_LINE`] darker than the paper (the shadow's core), [`BAR_STEP`]
/// apart. A ramp of any slope does not: even over 3 px, it is too flat for the step.
fn two_levels(g: &[f32], paper: f32) -> bool {
    let print = paper - PRINT_STEP;
    let even = |i: usize, below: f32| {
        g.get(i..i + 3).is_some_and(|three| {
            let lo = three.iter().copied().fold(f32::INFINITY, f32::min);
            let hi = three.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            hi < below && hi - lo <= EVEN
        })
    };
    (0..g.len()).filter(|&i| even(i, print)).any(|i| {
        (i + 3..=i + 6)
            .take_while(|&j| {
                g.get(i + 3..j)
                    .is_some_and(|b| b.iter().all(|&v| v < print))
            })
            .any(|j| even(j, paper - BLACK_LINE) && (g[j] - g[i + 2]).abs() >= BAR_STEP)
    })
}

/// Which points along an edge (1 px apart) show a mark printed at the paper's edge, merged
/// with the shadow: along `long` points or more in a row, the innermost black pixel of the
/// shadow (`cores`, as a depth in from the edge) lies 1.5 px or more deeper than the straight
/// line through all of them. Only the points `ok` count.
fn edge_marks(cores: &[Option<f32>], ok: impl Fn(usize) -> bool, long: usize) -> Vec<bool> {
    let pts: Vec<(f32, f32)> = cores
        .iter()
        .enumerate()
        .filter(|&(i, _)| ok(i))
        .filter_map(|(i, c)| Some((i as f32, (*c)?)))
        .collect();
    let mut marked = vec![false; cores.len()];
    let Some(trend) = fit_line(&pts) else {
        return marked;
    };
    let mut run = 0;
    for i in 0..cores.len() {
        let deeper = cores[i].is_some_and(|c| c >= trend.0 + trend.1 * i as f32 + 1.5);
        run = if deeper && ok(i) { run + 1 } else { 0 };
        if run >= long {
            marked[i + 1 - run..=i].fill(true);
        }
    }
    marked
}

/// How far around a point its neighbours are looked at in [`gentle_dips`].
const DIP_NEAR: usize = 8;

/// Whether nearly every point of a shadow line within [`DIP_NEAR`] of point `i` is found and at
/// most 2 px further in or out than it.
fn gentle(inner: &[f32], i: usize) -> bool {
    let near = &inner[i.saturating_sub(DIP_NEAR)..(i + DIP_NEAR + 1).min(inner.len())];
    let missing = near.iter().filter(|b| b.is_nan()).count();
    !inner[i].is_nan()
        && missing <= 2
        && near
            .iter()
            .all(|b| b.is_nan() || (b - inner[i]).abs() <= 2.0)
}

/// Which points of a shadow line (`inner`, 1 px apart, NaN where not found) follow a paper edge
/// that waves in from the straight line `line` (outwards is `out`). A wave is [`gentle`] from
/// where the edge leaves the straight line to where it is back on it. Print that touches the shadow
/// begins or ends with a step; then the whole piece does not count.
fn gentle_dips(inner: &[f32], line: (f32, f32), t0: f32, out: f32) -> Vec<bool> {
    let n = inner.len();
    let further_in = |i: usize| (line.0 + line.1 * (t0 + i as f32) - inner[i]) * out > 0.0;
    let mut dips = vec![false; n];
    let mut i = 0;
    while i < n {
        // a missing point belongs to the piece around it
        let start = i;
        while i < n && (inner[i].is_nan() || further_in(i)) {
            i += 1;
        }
        if (start..i).all(|j| inner[j].is_nan() || gentle(inner, j)) {
            for j in start..i {
                dips[j] = !inner[j].is_nan();
            }
        }
        i += 1;
    }
    dips
}

/// How far in from the edge `pos` (along the paper's length at `u = pos` with `side`, else
/// across it at `v = pos`; `inward` the way in) the shadow line under it lies at `t`, when that
/// line is slanted against the edge found (a sheet whose end is not square to its sides, or
/// that turned while it was fed): the inner end of the first clearly dark run from 4 mm out
/// (no further in than 8.5 mm: print lies further in) at points 8 px apart, a straight line
/// fitted through them twice (the second time without those more than 3 px off it), at half
/// of them or more. `None` where the line runs straight with the edge (less than 6 px apart at
/// its two ends) or none is found. With `black` only the black line under a trailing edge counts
/// (see [`BLACK_STEP`]), also one that runs straight but 6 px or more off the edge found.
fn slant_shift(
    gray: &GrayImage,
    e: &Edges,
    side: bool,
    pos: f32,
    inward: f32,
    base: f32,
    black: bool,
) -> Option<(f32, f32)> {
    let full = (gray.width() as f32, gray.height() as f32);
    let w = full.0;
    let (s, c) = e.angle.to_radians().sin_cos();
    let grey = |t: f32, n: f32| {
        let (u, v) = if side { (n, t) } else { (t, n) };
        let x = full.0 / 2.0 + u * c - v * s;
        let y = full.1 / 2.0 + u * s + v * c;
        (x >= 0.0 && y >= 0.0 && x < full.0 && y < full.1)
            .then(|| f32::from(gray.get_pixel(x as u32, y as u32)[0]))
    };
    let (dark, deep) = shadow_levels(base, black);
    let (out, inn) = ((0.018 * w).ceil() as i32, (0.0385 * w).ceil() as i32);
    let (lo, hi) = if side { (e.v0, e.v1) } else { (e.u0, e.u1) };
    let mut pts = Vec::new();
    let mut total = 0;
    let mut t = lo + 0.02 * (hi - lo);
    while t < hi - 0.02 * (hi - lo) {
        total += 1;
        let mut d = -out;
        while d <= inn {
            if grey(t, pos + inward * d as f32).is_some_and(|g| g < dark) {
                let first = d;
                let mut darkest = f32::INFINITY;
                while d <= inn
                    && let Some(g) = grey(t, pos + inward * d as f32).filter(|&g| g < dark)
                {
                    darkest = darkest.min(g);
                    d += 1;
                }
                if d - first >= 3 && darkest <= deep {
                    pts.push((t, d as f32));
                    break;
                }
            }
            d += 1;
        }
        t += 8.0;
    }
    let mut line = None;
    if pts.len() * 2 >= total.max(1)
        && let Some(first) = fit_line(&pts)
    {
        let near: Vec<(f32, f32)> = pts
            .iter()
            .copied()
            .filter(|&(t, d)| (d - first.0 - first.1 * t).abs() <= 3.0)
            .collect();
        if near.len() * 2 >= total {
            line = fit_line(&near);
        }
    }
    let middle = |l: &(f32, f32)| (l.0 + l.1 * (lo + hi) / 2.0).abs();
    line.filter(|l| !black || middle(l) <= MAX_BLACK_OFF * w)
        .filter(|l| (l.1 * (hi - lo)).abs() >= 6.0 || black && middle(l) >= 6.0)
}

/// Below which grey a pixel can belong to a shadow line, and how dark the line gets at least,
/// next to paper or feeder of grey `base`; with `black` for the black line under a trailing edge.
fn shadow_levels(base: f32, black: bool) -> (f32, f32) {
    if black {
        (base - BLACK_STEP, base - BLACK_LINE)
    } else {
        (base - MIN_SHADOW, base - 2.0 * MIN_SHADOW)
    }
}

/// Where a slanted shadow line (see [`slant_shift`]) lies at `t`; 0 for none.
fn shift_at(line: Option<(f32, f32)>, t: f32) -> f32 {
    line.map_or(0.0, |l| l.0 + l.1 * t)
}

/// The straight line `y = .0 + .1 * x` through `pts` (least squares); `None` for fewer than 2.
fn fit_line(pts: &[(f32, f32)]) -> Option<(f32, f32)> {
    if pts.len() < 2 {
        return None;
    }
    let n = pts.len() as f32;
    let (sx, sy) = pts.iter().fold((0.0, 0.0), |a, p| (a.0 + p.0, a.1 + p.1));
    let (sxx, sxy) = pts
        .iter()
        .fold((0.0, 0.0), |a, p| (a.0 + p.0 * p.0, a.1 + p.0 * p.1));
    let slope = (n * sxy - sx * sy) / (n * sxx - sx * sx);
    Some(((sy - slope * sx) / n, slope))
}

/// Where the paper begins along edge `k` (see [`sides`]) of `sheet`: per point along the edge
/// (1 px apart, all of its length but 0.5 mm at each end) just inside the shadow line, the
/// clearly dark run with the darkest point up to 8 px in, ending no more than 12 px out or 16 px
/// in (the band, or the paper's own dark edge line inside a side's shadow ramp). Where the shadow is
/// found at half the points or more, a straight line fitted through them (twice, the second
/// time without the points more than 3 px off the first) is where the paper begins all along
/// the edge; at an end with the scanner's glow before it, or with too little shadow, the edge
/// itself. `None` on coloured paper (a photo, coloured paper: not cut inside).
fn paper_begins(rgb: &RgbImage, gray: &GrayImage, sheet: &Sheet, k: usize) -> Option<Begins> {
    let e = &sheet.e;
    let (side, pos, inward) = sides(e)[k];
    let full = (gray.width() as f32, gray.height() as f32);
    let w = full.0;
    let (s, c) = e.angle.to_radians().sin_cos();
    let xy = |t: f32, n: f32| {
        let (u, v) = if side { (n, t) } else { (t, n) };
        let x = full.0 / 2.0 + u * c - v * s;
        let y = full.1 / 2.0 + u * s + v * c;
        (x >= 0.0 && y >= 0.0 && x < full.0 && y < full.1).then_some((x as u32, y as u32))
    };
    let grey = |t: f32, n: f32| xy(t, n).map(|(x, y)| f32::from(gray.get_pixel(x, y)[0]));
    // the plain paper 5 to 8 mm in, and that it is neutral
    let (a, b) = ((0.023 * w) as i32, (0.036 * w) as i32);
    let (lo, hi) = if side { (e.v0, e.v1) } else { (e.u0, e.u1) };
    let mut levels = Vec::new();
    let mut chroma = Vec::new();
    for d in (a..=b).step_by(4) {
        let n = pos + inward * d as f32;
        levels.push(median(edge_line(gray, e, side, n, 4.0))?);
        let mut t = lo + 0.02 * (hi - lo);
        while t < hi - 0.02 * (hi - lo) {
            if let Some((x, y)) = xy(t, n) {
                let [r, g, b] = rgb.get_pixel(x, y).0;
                chroma.push(f32::from(r.max(g).max(b) - r.min(g).min(b)));
            }
            t += 16.0;
        }
    }
    let paper = median(levels)?;
    if median(chroma)? > NEUTRAL_CHROMA {
        return None;
    }
    let base = paper.min(sheet.feeder);
    let dark = base - MIN_SHADOW;
    let t0 = lo + 0.0023 * w;
    let t1 = hi - 0.0023 * w;
    let lit = !side && sheet.lit[k - 2];
    let slanted = slant_shift(gray, e, side, pos, inward, base, false);
    let shift = |t: f32| shift_at(slanted, t);
    let mut at: Vec<Option<f32>> = Vec::new();
    let mut from: Vec<Option<f32>> = Vec::new();
    let mut core: Vec<Option<f32>> = Vec::new();
    let mut t = t0;
    while t <= t1 {
        if lit {
            at.push(None);
            from.push(None);
            core.push(None);
            t += 1.0;
            continue;
        }
        // from 4 mm out (the whole shadow and band) to 16 px in; off the scan counts as light
        let zero = (0.018 * w).ceil() as usize;
        // (around where the shadow line lies here, where it is slanted)
        let sh = shift(t).round();
        let g: Vec<f32> = (-(zero as i32)..=16)
            .map(|d| grey(t, pos + inward * (d as f32 + sh)).unwrap_or(255.0))
            .collect();
        // the dark runs; the shadow is the one with the darkest point up to 8 px in (the band,
        // or the paper's own dark edge line inside the side's shadow ramp), together with the
        // runs right before it (a ramp broken by noise)
        let mut runs: Vec<(usize, usize, f32)> = Vec::new();
        let mut i = 0;
        while i < g.len() {
            if g[i] < dark {
                let first = i;
                while i < g.len() && g[i] < dark {
                    i += 1;
                }
                let deepest = g[first..i].iter().copied().fold(f32::INFINITY, f32::min);
                runs.push((first, i - 1, deepest));
            } else {
                i += 1;
            }
        }
        let best = runs
            .iter()
            .enumerate()
            .filter(|(_, r)| r.0 <= zero + 8)
            .min_by(|a, b| a.1.2.total_cmp(&b.1.2))
            .filter(|(_, r)| {
                // the paper's texture alone does not reach that deep
                r.1 + 12 >= zero && r.1 <= zero + 16 && r.2 <= base - 2.0 * MIN_SHADOW
            })
            .map(|(k, r)| {
                let mut first = r.0;
                for q in runs[..k].iter().rev() {
                    if q.1 + 3 >= first {
                        first = q.0;
                    }
                }
                (first, r.1)
            });
        at.push(best.map(|(_, last)| last as f32 + 1.0 - zero as f32 + sh));
        from.push(best.map(|(first, _)| first as f32 - zero as f32 + sh));
        core.push(best.and_then(|(first, last)| {
            let black = paper - 3.0 * PRINT_STEP;
            (first..=last)
                .rev()
                .find(|&i| g[i] < black)
                .map(|i| i as f32 - zero as f32 + sh)
        }));
        t += 1.0;
    }
    let total = at.len();
    if total < 32 {
        return None;
    }
    let found: Vec<(f32, f32)> = at
        .iter()
        .enumerate()
        .filter_map(|(i, b)| b.map(|b| (t0 + i as f32, b)))
        .collect();
    let fit = |pts: &[(f32, f32)]| {
        let n = pts.len() as f32;
        let (st, sb) = pts.iter().fold((0.0, 0.0), |a, p| (a.0 + p.0, a.1 + p.1));
        let (stt, stb) = pts
            .iter()
            .fold((0.0, 0.0), |a, p| (a.0 + p.0 * p.0, a.1 + p.0 * p.1));
        let slope = (n * stb - st * sb) / (n * stt - st * st);
        ((sb - slope * st) / n, slope)
    };
    let line = if !lit && found.len() * 2 >= total {
        let first = fit(&found);
        let near: Vec<(f32, f32)> = found
            .iter()
            .copied()
            .filter(|&(t, b)| (b - first.0 - first.1 * t).abs() <= 3.0)
            .collect();
        if near.len() * 2 < total {
            return None;
        }
        fit(&near)
    } else {
        (0.0, 0.0)
    };
    Some(Begins {
        paper,
        at,
        from,
        core,
        t0,
        line,
    })
}

/// [`trims`] for edge `k` (see [`sides`]) with where the paper begins along it (`own`, see
/// [`paper_begins`]) and in from each of its ends (`corner`: the shadow of a side reaches that
/// far into the points next to that side; those are looked at from 0.7 mm past it, where the
/// two shadows of the corner have ended). The cut lies
/// [`TRIM`] inside where the paper begins furthest in; that is at most [`MAX_SLANT`] further in
/// than where it begins furthest out (a turn a little off). It keeps [`TRIM_SAFETY`] from the
/// first print (anything darker than the paper by [`PRINT_STEP`] or coloured) found from 3 px
/// past where the paper begins; black that reaches past the line at a point, or a black core
/// of the shadow 1.5 px deeper than the straight line through it along 1 mm or more (a mark
/// printed at the paper's edge, merged with the shadow) is print right at the line. A bar printed
/// along the whole end (see [`printed_bar`]) stays with a margin. Where the cut cannot
/// reach onto the paper all along the edge: `None`.
fn trim_edge(
    rgb: &RgbImage,
    gray: &GrayImage,
    sheet: &Sheet,
    k: usize,
    own: &Begins,
    corner: [f32; 2],
) -> Option<f32> {
    let e = &sheet.e;
    let (side, pos, inward) = sides(e)[k];
    let full = (gray.width() as f32, gray.height() as f32);
    let w = full.0;
    let (s, c) = e.angle.to_radians().sin_cos();
    let xy = |t: f32, n: f32| {
        let (u, v) = if side { (n, t) } else { (t, n) };
        let x = full.0 / 2.0 + u * c - v * s;
        let y = full.1 / 2.0 + u * s + v * c;
        (x >= 0.0 && y >= 0.0 && x < full.0 && y < full.1).then_some((x as u32, y as u32))
    };
    let (lo, hi) = if side { (e.v0, e.v1) } else { (e.u0, e.u1) };
    let safety = TRIM_SAFETY * w;
    let t1 = own.t0 + own.at.len() as f32 - 1.0;
    let (d0, d1) = (own.depth(own.t0), own.depth(t1));
    let margin = w * if e.angle.abs() < STRAIGHT {
        STRAIGHT_MARGIN
    } else {
        MARGIN
    };
    // a bar printed along the whole end, merged with the shadow under it (a side's shadow is a
    // long soft ramp): the end keeps its margin, measured from where it lies furthest out when
    // it is slanted against the edge found (the bar itself up to the 16 px looked at)
    let run = own.at.iter().enumerate();
    if !side
        && printed_bar(
            run.map(|(i, b)| (own.t0 + i as f32, b.map(|b| pos + inward * b))),
            |t, n| xy(t, n).map(|(x, y)| f32::from(gray.get_pixel(x, y)[0])),
            -inward,
            own.paper,
            w,
        )
    {
        let [a, b] = [own.t0, t1].map(|t| own.line.0 + own.line.1 * t);
        return ((a - b).abs() >= 6.0).then(|| pos + inward * (a.min(b).min(0.0) - 16.0 - margin));
    }
    if (d0 - d1).abs() > MAX_SLANT * w {
        return None;
    }
    // the paper begins at most this deep all along the edge; with what goes where it begins
    // furthest out, at most `MAX_SLANT` of blank paper goes
    let edge = d0.max(d1);
    let trim = (TRIM * w).min(MAX_SLANT * w - (d0 - d1).abs());
    // the first print from where the cut with its margin would begin: the cut keeps `safety`
    // from it. Only the shadow line found at a point (and 3 px past it, the JPEG's blur) is
    // passed over; anything dark further out (a mark printed at the paper's edge that the edge
    // found lies inside of, dust) counts too.
    let mut first = edge + trim + safety;
    // next to a side: past where the paper begins there, and its corner (the shadows of both
    // edges meet there; 0.7 mm)
    let clear = 0.003 * w;
    let away = |t: f32| t >= lo + corner[0] + clear && t <= hi - corner[1] - clear;
    // a mark printed at the paper's edge, merged with the shadow (see [`edge_marks`])
    let marked = edge_marks(
        &own.core,
        |i| away(own.t0 + i as f32),
        (0.0045 * w).ceil() as usize,
    );
    for (i, b) in own.at.iter().enumerate() {
        let t = own.t0 + i as f32;
        if !away(t) {
            continue;
        }
        if marked[i] {
            first = first.min(own.depth(t));
        }
        // black reaching further in than the line here: a mark printed at the paper's edge,
        // touching the shadow (an uneven band's soft edge is far lighter): print at the line
        if let Some(b) = b.filter(|&b| b > own.depth(t) + 1.5) {
            let black = (own.depth(t).ceil() as i32..=b.ceil() as i32).any(|d| {
                xy(t, pos + inward * d as f32).is_some_and(|(x, y)| {
                    f32::from(gray.get_pixel(x, y)[0]) < own.paper - 3.0 * PRINT_STEP
                })
            });
            if black {
                first = first.min(own.depth(t));
            }
        }
        let past = own.depth(t) + 3.0;
        let shadow = own.from[i].unwrap_or(0.0);
        for d in -(margin.ceil() as i32)..=first.ceil() as i32 {
            if (shadow..past).contains(&(d as f32)) {
                continue;
            }
            // beyond the shadow line only black counts: the feeder, its glow and the shadow
            // ramps are lighter, a mark printed at the edge is not
            let step = if (d as f32) < shadow {
                3.0 * PRINT_STEP
            } else {
                PRINT_STEP
            };
            // what of the paper lies off the scan was not scanned: nothing of it is lost
            let Some((x, y)) = xy(t, pos + inward * d as f32) else {
                continue;
            };
            let [r, g, b] = rgb.get_pixel(x, y).0;
            let chroma = f32::from(r.max(g).max(b) - r.min(g).min(b));
            if f32::from(gray.get_pixel(x, y)[0]) < own.paper - step || chroma > PRINT_CHROMA {
                first = first.min(d as f32);
                break;
            }
        }
    }
    // at least onto the paper everywhere, at most `trim` into it
    let cut = (edge + trim).min(first - safety);
    (cut >= edge).then_some(pos + inward * cut)
}

/// Proves where the scan beyond edge `k` of `e` (see [`sides`]; `e` after [`tighten`], whose
/// edge lies on the shadow line) lies beyond the paper. Per point along the edge, from the
/// plain feeder [`MAX_BAND`] and 1 mm out inwards: of the runs of dark pixels (darker than the
/// paper and the feeder by [`MIN_SHADOW`]) the innermost one that starts no more than 8 px
/// inside the edge is the shadow line; 4 light pixels (the paper) follow it, it is no longer
/// than [`MAX_BAND`], somewhere twice that dark, and its dark core lies no more than 8 px
/// inside the edge. Its innermost pixel is where the paper begins. Along at least
/// [`MIN_PROVEN`] of the edge such points must lie on one straight line (3 px at most off it),
/// or nothing is proven. Print touching the shadow, a line that does not run all along, paper
/// as dark as the line: not proven, the pixels stay.
///
/// Under the trailing edge, where that proves nothing, once more with only the black line (see
/// [`BLACK_STEP`]), on a sheet of at least [`TRIM_MIN_SIDES`] (cards have bars printed there).
fn prove_beyond(
    gray: &GrayImage,
    e: &Edges,
    k: usize,
    feeder: f32,
    only_slanted: bool,
) -> Option<Beyond> {
    let mm = gray.width() as f32 / 221.0;
    let (a, b) = (e.u1 - e.u0, e.v1 - e.v0);
    let large = a.min(b) >= TRIM_MIN_SIDES.0 * mm && a.max(b) >= TRIM_MIN_SIDES.1 * mm;
    prove_line(gray, e, k, feeder, only_slanted, false).or_else(|| {
        (k == 3 && large)
            .then(|| prove_line(gray, e, k, feeder, only_slanted, true))
            .flatten()
    })
}

/// One look of [`prove_beyond`], with `black` only for the black line under a trailing edge.
fn prove_line(
    gray: &GrayImage,
    e: &Edges,
    k: usize,
    feeder: f32,
    only_slanted: bool,
    black: bool,
) -> Option<Beyond> {
    let (side, pos, inward) = sides(e)[k];
    let out = -inward;
    let full = (gray.width() as f32, gray.height() as f32);
    let w = full.0;
    let (s, c) = e.angle.to_radians().sin_cos();
    let px = |t: f32, n: f32| {
        let (u, v) = if side { (n, t) } else { (t, n) };
        let x = full.0 / 2.0 + u * c - v * s;
        let y = full.1 / 2.0 + u * s + v * c;
        (x >= 0.0 && y >= 0.0 && x < full.0 && y < full.1)
            .then(|| f32::from(gray.get_pixel(x as u32, y as u32)[0]))
    };
    // the plain paper 5 to 8 mm in
    let (a, b) = ((0.023 * w) as i32, (0.036 * w) as i32);
    let inside: Vec<f32> = (a..=b)
        .step_by(4)
        .filter_map(|d| median(edge_line(gray, e, side, pos + inward * d as f32, 4.0)))
        .collect();
    let paper = median(inside)?;
    let base = paper.min(feeder);
    let (dark, deep) = shadow_levels(base, black);
    let band = MAX_BAND * w;
    // from the far end (as a step count from there) in to a band's width past the edge (a soft
    // shadow from the paper down to the backing lies partly inside the edge found)
    let far = band + STRAIGHT_MARGIN * w;
    let steps = (far + band).ceil() as usize + 4;
    let edge = far.round() as usize;
    // around where the shadow line lies at each point, where it is slanted
    let slanted = slant_shift(gray, e, side, pos, inward, base, black);
    if only_slanted && slanted.is_none() {
        return None;
    }
    let shift = |t: f32| shift_at(slanted, t);
    let at = |t: f32, d: usize| px(t, pos + out * (far - d as f32 - shift(t).round()));
    let (lo, hi) = if side { (e.v0, e.v1) } else { (e.u0, e.u1) };
    let (t0, t1) = (lo + 0.0023 * w, hi - 0.0023 * w);
    let mut inner = Vec::new();
    let mut cores: Vec<Option<f32>> = Vec::new();
    let mut t = t0;
    while t <= t1 {
        let point = || {
            // beside a sheet turned close to the scan's border, what lies off the scan counts
            // as light: the shadow line itself is on it or is not found
            let off = side.then_some(255.0);
            let g: Vec<f32> = (0..=steps)
                .map(|d| at(t, d).or(off))
                .collect::<Option<_>>()?;
            if g[0] < dark {
                return None;
            }
            // the dark runs from the feeder in; the shadow line is the innermost one that starts
            // no more than 8 px inside the edge (dust lies further out, print further in), with
            // 4 light pixels of the paper right after it
            let mut runs = Vec::new();
            let mut d = 0;
            while d <= steps {
                if g[d] < dark {
                    let first = d;
                    while d <= steps && g[d] < dark {
                        d += 1;
                    }
                    runs.push((first, d - 1));
                } else {
                    d += 1;
                }
            }
            let &(first, last) = runs.iter().rev().find(|(f, _)| *f <= edge + 8)?;
            if last + 4 > steps || g[last + 1..=last + 4].iter().any(|&v| v < dark) {
                return None;
            }
            let run = &g[first..=last];
            let darkest = run.iter().copied().fold(f32::INFINITY, f32::min);
            if run.len() as f32 > band || darkest > deep {
                return None;
            }
            if black && run.iter().filter(|&&v| v < deep).count() as f32 > MAX_BLACK * w {
                return None;
            }
            // its dark core lies at the edge found or beyond (at most 8 px in: a soft shadow,
            // a turn a little off); dark print right inside the edge would reach further
            let core = (darkest + base) / 2.0;
            let inmost = first + run.iter().rposition(|&v| v < core)?;
            if inmost > edge + 8 {
                return None;
            }
            Some(pos + out * (far - last as f32 - shift(t).round()))
        };
        inner.push(point().unwrap_or(f32::NAN));
        // the innermost black pixel up to 16 px in, whether the line was proven here or not
        cores.push(
            (0..=(edge + 16).min(steps))
                .rev()
                .find(|&d| at(t, d).is_some_and(|v| v < paper - 3.0 * PRINT_STEP))
                .map(|d| d as f32 - far + shift(t).round()),
        );
        t += 1.0;
    }
    let total = inner.len() as f32;
    let fit = |pts: &[f32]| {
        let (mut n, mut st, mut sb, mut stt, mut stb) = (0.0f32, 0.0, 0.0, 0.0, 0.0);
        for (k, b) in pts.iter().enumerate().filter(|(_, b)| !b.is_nan()) {
            let t = t0 + k as f32;
            n += 1.0;
            st += t;
            sb += b;
            stt += t * t;
            stb += t * b;
        }
        let slope = (n * stb - st * sb) / (n * stt - st * st);
        ((sb - slope * st) / n, slope)
    };
    let proven = |pts: &[f32]| pts.iter().filter(|b| !b.is_nan()).count() as f32;
    if total < 32.0 || proven(&inner) < MIN_PROVEN * total {
        return None;
    }
    let found = inner.clone();
    // twice: the points far off the first line out, then the line through the rest
    let mut line = fit(&inner);
    for _ in 0..2 {
        for (k, b) in inner.iter_mut().enumerate() {
            if (*b - (line.0 + line.1 * (t0 + k as f32))).abs() > 3.0 {
                *b = f32::NAN;
            }
        }
        if proven(&inner) < MIN_PROVEN * total {
            return None;
        }
        line = fit(&inner);
    }
    let dips = gentle_dips(&found, line, t0, out);
    for (i, b) in inner.iter_mut().enumerate() {
        // where the paper waves further out than the line, nothing up to there may go
        let further_out = (found[i] - line.0 - line.1 * (t0 + i as f32)) * out > 0.0;
        if dips[i] || (further_out && gentle(&found, i)) {
            *b = found[i];
        }
    }
    // a bar printed along the end is no part of the line
    let run = inner.iter().enumerate();
    if !side
        && printed_bar(
            run.map(|(i, b)| (t0 + i as f32, (!b.is_nan()).then_some(*b))),
            px,
            out,
            paper,
            w,
        )
    {
        return None;
    }
    // turned, a pixel may belong to the point beside it, and where the line was not found the
    // paper may reach as far out as at the nearest points where it was: the outermost counts
    // (measured from the line, which may be slanted)
    let off: Vec<f32> = (0..inner.len())
        .map(|i| (inner[i] - line.0 - line.1 * (t0 + i as f32)) * out)
        .collect();
    let found_at = |b: &&f32| !b.is_nan();
    let inner: Vec<f32> = (0..off.len())
        .map(|i| {
            let (before, after) = if off[i].is_nan() {
                (
                    off[..i].iter().rev().find(found_at),
                    off[i + 1..].iter().find(found_at),
                )
            } else {
                (off[..i].last(), off.get(i + 1))
            };
            // f32::max passes over NaN
            let far = [before, after].into_iter().flatten();
            let far = far.fold(off[i], |a, b| a.max(*b));
            line.0 + line.1 * (t0 + i as f32) + far * out
        })
        .collect();
    // next to a mark printed at the paper's edge (and 2 mm on either side of it) the line
    // keeps its margin
    let mut keep = edge_marks(&cores, |_| true, (0.0045 * w).ceil() as usize);
    let wide = (0.009 * w).ceil() as usize;
    let marks: Vec<usize> = (0..keep.len()).filter(|&i| keep[i]).collect();
    for i in marks {
        let (a, b) = (i.saturating_sub(wide), (i + wide).min(keep.len() - 1));
        keep[a..=b].fill(true);
    }
    // beside a side: what is darker than its shadow within 3 px in from the line is print, with
    // 3 rows on either side for the JPEG's blur
    let mut marks = vec![false; inner.len()];
    if side {
        for i in 0..marks.len() {
            let t = t0 + i as f32;
            let n = line.0 + line.1 * t;
            let dark = (0..=3).any(|d| {
                px(t, n - out * d as f32).is_some_and(|g| g < base - f32::from(SOFT_SHADOW))
            });
            if dark {
                let last = (i + 3).min(marks.len() - 1);
                marks[i.saturating_sub(3)..=last].fill(true);
            }
        }
    }
    Some(Beyond {
        angle: e.angle,
        side,
        out,
        t0,
        inner,
        keep,
        dips,
        fit: line,
        marks,
    })
}

/// The grey along a line parallel to a side of `e` (`side`: at `u = at`, else across at
/// `v = at`), at full resolution, every `step` px from 2 % to 98 % of the side's length; only
/// the points on the scan.
fn edge_line(gray: &GrayImage, e: &Edges, side: bool, at: f32, step: f32) -> Vec<f32> {
    let full = (gray.width() as f32, gray.height() as f32);
    let (s, c) = e.angle.to_radians().sin_cos();
    let (lo, hi) = if side { (e.v0, e.v1) } else { (e.u0, e.u1) };
    let (a, b) = (lo + 0.02 * (hi - lo), hi - 0.02 * (hi - lo));
    let n = ((b - a) / step).floor().max(0.0) as usize;
    let mut g = Vec::with_capacity(n + 1);
    for k in 0..=n {
        let t = a + k as f32 * step;
        let (u, v) = if side { (at, t) } else { (t, at) };
        let x = full.0 / 2.0 + u * c - v * s;
        let y = full.1 / 2.0 + u * s + v * c;
        if x >= 0.0 && y >= 0.0 && x < full.0 && y < full.1 {
            g.push(f32::from(gray.get_pixel(x as u32, y as u32)[0]));
        }
    }
    g
}

/// Moves each edge inwards onto the dark line just outside the paper, where there is one: the
/// shadow along a side or under the trailing edge, the faint border behind the glow at the
/// leading edge. The edge lines found lie on the outer side of it (the blur, and a shadow is up
/// to 2-3 mm wide); the paper starts right after its darkest point, so nothing of the paper is
/// lost there. Looks at the full-resolution scan, at most [`MAX_TIGHTEN`] inwards, and only at a
/// clear dip: darker than where the look starts and than what follows, and the paper after it
/// differs from where the look starts (a printed frame close to a faint border has paper on both
/// sides and is no dip). The ends in `keep` (top, bottom) stay.
fn tighten(e: Edges, gray: &GrayImage, keep: [bool; 2]) -> Edges {
    let full = (gray.width() as f32, gray.height() as f32);
    let line =
        |across: bool, pos: f32, lo: f32, hi: f32| full_line(gray, e.angle, across, pos, lo, hi);
    let steps = (MAX_TIGHTEN * full.0).ceil() as i32;
    // after the dip, the paper is looked at this far further in (about 1 mm)
    let past = (STRAIGHT_MARGIN * full.0).ceil();
    // how far (full pixels) the dark line lies inside `pos`, going in direction `dir`
    let dip = |across: bool, pos: f32, dir: f32, lo: f32, hi: f32| {
        let Some(start) = line(across, pos, lo, hi) else {
            return 0.0;
        };
        let (mut low, mut at) = (start, 0.0);
        for k in 1..=steps {
            let k = k as f32;
            let Some(g) = line(across, pos + dir * k, lo, hi) else {
                return 0.0;
            };
            let deep = low <= start - DIP;
            if g < low {
                (low, at) = (g, k);
            } else if deep && g >= low + DIP.max((start - low) / 8.0) {
                // out of the dip: the paper starts here. The innermost of its darkest points is
                // still the line (a shadow is darkest right at the paper).
                let paper = line(across, pos + dir * (k + past), lo, hi);
                return match paper {
                    Some(p) if p >= low + DIP && (p - start).abs() >= DIP => at,
                    _ => 0.0,
                };
            } else if !deep && g >= start + DIP {
                // lighter before any dip: the paper (or the glow) right away
                return 0.0;
            } else if g <= low + DIP {
                // still the darkest part (a flat shadow)
                at = k;
            }
        }
        0.0
    };
    let mut out = e;
    out.u0 += dip(true, e.u0, 1.0, e.v0, e.v1);
    out.u1 -= dip(true, e.u1, -1.0, e.v0, e.v1);
    if !e.sides_only && !keep[0] {
        out.v0 += dip(false, e.v0, 1.0, e.u0, e.u1);
    }
    if !e.sides_only && !keep[1] {
        out.v1 -= dip(false, e.v1, -1.0, e.u0, e.u1);
    }
    out
}

/// Whether the edges found are the paper's border and not something printed on it.
fn is_paper(e: &Edges, pts: &[(f32, f32)], small: &Small, full: (f32, f32)) -> bool {
    if !plain_surroundings(e, pts, small, full) {
        return false;
    }
    let Edges {
        u0, u1, sides_only, ..
    } = *e;
    // a paper edge separates white paper from the scanner's grey background: inside is not
    // darker. At the edge of a text block the blurred text makes the inside darker, so a page
    // whose paper edges cannot be seen is not cut into its text. Dark paper and dark objects
    // (a plastic card) take their own, stricter look (see [`dark_object`]). Grey recycled paper
    // can be as dark as the feeder or a little darker: its side counts when it shows the shadow
    // line of a real edge along a plain margin (see [`grey_side`]).
    // only the sides: they run along the grey feeder. Before and after the paper the background
    // can be as white as paper, and text often sits right at a card's top edge.
    // Without top and bottom edges the sides alone decide, so there the paper must be clearly
    // lighter than the feeder: on a page without background the edge of a text column has
    // paper on both sides.
    // A side too close to the scan's border to see the feeder beyond it counts on the other
    // side and its own long line (see [`sides_hold`]); not without top and bottom edges, where
    // the sides alone decide.
    if sides_only {
        return [(u0, 1.0), (u1, -1.0)].into_iter().all(|(pos, inward)| {
            matches!(side_band(e, small, full, pos, inward),
                Some((i, o)) if i - o >= MIN_SIDE_STEP)
        });
    }
    let light = |pos: f32, inward: f32| {
        matches!(side_band(e, small, full, pos, inward), Some((i, o)) if i - o >= MIN_STEP)
            || grey_side(e, small, full, pos, inward)
    };
    if sides_hold(e, pts, small, full, light) {
        return true;
    }
    // grey paper darker than the feeder, with the scanner's glow before it: by both sides,
    // each with the feeder beyond it; or, with one side so close to the scan's border (held
    // there by the paper guides) that too little feeder shows beyond it, by the other side and
    // the long straight line of this one, when the paper next to both is the same grey (print
    // along one margin, darker than the paper, makes it look darker grey there). Whether the
    // paper goes on past that line to the border is looked at once the edges are tightened (see
    // [`paper_past_sides`]).
    if !glow(e, small, full) {
        return false;
    }
    let sides = [(u0, 1.0f32), (u1, -1.0)];
    let held = sides.map(|(pos, inward)| {
        dark_grey_side(e, small, full, pos, inward)
            || (light(pos, inward)
                && matches!(side_band_parts(e, small, full, pos, inward), (_, Some(_))))
    });
    if held == [true, true] {
        return true;
    }
    let paper = sides.map(|(pos, inward)| side_band_parts(e, small, full, pos, inward).0);
    let same = matches!(paper, [Some(a), Some(b)] if (a - b).abs() <= MIN_SHADOW);
    let near = |k: usize| {
        let (pos, inward) = sides[k];
        // the feeder 1 to 3 mm beyond it lies (mostly) off the scan
        let (s, c) = e.angle.to_radians().sin_cos();
        (3..=9)
            .filter(|&d| {
                let u = pos - inward * d as f32 * small.f;
                let v = (e.v0 + e.v1) / 2.0;
                small.at(full, u, v, (s, c)).is_some()
            })
            .count()
            < 2
    };
    same && (0..2)
        .any(|k| held[1 - k] && !held[k] && near(k) && long_side(e, pts, small.f, full, k == 0))
}

/// Whether a side line at `pos` is the edge of grey paper darker than the feeder (up to
/// [`MAX_DARK_GREY_STEP`]), as [`grey_side`] judges lighter grey paper: a shadow line darker
/// than both the paper and the feeder, and a plain margin past it. The line found can lie on the
/// outer end of the shadow's wide ramp (fainter edges, see [`FAINT_EDGE`]): the shadow line is
/// its darkest point up to 3 mm in, and the margin 2-3 mm past that.
fn dark_grey_side(e: &Edges, small: &Small, full: (f32, f32), pos: f32, inward: f32) -> bool {
    let sc = e.angle.to_radians().sin_cos();
    let bin = small.f;
    // the grey at `d` bins in from the line, along the middle 80 % of its length
    let across = |d: i32, all: &mut Vec<f32>| {
        let mut g = Vec::new();
        for k in 1..40 {
            let t = e.v0 + (e.v1 - e.v0) * (0.1 + 0.8 * k as f32 / 40.0);
            if let Some(px) = small.at(full, pos + inward * d as f32 * bin, t, sc) {
                g.push(px);
                all.push(px);
            }
        }
        median(g)
    };
    let mut none = Vec::new();
    let Some((d, darkest)) = (-3..=9)
        .filter_map(|d| Some((d, across(d, &mut none)?)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
    else {
        return false;
    };
    let mut margin = Vec::new();
    let inside: Vec<f32> = (d + 6..=d + 9)
        .filter_map(|k| across(k, &mut margin))
        .collect();
    // the feeder beyond it, 1 to 3 mm out (a sheet close to the scan's side leaves less)
    let outside: Vec<f32> = (3..=9).filter_map(|k| across(-k, &mut none)).collect();
    if outside.len() < 2 {
        return false;
    }
    let (Some(i), Some(o)) = (
        inside.iter().copied().reduce(f32::min),
        outside.iter().copied().reduce(f32::max),
    ) else {
        return false;
    };
    if i - o < -MAX_DARK_GREY_STEP || margin.len() < 16 {
        return false;
    }
    margin.sort_by(f32::total_cmp);
    // plain: (almost) nothing in the margin is clearly darker than the paper
    margin[margin.len() / 10] >= i - MAX_MARGIN_PRINT && darkest <= i.min(o) - MIN_GREY_SHADOW
}

/// Whether the scanner's bright glow lies in front of one end of `e` (its leading edge): along
/// most of the width, from 1 mm in to 3.5 mm beyond that end (a fainter edge can be found on
/// the glow's outer side), a point at least [`MIN_GLOW`] lighter than the feeder. Only a sheet
/// fed through the scanner has it; a framed grey area on a white page without the feeder around
/// it does not (nothing is lighter than its white).
fn glow(e: &Edges, small: &Small, full: (f32, f32)) -> bool {
    glow_ends(e, small, full).contains(&true)
}

/// [`glow`] at each end of `e` (top, bottom).
fn glow_ends(e: &Edges, small: &Small, full: (f32, f32)) -> [bool; 2] {
    glow_from(e, small, full, -3)
}

/// [`glow_ends`] looked for only beyond the ends (from 1 bin out): light paper itself is no
/// glow.
fn glow_beyond(e: &Edges, small: &Small, full: (f32, f32)) -> [bool; 2] {
    glow_from(e, small, full, 1)
}

/// [`glow_ends`] from `first` bins beyond each end.
fn glow_from(e: &Edges, small: &Small, full: (f32, f32), first: i32) -> [bool; 2] {
    let Some(feeder) = feeder_level(e, small, full) else {
        return [false; 2];
    };
    let sc = e.angle.to_radians().sin_cos();
    let bin = small.f;
    [(e.v0, -1.0f32), (e.v1, 1.0)].map(|(pos, out)| {
        let (mut seen, mut lit) = (0, 0);
        for k in 0..32 {
            let u = e.u0 + (e.u1 - e.u0) * (0.1 + 0.8 * k as f32 / 31.0);
            let brightest = (first..=10)
                .filter_map(|d| small.at(full, u, pos + out * d as f32 * bin, sc))
                .fold(f32::NEG_INFINITY, f32::max);
            if brightest.is_finite() {
                seen += 1;
                lit += usize::from(brightest >= feeder + MIN_GLOW);
            }
        }
        seen >= 16 && lit * 10 >= seen * 7
    })
}

/// Whether the edges found lie within the scan and only the scanner's plain background lies
/// outside them: the first half of [`is_paper`], which also holds for a dark object.
fn plain_surroundings(e: &Edges, pts: &[(f32, f32)], small: &Small, full: (f32, f32)) -> bool {
    let Edges {
        angle,
        u0,
        u1,
        v0,
        v1,
        sides_only,
    } = *e;
    let bin = small.f;
    let sc = angle.to_radians().sin_cos();
    let (s, c) = sc;
    // the paper lies within the scan. A sheet fed askew can stick out over the scanned width:
    // its real edge is missing there, and the line found (a printed frame, or the edge's
    // visible part) would give the wrong size or cut into the page. Such a page stays whole;
    // nothing of it is lost. Only when a corner is all that sticks out, and both side lines have
    // paper before and the feeder beyond them, are they the sheet's own, and all that was
    // scanned of it lies in the cut. A blank back's length is the scan's own, only its sides
    // count.
    {
        let tol = 2.0 * bin;
        let sure = || {
            [(u0, 1.0), (u1, -1.0)]
                .into_iter()
                .all(|(pos, inward)| real_side(e, small, full, pos, inward))
        };
        let tol_y = if (10.0 * angle.abs()).round() as i32 > MAX_TENTHS {
            MAX_CORNER_OFF * full.0
        } else {
            tol
        };
        for (u, v) in [(u0, v0), (u1, v0), (u0, v1), (u1, v1)] {
            let x = full.0 / 2.0 + u * c - v * s;
            let y = full.1 / 2.0 + u * s + v * c;
            let off = (-x).max(x - full.0);
            if off > tol && (off > MAX_SIDE_OFF * full.0 || !sure()) {
                return false;
            }
            if !sides_only && (y < -tol_y || y > full.1 + tol_y) {
                return false;
            }
        }
    }
    let beyond = |u: f32, v: f32, m: f32| {
        u < u0 - m || u > u1 + m || (!sides_only && (v < v0 - m || v > v1 + m))
    };
    // outside a real paper edge there is only background: (almost) no edges. Anything printed
    // out there means the lines found are print, not the paper's border.
    let outside = pts
        .iter()
        .filter(|(x, y)| beyond(x * c + y * s, -x * s + y * c, 2.0 * bin))
        .count();
    if outside as f32 > MAX_OUTSIDE * pts.len() as f32 {
        return false;
    }
    // and what lies outside looks like the scanner's background: light and even. A coloured
    // band or a photo out there is part of the page.
    let (mut n, mut sum, mut sq) = (0f32, 0f32, 0f32);
    for sy in 0..small.h {
        for sx in 0..small.w {
            let x = (sx as f32 + 0.5) * bin - full.0 / 2.0;
            let y = (sy as f32 + 0.5) * bin - full.1 / 2.0;
            if beyond(x * c + y * s, -x * s + y * c, 3.0 * bin) {
                let g = small.px[sy * small.w + sx];
                n += 1.0;
                sum += g;
                sq += g * g;
            }
        }
    }
    if n > 0.0 {
        let mean = sum / n;
        let spread = (sq / n - mean * mean).max(0.0).sqrt();
        if mean < MIN_BACKGROUND || spread > MAX_BACKGROUND_SPREAD {
            return false;
        }
    }
    true
}

/// A dark object on the light feeder (a plastic card, dark or colourful card stock): the four
/// lines found are its edges when each of them is a clear step from the feeder down to the
/// object (see [`DARK_STEP`]), each runs straight along most of its side (rounded corners
/// leave only their ends out, see [`MIN_DARK_RUN`]), the feeder shows beyond all four of them
/// and only plain feeder lies outside (see [`plain_surroundings`]). The edges are then moved
/// onto the steps themselves (see [`snap`]). A dark area printed on a light sheet is no such
/// object: the sheet's own edges are the outermost lines, and the paper inside them is not
/// darker than the feeder.
fn dark_object(e: Edges, pts: &[(f32, f32)], small: &Small, gray: &GrayImage) -> Option<Edges> {
    let full = (gray.width() as f32, gray.height() as f32);
    if e.sides_only || !plain_surroundings(&e, pts, small, full) {
        return None;
    }
    let mut levels = [(0.0, 0.0); 4];
    for (k, (across, pos, inward)) in sides(&e).into_iter().enumerate() {
        let (Some(i), Some(o)) = band_parts(&e, small, full, across, pos, inward) else {
            return None;
        };
        if o - i < DARK_STEP || edge_run(&e, pts, small.f, k) < MIN_DARK_RUN {
            return None;
        }
        levels[k] = (i, o);
    }
    Some(snap(e, gray, levels))
}

/// The four edge lines of `e`: whether each runs along the paper's length (a side), where it
/// lies and which way is inwards. Left, right, top, bottom.
fn sides(e: &Edges) -> [(bool, f32, f32); 4] {
    [
        (true, e.u0, 1.0),
        (true, e.u1, -1.0),
        (false, e.v0, 1.0),
        (false, e.v1, -1.0),
    ]
}

/// Share of the length of edge line `k` (see [`sides`]) along which its edge points run.
fn edge_run(e: &Edges, pts: &[(f32, f32)], bin: f32, k: usize) -> f32 {
    let (across, pos, inward) = sides(e)[k];
    let (s, c) = e.angle.to_radians().sin_cos();
    let (lo, hi) = if across { (e.v0, e.v1) } else { (e.u0, e.u1) };
    // the points of a line lie in the first bins from its outer border (as in `side_span`)
    let band = if inward > 0.0 {
        pos - bin..=pos + 3.0 * bin
    } else {
        pos - 3.0 * bin..=pos + bin
    };
    let n = ((hi - lo) / bin).ceil().max(1.0) as usize;
    let mut hit = vec![false; n];
    for (x, y) in pts {
        let (u, v) = (x * c + y * s, -x * s + y * c);
        let (at, along) = if across { (u, v) } else { (v, u) };
        if band.contains(&at) && (lo..hi).contains(&along) {
            hit[(((along - lo) / bin) as usize).min(n - 1)] = true;
        }
    }
    hit.iter().filter(|&&h| h).count() as f32 / n as f32
}

/// Moves each edge of a dark object from the line found (on the outer side of the blurred
/// step) onto the step itself: where the grey along the edge, at full resolution, crosses the
/// middle between the feeder outside and the object inside (`levels`, inside and outside per
/// edge as in [`sides`]). Looks at most [`MAX_TIGHTEN`] inwards and never moves an edge out.
fn snap(e: Edges, gray: &GrayImage, levels: [(f32, f32); 4]) -> Edges {
    let full = (gray.width() as f32, gray.height() as f32);
    let steps = (MAX_TIGHTEN * full.0).ceil() as i32;
    let mut moved = [0.0f32; 4];
    for (k, (across, pos, inward)) in sides(&e).into_iter().enumerate() {
        let (lo, hi) = if across { (e.v0, e.v1) } else { (e.u0, e.u1) };
        let mid = (levels[k].0 + levels[k].1) / 2.0;
        let Some(mut before) = full_line(gray, e.angle, across, pos, lo, hi) else {
            continue;
        };
        for d in 1..=steps {
            let Some(g) = full_line(gray, e.angle, across, pos + inward * d as f32, lo, hi) else {
                break;
            };
            if g < mid {
                if before >= mid {
                    // between the last pixel outside and this one
                    moved[k] = (d - 1) as f32 + (before - mid) / (before - g).max(1e-3);
                }
                break;
            }
            before = g;
        }
    }
    Edges {
        u0: e.u0 + moved[0],
        u1: e.u1 - moved[1],
        v0: e.v0 + moved[2],
        v1: e.v1 - moved[3],
        ..e
    }
}

/// Median grey of a line parallel to an edge (its middle 80 %) at full resolution, in the frame
/// turned by `angle`: along the paper's length at `u = pos` (`across`), else across it at
/// `v = pos`, from `lo` to `hi`. `None` when the line lies mostly off the scan.
fn full_line(
    gray: &GrayImage,
    angle: f32,
    across: bool,
    pos: f32,
    lo: f32,
    hi: f32,
) -> Option<f32> {
    let full = (gray.width() as f32, gray.height() as f32);
    let (s, c) = angle.to_radians().sin_cos();
    let mut g = Vec::new();
    for k in 0..64 {
        let t = lo + (hi - lo) * (0.1 + 0.8 * k as f32 / 63.0);
        let (u, v) = if across { (pos, t) } else { (t, pos) };
        let x = full.0 / 2.0 + u * c - v * s;
        let y = full.1 / 2.0 + u * s + v * c;
        if x >= 0.0 && y >= 0.0 && x < full.0 && y < full.1 {
            g.push(f32::from(gray.get_pixel(x as u32, y as u32)[0]));
        }
    }
    if g.len() < 16 { None } else { median(g) }
}

/// Samples the paper straight out of the scan (bilinear; outside the scan is white).
fn cut(src: &RgbImage, p: &Paper) -> RgbImage {
    cut_filled(src, p, Rgb([255, 255, 255]))
}

/// [`cut`] with `fill` for what lies outside the scan.
pub(crate) fn cut_filled(src: &RgbImage, p: &Paper, fill: Rgb<u8>) -> RgbImage {
    let (ow, oh) = (
        p.width.round().max(1.0) as u32,
        p.height.round().max(1.0) as u32,
    );
    let (s, c) = p.angle.to_radians().sin_cos();
    let (sw, sh) = (src.width() as f32, src.height() as f32);
    RgbImage::from_fn(ow, oh, |i, j| {
        let u = i as f32 + 0.5 - p.width / 2.0;
        let v = j as f32 + 0.5 - p.height / 2.0;
        let x = p.cx + u * c - v * s - 0.5;
        let y = p.cy + u * s + v * c - 0.5;
        if x < 0.0 || y < 0.0 || x > sw - 1.0 || y > sh - 1.0 {
            return fill;
        }
        let (x0, y0) = (x.floor() as u32, y.floor() as u32);
        let (x1, y1) = (
            (x0 + 1).min(src.width() - 1),
            (y0 + 1).min(src.height() - 1),
        );
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let px = |a: u32, b: u32| src.get_pixel(a, b).0;
        let (p00, p10, p01, p11) = (px(x0, y0), px(x1, y0), px(x0, y1), px(x1, y1));
        let mut out = [0u8; 3];
        for k in 0..3 {
            let top = f32::from(p00[k]) * (1.0 - fx) + f32::from(p10[k]) * fx;
            let bot = f32::from(p01[k]) * (1.0 - fx) + f32::from(p11[k]) * fx;
            out[k] = (top * (1.0 - fy) + bot * fy).round() as u8;
        }
        Rgb(out)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    /// A light grey "background" 2608 x 840 with a paper of `w` x `h` px turned by `deg`,
    /// outlined by a thin shadow line and carrying a few dark "text" bars.
    fn scan(w: f32, h: f32, deg: f32, cx: f32, cy: f32) -> Vec<u8> {
        let (iw, ih) = (2608u32, 840u32);
        let t = deg.to_radians();
        let (c, s) = (t.cos(), t.sin());
        let img = RgbImage::from_fn(iw, ih, |x, y| {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            // into the paper's own frame
            let u = dx * c + dy * s;
            let v = -dx * s + dy * c;
            let inside = u.abs() <= w / 2.0 && v.abs() <= h / 2.0;
            let edge = inside && (w / 2.0 - u.abs() < 2.5 || h / 2.0 - v.abs() < 2.5);
            let text = inside
                && (u + w / 2.0) > w * 0.15
                && (u + w / 2.0) < w * 0.75
                && ((v + h / 2.0) / 40.0).fract() < 0.35
                && (v + h / 2.0) > h * 0.2
                && (v + h / 2.0) < h * 0.8;
            let shade = 236 + (x * 7 / iw) as u8; // soft shading across the feeder
            let g = if edge {
                185
            } else if text {
                40
            } else if inside {
                250
            } else {
                shade
            };
            Rgb([g, g, g])
        });
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
            .encode_image(&img)
            .unwrap();
        out
    }

    /// A sheet on the grey feeder for the rules beyond plain cards (sizes like a 150 dpi scan).
    struct Sheet {
        /// Image size.
        img: (u32, u32),
        /// Paper size.
        w: f32,
        h: f32,
        /// Turn in degrees.
        deg: f32,
        /// Paper centre.
        cx: f32,
        cy: f32,
        /// A printed frame this far inside the paper's edge.
        frame: Option<f32>,
        /// Only the side edges show; before and after the paper the background is as white as
        /// the paper (blank back side).
        sides_only: bool,
        /// Text bars in the middle.
        text: bool,
        /// A large dark photo in the middle of the sheet.
        photo: bool,
    }

    impl Sheet {
        fn jpeg(&self) -> Vec<u8> {
            let (iw, ih) = self.img;
            let (s, c) = self.deg.to_radians().sin_cos();
            let (hw, hh) = (self.w / 2.0, self.h / 2.0);
            let img = RgbImage::from_fn(iw, ih, |x, y| {
                let (dx, dy) = (x as f32 - self.cx, y as f32 - self.cy);
                let u = dx * c + dy * s;
                let v = -dx * s + dy * c;
                let inside = u.abs() <= hw && v.abs() <= hh;
                let edge =
                    inside && (hw - u.abs() < 2.0 || (!self.sides_only && hh - v.abs() < 2.0));
                let frame = self.frame.is_some_and(|d| {
                    let (fu, fv) = (hw - d - u.abs(), hh - d - v.abs());
                    inside && fu > -1.5 && fv > -1.5 && (fu < 1.5 || fv < 1.5)
                });
                let text = self.text
                    && inside
                    && u.abs() < hw * 0.6
                    && v.abs() < hh * 0.6
                    && ((v + hh) / 30.0).fract() < 0.35;
                let shade = 236 + (x * 7 / iw) as u8;
                let photo = self.photo && u.abs() < hw * 0.75 && (-hh * 0.5..hh * 0.3).contains(&v);
                let g = if edge {
                    185
                } else if photo {
                    // dark, with some structure
                    (45.0 + 25.0 * (u / 37.0).sin() * (v / 23.0).cos()) as u8
                } else if frame || text {
                    50
                } else if inside || (self.sides_only && u.abs() <= hw) {
                    250
                } else {
                    shade
                };
                Rgb([g, g, g])
            });
            encode(&img)
        }
    }

    fn encode(img: &RgbImage) -> Vec<u8> {
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
            .encode_image(img)
            .unwrap();
        out
    }

    /// An A4 sheet at 150 dpi, a little askew, in a feeder-wide scan.
    fn a4() -> Sheet {
        Sheet {
            img: (1304, 1868),
            w: 1240.0,
            h: 1754.0,
            deg: 1.5,
            cx: 652.0,
            cy: 934.0,
            frame: Some(40.0),
            sides_only: false,
            text: true,
            photo: false,
        }
    }

    #[test]
    fn an_a4_sheet_inside_the_scan_is_cut() {
        let (_, w, h) = crop_jpeg(&a4().jpeg()).unwrap().unwrap();
        let m = 2.0 * MARGIN * 1304.0;
        assert!(
            (w as f32 - 1240.0 - m).abs() < 20.0 && (h as f32 - 1754.0 - m).abs() < 20.0,
            "{w} x {h}"
        );
    }

    #[test]
    fn no_shadow_line_is_left_beside_a_letter_with_marks_at_its_edge() {
        // short black marks printed right at both side edges (the corner marks of a mail
        // machine): the sides keep their margin, but not the shadow of the paper in it, also
        // where the scan ends 1 mm beyond the side. The marks stay
        for (deg, cx) in [(-1.3f32, 1334.0f32), (1.3, 1274.0), (-1.0, 1304.0)] {
            let (sheet, mut img) = slanted_letter_at(247.0, deg, 0.0, 177.0, false, cx);
            let (_, cy, w, h, _, _) = sheet;
            let (s, c) = deg.to_radians().sin_cos();
            for (x, y, px) in img.enumerate_pixels_mut() {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                let (u, v) = (dx * c + dy * s + w / 2.0, -dx * s + dy * c + h / 2.0);
                // around the marks the paper bulges out by 8 px, print and all
                let ends = (-8.0..50.0).contains(&u) || (w - 50.0..w + 8.0).contains(&u);
                if ends && (60.0..68.0).contains(&v) {
                    *px = Rgb([40, 40, 40]);
                } else if ends && (45.0..85.0).contains(&v) {
                    *px = Rgb([247, 247, 247]);
                }
            }
            let rgb = decode(&encode(&img)).unwrap();
            let (cropped, place) = crop_or_clear_planned(&rgb);
            let (Cropped::Cut(out), Some(p)) = (cropped, place) else {
                panic!("{deg} {cx}: not cut");
            };
            // halfway down beside both edges: the shadow (205 to 230) is gone from most rows
            let (ps, pc) = p.angle.to_radians().sin_cos();
            let mut left = [0, 0];
            let mut rows = 0;
            for j in (out.height() / 5..out.height() * 4 / 5).step_by(8) {
                rows += 1;
                for (k, near) in left.iter_mut().zip([-1.0f32, 1.0]) {
                    let dark = (0..out.width()).any(|i| {
                        let a = i as f32 + 0.5 - p.width / 2.0;
                        let b = j as f32 + 0.5 - p.height / 2.0;
                        let (x, y) = (p.cx + a * pc - b * ps, p.cy + a * ps + b * pc);
                        let u = (x - cx) * c + (y - cy) * s;
                        (3.0..20.0).contains(&(u * near - w / 2.0)) && out.get_pixel(i, j)[0] < 228
                    });
                    *k += usize::from(dark);
                }
            }
            assert!(
                left.iter().all(|&n| n * 20 <= rows),
                "{deg} {cx}: {left:?} of {rows}"
            );
            // all of both marks is still there: 58 x 8 px each
            let marks = out
                .enumerate_pixels()
                .filter(|(i, j, px)| {
                    let a = *i as f32 + 0.5 - p.width / 2.0;
                    let b = *j as f32 + 0.5 - p.height / 2.0;
                    let (x, y) = (p.cx + a * pc - b * ps, p.cy + a * ps + b * pc);
                    let (dx, dy) = (x - cx, y - cy);
                    let (u, v) = (dx * c + dy * s + w / 2.0, -dx * s + dy * c + h / 2.0);
                    !(50.0..w - 50.0).contains(&u) && (56.0..72.0).contains(&v) && px[0] < 120
                })
                .count();
            assert!(marks >= 880, "{deg} {cx}: {marks} px of the marks left");
            let (painted, cut_off, _) = slanted_result(&rgb, sheet);
            assert_eq!((painted, cut_off), (0, 0), "{deg} {cx}");
        }
    }

    #[test]
    fn a_letter_fed_askew_with_one_corner_off_the_scan_is_cut_straight() {
        // A4 pulled in turned and off the middle: the side's last corner lies 1 to 5 mm beyond
        // the scan (as on 9 of 14 real sheets), the rest of that side shows with the feeder
        // beyond it. Cut straight, with nothing that was scanned of it lost
        for (deg, cx) in [
            (-1.3f32, 1334.0f32),
            (-1.6, 1332.0),
            (-2.4, 1334.0),
            (1.3, 1274.0),
            (2.4, 1274.0),
        ] {
            let (sheet, img) = slanted_letter_at(247.0, deg, 0.0, 177.0, false, cx);
            let rgb = decode(&encode(&img)).unwrap();
            let p = paper_cut(&rgb).unwrap_or_else(|| panic!("{deg} {cx}: not cut"));
            assert!((p.angle - deg).abs() <= 0.3, "{deg} {cx}: {p:?}");
            assert!((p.width - 2480.0).abs() < 90.0, "{deg} {cx}: {p:?}");
            let (painted, cut_off, _) = slanted_result(&rgb, sheet);
            assert_eq!((painted, cut_off), (0, 0), "{deg} {cx}");
        }
    }

    #[test]
    fn a_sheet_sticking_out_of_the_scan_is_cut_at_its_own_edges_or_left_alone() {
        // turned so far that its lower left corner lies outside the scan. By 5 mm: the rest of
        // that side shows, and the cut is the sheet's own size, not the printed frame's
        let sheet = |cx: f32| {
            Sheet {
                deg: 3.5,
                cx,
                ..a4()
            }
            .jpeg()
        };
        let p = find_paper(&sheet(640.0)).unwrap().expect("sheet found");
        assert!((p.angle - 3.5).abs() < 0.3, "{p:?}");
        assert!((p.width - 1240.0).abs() < 12.0, "{p:?}");
        assert!((p.height - 1754.0).abs() < 12.0, "{p:?}");
        assert!(
            (p.cx - 640.0).abs() < 6.0 && (p.cy - 934.0).abs() < 6.0,
            "{p:?}"
        );
        // further out: too much of its real edge is missing, any cut would be a guess
        let j = sheet(620.0);
        assert_eq!(find_paper(&j).unwrap(), None);
        assert_eq!(crop_jpeg(&j).unwrap(), None);
    }

    #[test]
    fn a_blank_back_is_cut_to_its_side_edges() {
        // no top or bottom edge to be seen: the width is cut and the page straightened, the
        // full length stays
        let j = Sheet {
            deg: 1.0,
            frame: None,
            sides_only: true,
            text: false,
            ..a4()
        }
        .jpeg();
        let p = find_paper(&j).unwrap().unwrap();
        assert!((p.angle - 1.0).abs() < 0.3, "{p:?}");
        let (out, w, h) = crop_jpeg(&j).unwrap().unwrap();
        let m = MARGIN * 1304.0;
        assert!((w as f32 - 1240.0 - 2.0 * m).abs() < 20.0, "{w} x {h}");
        // the length stays as scanned: no margin added there
        assert_eq!(h, 1868);
        // the paper fills the middle, a little feeder is left at the sides
        let i = image::load_from_memory(&out).unwrap().to_luma8();
        assert!(
            i.get_pixel(2, h / 2)[0] < 246,
            "{:?}",
            i.get_pixel(2, h / 2)
        );
        let inner = m as u32 + 8;
        for x in [inner, w / 2, w - 1 - inner] {
            assert!(
                i.get_pixel(x, h / 2)[0] > 244,
                "{x}: {:?}",
                i.get_pixel(x, h / 2)
            );
        }
    }

    #[test]
    fn a_blank_back_sticking_out_is_cut_at_its_sides_or_left_alone() {
        let back = |cx: f32| {
            Sheet {
                deg: 3.5,
                cx,
                frame: None,
                sides_only: true,
                text: false,
                ..a4()
            }
            .jpeg()
        };
        let p = find_paper(&back(640.0)).unwrap().expect("back found");
        assert!((p.angle - 3.5).abs() < 0.3, "{p:?}");
        assert!((p.width - 1240.0).abs() < 12.0, "{p:?}");
        assert_eq!(crop_jpeg(&back(620.0)).unwrap(), None);
    }

    #[test]
    fn long_printed_rules_on_a_page_without_background_are_no_sides() {
        // white everywhere, two long vertical rules (a form's frame) and nothing across: paper
        // on both sides of each rule, so they are not the paper's side edges
        let img = RgbImage::from_fn(1304, 1868, |x, y| {
            let rule =
                ((200..203).contains(&x) || (1100..1103).contains(&x)) && (100..1768).contains(&y);
            let g = if rule { 40 } else { 250 };
            Rgb([g, g, g])
        });
        assert_eq!(crop_jpeg(&encode(&img)).unwrap(), None);
    }

    #[test]
    fn a_card_without_background_and_two_lines_is_not_cut_to_its_text() {
        // a card-sized white image with only two lines of "letters": no paper edge anywhere
        let img = RgbImage::from_fn(1004, 650, |x, y| {
            let line = (260..296).contains(&y) || (330..366).contains(&y);
            let letter = (150..860).contains(&x) && (x - 150) % 26 < 8;
            let g = if line && letter { 30 } else { 255 };
            Rgb([g, g, g])
        });
        let j = encode(&img);
        assert_eq!(find_paper(&j).unwrap(), None);
        assert_eq!(crop_jpeg(&j).unwrap(), None);
    }

    fn size(jpeg: &[u8]) -> (u32, u32) {
        let i = image::load_from_memory(jpeg).unwrap();
        (i.width(), i.height())
    }

    #[test]
    fn finds_a_straight_card() {
        let p = find_paper(&scan(1004.0, 650.0, 0.0, 1300.0, 420.0))
            .unwrap()
            .unwrap();
        assert!(p.angle.abs() < 0.3, "{p:?}");
        assert!(
            (p.width - 1004.0).abs() < 20.0 && (p.height - 650.0).abs() < 20.0,
            "{p:?}"
        );
    }

    #[test]
    fn finds_a_skewed_card_both_ways() {
        for deg in [2.0f32, -1.5, 4.0] {
            let p = find_paper(&scan(1004.0, 650.0, deg, 1500.0, 410.0))
                .unwrap()
                .unwrap();
            assert!((p.angle - deg).abs() < 0.3, "{deg}: {p:?}");
            assert!((p.width - 1004.0).abs() < 25.0, "{deg}: {p:?}");
            assert!((p.height - 650.0).abs() < 25.0, "{deg}: {p:?}");
        }
    }

    #[test]
    fn cropped_page_has_the_paper_size() {
        let j = scan(1004.0, 650.0, 2.0, 1500.0, 410.0);
        let (out, w, h) = crop_jpeg(&j).unwrap().unwrap();
        assert_eq!(size(&out), (w, h));
        let m = 2.0 * MARGIN * 2608.0;
        assert!(
            (w as f32 - 1004.0 - m).abs() < 25.0 && (h as f32 - 650.0 - m).abs() < 25.0,
            "{w} x {h}"
        );
        // inside the margin lies the paper: paper-white, not background
        let i = image::load_from_memory(&out).unwrap().to_luma8();
        assert!(i.get_pixel(w / 2, (m / 2.0) as u32 + 20)[0] > 244);
    }

    /// Like the iX1600 scan of a real business card: white card on the light feeder, its top edge
    /// barely visible (no shadow line), a text line just below it, a shadow under its bottom edge.
    fn faint_card() -> Vec<u8> {
        let (cx, cy, w, h) = (1400.0f32, 400.0f32, 1004.0f32, 650.0f32);
        let (s, c) = 2.0f32.to_radians().sin_cos();
        let img = RgbImage::from_fn(2608, 832, |x, y| {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            let u = dx * c + dy * s;
            let v = -dx * s + dy * c;
            let (fu, fv) = (u + w / 2.0, v + h / 2.0);
            let inside = u.abs() <= w / 2.0 && v.abs() <= h / 2.0;
            let side = inside && w / 2.0 - u.abs() < 2.5;
            let shadow = u.abs() <= w / 2.0 && v > h / 2.0 && v < h / 2.0 + 6.0;
            let letters = (fu > w * 0.2 && fu < w * 0.8) && (fu as u32) % 26 < 10;
            let text =
                inside && letters && ((50.0..80.0).contains(&fv) || (300.0..330.0).contains(&fv));
            let g = if side {
                185
            } else if shadow {
                170
            } else if text {
                30
            } else if inside {
                250
            } else {
                236 + (x * 7 / 2608) as u8
            };
            Rgb([g, g, g])
        });
        encode(&img)
    }

    #[test]
    fn a_faint_top_edge_above_a_text_line_is_still_found() {
        // the text line must not be taken for the top edge: the paper above it is lighter than
        // the background, so the edge lies further out
        let p = find_paper(&faint_card()).unwrap().unwrap();
        assert!((p.angle - 2.0).abs() < 0.3, "{p:?}");
        assert!((p.height - 650.0).abs() < 30.0, "{p:?}");
        assert!((p.cy - 400.0).abs() < 20.0, "{p:?}");
    }

    #[test]
    fn the_cut_keeps_a_little_background_around_the_paper() {
        // about 3 mm of the feeder stays on every side: the paper is never cut into
        let (out, w, h) = crop_jpeg(&faint_card()).unwrap().unwrap();
        let m = MARGIN * 2608.0;
        assert!((w as f32 - (1004.0 + 2.0 * m)).abs() < 30.0, "{w} x {h}");
        assert!((h as f32 - (650.0 + 2.0 * m)).abs() < 40.0, "{w} x {h}");
        let i = image::load_from_memory(&out).unwrap().to_luma8();
        // the corners are background, the middle of each edge strip too
        for (x, y) in [(3, 3), (w - 4, 3), (3, h - 4), (w - 4, h - 4), (w / 2, 3)] {
            assert!(
                i.get_pixel(x, y)[0] < 246,
                "{x},{y}: {:?}",
                i.get_pixel(x, y)
            );
        }
    }

    #[test]
    fn no_paper_edges_means_no_crop() {
        // only background with text, no outline: nothing to find
        let img = RgbImage::from_fn(2608, 840, |x, _| {
            let g = 236 + (x * 7 / 2608) as u8;
            Rgb([g, g, g])
        });
        let mut j = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut j, 90)
            .encode_image(&img)
            .unwrap();
        assert_eq!(find_paper(&j).unwrap(), None);
        assert_eq!(crop_jpeg(&j).unwrap(), None);
    }

    #[test]
    fn paper_filling_the_scan_is_left_alone() {
        // edges run in the outermost pixels: nothing worth cutting
        let j = scan(2604.0, 836.0, 0.0, 1304.0, 420.0);
        assert_eq!(crop_jpeg(&j).unwrap(), None);
    }

    #[test]
    fn a_page_without_scanner_background_is_not_cut_into() {
        // white everywhere (no grey feeder), a coloured header, text bars and a tall stroke:
        // the stroke must not be taken for a paper edge
        let img = RgbImage::from_fn(1240, 1754, |x, y| {
            let header = y < 160;
            let stroke = (560..600).contains(&x) && (650..1050).contains(&y);
            let bar = (120..1100).contains(&x) && y > 1250 && (y - 1250) % 40 < 14 && y < 1650;
            if header {
                Rgb([47, 107, 255])
            } else if stroke || bar {
                Rgb([30, 30, 30])
            } else {
                Rgb([250, 250, 250])
            }
        });
        let mut j = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut j, 90)
            .encode_image(&img)
            .unwrap();
        assert_eq!(find_paper(&j).unwrap(), None);
    }

    /// Whether the cut (the paper found plus the margin) holds the whole real sheet (`w` x `h`
    /// turned by `deg` around `cx`, `cy`), and how much larger than the sheet the paper found is
    /// (width, height).
    fn holds(p: &Paper, (cx, cy, w, h, deg): (f32, f32, f32, f32, f32), scan_w: f32) -> (f32, f32) {
        let m = scan_w
            * if p.angle.abs() < STRAIGHT {
                STRAIGHT_MARGIN
            } else {
                MARGIN
            };
        let (s, c) = deg.to_radians().sin_cos();
        let (ps, pc) = p.angle.to_radians().sin_cos();
        for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            let (u, v) = (a * w / 2.0, b * h / 2.0);
            let (x, y) = (cx + u * c - v * s, cy + u * s + v * c);
            let (dx, dy) = (x - p.cx, y - p.cy);
            let (pu, pv) = (dx * pc + dy * ps, -dx * ps + dy * pc);
            assert!(
                pu.abs() <= p.width / 2.0 + m && pv.abs() <= p.height / 2.0 + m,
                "corner {a},{b} cut off: {p:?}"
            );
        }
        (p.width - w, p.height - h)
    }

    /// A folded A4 letter as the iX1600 scans it at 300 dpi (values measured on a real scan):
    /// greyish paper only about 4 steps lighter than the feeder (a little lighter next to its
    /// sides), no line at the leading edge (only the scanner's bright glow in front of it and a
    /// faint dip where the paper starts), shadow ramps along the sides (darkest at the paper) and
    /// a shadow under the trailing edge, two folds across (a light crest next to a dark trough).
    /// A few short lines of small print at the top, too short to count as a line, the body text
    /// further down.
    const LETTER: (f32, f32, f32, f32, f32) = (1307.0, 1844.0, 2480.0, 3508.0, 0.0);

    fn folded_letter() -> Vec<u8> {
        let (x0, x1, y0, y1) = (67i32, 2547i32, 90i32, 3598i32);
        let img = RgbImage::from_fn(2608, 3688, |x, y| {
            let (x, y) = (x as i32, y as i32);
            let feeder = 241.0 + x as f32 / 2608.0;
            let across = (x0 - 8..x1 + 8).contains(&x);
            let along = (y0..y1 + 16).contains(&y);
            let g = if along && (x0 - 30..x0).contains(&x) {
                242.0 - 26.0 * (30 - (x0 - x)) as f32 / 30.0
            } else if along && (x1..x1 + 30).contains(&x) {
                214.0 + 27.0 * (x - x1) as f32 / 30.0
            } else if across && (y1..y1 + 16).contains(&y) {
                110.0
            } else if across && (y1 + 16..y1 + 24).contains(&y) {
                200.0
            } else if across && (y0 - 46..y0).contains(&y) {
                // the glow in front of the leading edge
                (255.0 - (((y - (y0 - 26)).abs() - 8).max(0) as f32) * 0.8).max(feeder)
            } else if !(x0..x1).contains(&x) || !(y0..y1).contains(&y) {
                feeder
            } else {
                let (px, py) = (x - x0, y - y0);
                let fold = |at: i32| match py - at {
                    0..24 => Some(252.0),
                    24..72 => Some(235.0),
                    _ => None,
                };
                // sender and date: short lines, together too short to count as a line
                let small_print = (60..380).contains(&py)
                    && (py - 60) % 32 < 10
                    && ((234..384).contains(&px) || (1600..1750).contains(&px))
                    && px % 18 < 10;
                let body = (440..1800).contains(&py)
                    && (py - 440) % 60 < 18
                    && (234..2134).contains(&px)
                    && px % 26 < 16;
                let side = (x - x0).min(x1 - 1 - x) as f32;
                if py < 6 {
                    242.0
                } else if let Some(f) = fold(1170).or(fold(2340)) {
                    f
                } else if small_print {
                    70.0
                } else if body {
                    50.0
                } else {
                    245.0 + 6.0 * (1.0 - side / 40.0).max(0.0)
                }
            };
            let g = g.round() as u8;
            Rgb([g, g, g])
        });
        encode(&img)
    }

    #[test]
    fn a_folded_letter_on_the_light_feeder_is_cut() {
        let j = folded_letter();
        let p = find_paper(&j).unwrap().expect("letter found");
        assert!(p.angle.abs() < 0.3, "{p:?}");
        let (dw, dh) = holds(&p, LETTER, 2608.0);
        // at most about 1 mm (12 px) larger than the sheet
        assert!(dw <= 12.0 && dh <= 12.0, "{dw} {dh} {p:?}");
        let (_, w, h) = crop_jpeg(&j).unwrap().unwrap();
        // no print within 2 mm of its edges: each is cut about 1 mm inside the paper
        let m = 2.0 * TRIM * 2608.0;
        assert!(
            (w as f32 - 2480.0 + m).abs() <= 14.0 && (h as f32 - 3508.0 + m).abs() <= 14.0,
            "{w} x {h}"
        );
    }

    /// A business card as the iX1600 scans it at 300 dpi (values measured on real scans): white
    /// card on the light feeder, the bright glow in front of its leading edge and a faint dip
    /// where the card starts, a text line just below it, a shadow ramp along both sides
    /// (darkest at the card) and under the trailing edge, a light band after that.
    fn real_card(deg: f32) -> ((f32, f32, f32, f32, f32), Vec<u8>) {
        let (cx, cy, w, h) = (1300.0f32, 400.0f32, 1000.0f32, 640.0f32);
        let (s, c) = deg.to_radians().sin_cos();
        let img = RgbImage::from_fn(2608, 832, |x, y| {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            let u = dx * c + dy * s + w / 2.0;
            let v = -dx * s + dy * c + h / 2.0;
            let feeder = 237.0 + 4.0 * x as f32 / 2608.0;
            let along = (0.0..h + 20.0).contains(&v);
            let across = (-4.0..w + 4.0).contains(&u);
            let g = if along && (-28.0..0.0).contains(&u) {
                feeder - 43.0 * (28.0 + u) / 28.0
            } else if along && (w..w + 30.0).contains(&u) {
                205.0 + 36.0 * (u - w) / 30.0
            } else if across && (h..h + 6.0).contains(&v) {
                68.0
            } else if across && (h + 6.0..h + 20.0).contains(&v) {
                70.0 + 170.0 * (v - h - 6.0) / 14.0
            } else if across && (h + 20.0..h + 40.0).contains(&v) {
                243.0
            } else if (0.0..w).contains(&u) && (-28.0..0.0).contains(&v) {
                (255.0 - ((v + 10.0).abs() - 2.0).max(0.0) * 0.8).max(feeder)
            } else if !(0.0..w).contains(&u) || !(0.0..h).contains(&v) {
                feeder
            } else if v < 3.0 {
                244.0
            } else if (40.0..60.0).contains(&v) && (200.0..800.0).contains(&u) && u % 26.0 < 10.0 {
                30.0
            } else if v < 40.0 {
                248.0
            } else {
                250.0
            };
            let g = g.round() as u8;
            Rgb([g, g, g])
        });
        ((cx, cy, w, h, deg), encode(&img))
    }

    #[test]
    fn a_card_is_found_without_glow_and_shadows() {
        for deg in [0.0f32, 1.5, -2.0] {
            let (card, j) = real_card(deg);
            let p = find_paper(&j).unwrap().expect("card found");
            assert!((p.angle - deg).abs() < 0.3, "{deg}: {p:?}");
            let (dw, dh) = holds(&p, card, 2608.0);
            // at most about 1 mm (12 px) larger than the card
            assert!(dw <= 12.0 && dh <= 12.0, "{deg}: {dw} {dh} {p:?}");
        }
    }

    #[test]
    fn a_straight_sheet_keeps_a_millimetre_a_skewed_one_three() {
        let (_, straight) = real_card(0.0);
        let (_, w, h) = crop_jpeg(&straight).unwrap().unwrap();
        let m = 2.0 * STRAIGHT_MARGIN * 2608.0;
        assert!(
            (w as f32 - 1000.0 - m).abs() <= 14.0 && (h as f32 - 640.0 - m).abs() <= 14.0,
            "{w} x {h}"
        );
        let (_, skewed) = real_card(1.5);
        let (_, w, h) = crop_jpeg(&skewed).unwrap().unwrap();
        let m = 2.0 * MARGIN * 2608.0;
        assert!(
            (w as f32 - 1000.0 - m).abs() <= 14.0 && (h as f32 - 640.0 - m).abs() <= 14.0,
            "{w} x {h}"
        );
    }

    /// What lies along the leading and the trailing edge of a [`lit_card`].
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Ends {
        /// The side shadows start 90 px behind the leading edge.
        LateSides,
        /// The same with a black block near the left corner of the leading edge, up to the edge.
        Block,
        /// All shadows end 30 px before the trailing corners; past the shadow under the trailing
        /// edge the feeder is 6 lighter.
        Rim,
        /// No glow: a white border as wide and as light as the glow, small print in it.
        Border,
        /// A dark bar across the card 32 to 98 px in, small print between it and the edge.
        Bar,
    }

    /// A white business card as the iX1600 scans it at 300 dpi (values measured on real scans)
    /// whose ends its side lines do not show (see [`Ends`]): the glow in front of the leading
    /// edge is 24 px of 255 with a soft outer side, the card behind it starts at 249 and gets
    /// lighter, print 60 px in.
    fn lit_card(deg: f32, ends: Ends) -> ((f32, f32, f32, f32, f32), RgbImage) {
        let (cx, cy, w, h) = (1300.0f32, 410.0f32, 1000.0f32, 636.0f32);
        let (s, c) = deg.to_radians().sin_cos();
        let from = if matches!(ends, Ends::Rim | Ends::Bar) {
            -4.0
        } else {
            90.0
        };
        let to = if ends == Ends::Rim {
            h - 30.0
        } else {
            h + 20.0
        };
        let rim = if ends == Ends::Rim { 6.0 } else { 2.0 };
        let img = RgbImage::from_fn(2608, 840, |x, y| {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let u = dx * c + dy * s + w / 2.0;
            let v = -dx * s + dy * c + h / 2.0;
            let feeder = 240.0 + x as f32 / 2608.0;
            let (across, side) = ((0.0..w).contains(&u), (-u).max(u - w));
            // the card's edge lies 8 px further out along the block (a bent corner)
            let block = ends == Ends::Block && (40.0..370.0).contains(&u);
            let start = if block { -8.0 } else { 0.0 };
            let border = ends == Ends::Border;
            let under = across && (ends != Ends::Rim || (30.0..w - 30.0).contains(&u));
            let g = if (from..to).contains(&v) && (0.0..28.0).contains(&side) {
                200.0 + (feeder - 200.0) * side / 28.0
            } else if under && (h..h + 8.0).contains(&v) {
                60.0
            } else if under && (h + 8.0..h + 22.0).contains(&v) {
                60.0 + (feeder + rim - 60.0) * (v - h - 8.0) / 14.0
            } else if across && (h + 22.0..h + 60.0).contains(&v) {
                feeder + rim
            } else if across && !border && (-36.0..start).contains(&v) {
                feeder + (255.0 - feeder) * ((v + 36.0) / 12.0).min(1.0)
            } else if !across || !(start..h).contains(&v) {
                feeder
            } else {
                let block = block && v < 230.0;
                let head = (60.0..90.0).contains(&v) && (90.0..910.0).contains(&u);
                let bar = ends == Ends::Bar;
                let solid = bar && (32.0..98.0).contains(&v) && (50.0..950.0).contains(&u);
                let body = (300.0..560.0).contains(&v)
                    && (v - 300.0) % 60.0 < 24.0
                    && (100.0..700.0).contains(&u);
                let small = border && (6.0..18.0).contains(&v) && (100.0..900.0).contains(&u)
                    || bar && (6.0..18.0).contains(&v) && (100.0..500.0).contains(&u);
                if block || solid || ((head || body || small) && u % 26.0 < 14.0) {
                    30.0
                } else if border && v < 26.0 {
                    255.0
                } else {
                    let start = if border { 26.0 } else { 0.0 };
                    (249.0 + (v - start) / 6.0).min(255.0)
                }
            };
            let g = g.round() as u8;
            Rgb([g, g, g])
        });
        ((cx, cy, w, h, deg), img)
    }

    #[test]
    fn a_card_keeps_no_strip_of_the_glow_or_the_feeders_rim() {
        // the scanner's glow before a card's leading edge and the light rim of the feeder past
        // the shadow under its trailing edge are lighter than the feeder, as the card is: the
        // card found ends at its own edges all the same (1 mm more at most, not 3 to 5; the turn can be found 0.4
        // degrees off), and all of
        // its print stays
        for deg in [-1.8f32, -0.8, 0.0, 1.3] {
            for ends in [Ends::LateSides, Ends::Block, Ends::Rim, Ends::Border] {
                let what = format!("{deg} {ends:?}");
                let (card, img) = lit_card(deg, ends);
                let rgb = decode(&encode(&img)).unwrap();
                let (p, _) = locate_rgb(&rgb).unwrap_or_else(|| panic!("{what}: not found"));
                let (dw, dh) = holds(&p, card, 2608.0);
                eprintln!("{what}: {dw:.0} {dh:.0} px larger");
                assert!(dw <= 12.0 && dh <= 16.0, "{what}: {dw} {dh} {p:?}");
                let (cropped, place) = crop_or_clear_planned(&rgb);
                assert_eq!(lost_by(&rgb, card, &cropped, place), (0, 0), "{what}");
            }
        }
    }

    #[test]
    fn small_print_between_a_cards_edge_and_a_bar_across_it_stays() {
        // the bar makes a white card look like grey paper at that end: the cut must not go past
        // what is lighter there
        for deg in [0.0f32, 1.3] {
            let (card, img) = lit_card(deg, Ends::Bar);
            let rgb = decode(&encode(&img)).unwrap();
            let (cropped, place) = crop_or_clear_planned(&rgb);
            assert!(matches!(cropped, Cropped::Cut(_)), "{deg}: not cut");
            assert_eq!(lost_by(&rgb, card, &cropped, place), (0, 0), "{deg}");
        }
    }

    /// A card of 158 x 107 mm fed lengthwise at 300 dpi without the paper guides touching it,
    /// turned by `deg` (made up after a real scan): the glow in front of it, shadow ramps along
    /// its sides, a headline and an address block, then under its trailing edge a band of the
    /// dark backing 12 to 24 px (1 to 2 mm) high, higher towards its right end. With `soft` the
    /// band starts with a soft shadow from the paper down to the backing (no dark line right at
    /// the paper). Five dark specks of dust lie on the feeder 10 to 26 px right of its right
    /// edge. A dark `bar` (px) printed along the card's trailing edge is part of the card.
    /// Returns the card (centre, size, turn) and the scan, 2608 x 1500 px.
    fn loose_card(deg: f32, soft: bool, bar: f32) -> ((f32, f32, f32, f32, f32), RgbImage) {
        let (cx, cy, w, h) = (1230.0f32, 725.0f32, 1866.0f32, 1264.0f32);
        let (s, c) = deg.to_radians().sin_cos();
        let specks = [
            (10.0, 200.0),
            (14.0, 450.0),
            (20.0, 700.0),
            (26.0, 950.0),
            (12.0, 1150.0),
        ];
        let img = RgbImage::from_fn(2608, 1500, |x, y| {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            let u = dx * c + dy * s + w / 2.0;
            let v = -dx * s + dy * c + h / 2.0;
            let feeder = 237.0 + 4.0 * x as f32 / 2608.0;
            let along = (0.0..h).contains(&v);
            let across = (-4.0..w + 4.0).contains(&u);
            // the band's height here, and how far beyond the trailing edge this is
            let band = 12.0 + 12.0 * (u / w).clamp(0.0, 1.0);
            let beyond = v - h;
            let speck = specks
                .iter()
                .any(|&(su, sv)| (u - w - su).abs() < 1.5 && (v - sv).abs() < 1.5);
            let g = if speck {
                60.0
            } else if across && (0.0..band).contains(&beyond) {
                let dark = 72.0;
                if soft && beyond < 8.0 {
                    248.0 - (248.0 - dark) * beyond / 8.0
                } else if beyond > band - 5.0 {
                    dark + (feeder - dark) * (beyond - band + 5.0) / 5.0
                } else {
                    dark
                }
            } else if along && (-28.0..0.0).contains(&u) {
                feeder - 43.0 * (28.0 + u) / 28.0
            } else if along && (w..w + 30.0).contains(&u) {
                205.0 + 36.0 * (u - w) / 30.0
            } else if (0.0..w).contains(&u) && (-28.0..0.0).contains(&v) {
                (255.0 - ((v + 10.0).abs() - 2.0).max(0.0) * 0.8).max(feeder)
            } else if !(0.0..w).contains(&u) || !(0.0..h).contains(&v) {
                feeder
            } else {
                let head = (120.0..200.0).contains(&v) && (150.0..1300.0).contains(&u);
                let address = (850.0..1150.0).contains(&v)
                    && (v - 850.0) % 60.0 < 24.0
                    && (150.0..900.0).contains(&u);
                let letters = u % 26.0 < 12.0;
                if (head || address) && letters {
                    35.0
                } else if v >= h - bar {
                    40.0
                } else {
                    250.0
                }
            };
            let g = g.round() as u8;
            Rgb([g, g, g])
        });
        ((cx, cy, w, h, deg), img)
    }

    #[test]
    fn a_card_fed_without_the_guides_keeps_no_dark_band_and_no_dust() {
        // the cut keeps its margin of feeder, but the band under the trailing edge and the
        // specks are gone: at most a hairline of 2 px along the card stays (what lies right
        // next to the shadow line is kept, see `KEEP_BY_LINE`), and the card itself comes out
        // exactly as scanned
        let mut bad = Vec::new();
        for deg in [1.2f32, -0.9, 0.0] {
            for soft in [false, true] {
                let what = format!("{deg} soft {soft}");
                let (card, img) = loose_card(deg, soft, 0.0);
                let rgb = decode(&encode(&img)).unwrap();
                let found = find_paper(&encode(&img))
                    .unwrap()
                    .unwrap_or_else(|| panic!("{what}: not found"));
                // all of the card is in the cut; the band's own edge, tilted, can turn the
                // paper found by 0.3 degrees, which makes it up to 10 px longer
                let (dw, dh) = holds(&found, card, 2608.0);
                eprintln!("{what}: found {found:?}, {dw:.0} {dh:.0} px larger");
                assert!(dw <= 12.0 && dh <= 16.0, "{what}: {dw} {dh} {found:?}");
                let p = paper_cut(&rgb).unwrap();
                let cut = crop_image(&rgb).unwrap();
                let plain =
                    image::DynamicImage::ImageRgb8(cut_filled(&rgb, &p, Rgb([255, 255, 255])))
                        .to_luma8();
                let grey = image::DynamicImage::ImageRgb8(cut).to_luma8();
                assert_eq!(grey.dimensions(), plain.dimensions(), "{what}");
                let (cx, cy, w, h, deg) = card;
                let (s, c) = deg.to_radians().sin_cos();
                let (ps, pc) = p.angle.to_radians().sin_cos();
                let (mut dark, mut changed, mut lowest) = (0usize, 0usize, 0f32);
                for (i, j, g) in grey.enumerate_pixels() {
                    // where this pixel of the cut lies on the card
                    let (pu, pv) = (
                        i as f32 + 0.5 - p.width / 2.0,
                        j as f32 + 0.5 - p.height / 2.0,
                    );
                    let (dx, dy) = (p.cx + pu * pc - pv * ps - cx, p.cy + pu * ps + pv * pc - cy);
                    let u = dx * c + dy * s + w / 2.0;
                    let v = -dx * s + dy * c + h / 2.0;
                    let g = f32::from(g[0]);
                    if u < -2.0 || u > w + 2.0 || v < -2.0 || v > h + 2.0 {
                        if g < 185.0 {
                            dark += 1;
                            lowest = lowest.max(v - h);
                        }
                    } else if u > 1.5 && u < w - 1.5 && v > 1.5 && v < h - 1.5 {
                        changed += usize::from(g != f32::from(plain.get_pixel(i, j)[0]));
                    }
                }
                eprintln!(
                    "{what}: {} x {}, {dark} dark feeder pixels (to {lowest:.0} px below the \
                     card), {changed} card pixels changed",
                    grey.width(),
                    grey.height()
                );
                if dark as f32 > 2.0 * 1866.0 || changed > 0 {
                    bad.push(what);
                }
            }
        }
        assert!(
            bad.is_empty(),
            "dark feeder pixels or a changed card: {bad:?}"
        );
    }

    #[test]
    fn a_dark_bar_along_a_cards_trailing_edge_stays() {
        // a bar printed to the card's edge, 1 to 3 mm, with the dark band beyond it: the bar is
        // part of the card and comes out as scanned, whatever happens to the band (a thinner
        // one, with the band together no deeper than the band can be, is taken for it)
        for bar in [12.0f32, 18.0, 36.0] {
            for deg in [1.2f32, -0.9] {
                let what = format!("{bar} {deg}");
                let (card, img) = loose_card(deg, false, bar);
                let rgb = decode(&encode(&img)).unwrap();
                let p = paper_cut(&rgb).unwrap_or_else(|| panic!("{what}: not cut"));
                let found = find_paper(&encode(&img)).unwrap().unwrap();
                holds(&found, card, 2608.0);
                let grey = image::DynamicImage::ImageRgb8(crop_image(&rgb).unwrap()).to_luma8();
                let plain =
                    image::DynamicImage::ImageRgb8(cut_filled(&rgb, &p, Rgb([255, 255, 255])))
                        .to_luma8();
                let (cx, cy, w, h, deg) = card;
                let (s, c) = deg.to_radians().sin_cos();
                let (ps, pc) = p.angle.to_radians().sin_cos();
                let mut changed = 0;
                for (i, j, g) in grey.enumerate_pixels() {
                    let (pu, pv) = (
                        i as f32 + 0.5 - p.width / 2.0,
                        j as f32 + 0.5 - p.height / 2.0,
                    );
                    let (dx, dy) = (p.cx + pu * pc - pv * ps - cx, p.cy + pu * ps + pv * pc - cy);
                    let u = dx * c + dy * s + w / 2.0;
                    let v = -dx * s + dy * c + h / 2.0;
                    if u > 1.5 && u < w - 1.5 && v > 1.5 && v < h - 1.5 {
                        changed += usize::from(g[0] != plain.get_pixel(i, j)[0]);
                    }
                }
                assert_eq!(changed, 0, "{what}: the card changed");
            }
        }
    }

    #[test]
    fn a_printed_frame_near_faint_borders_is_not_taken_for_them() {
        // a card whose top and bottom border cannot be seen, with a printed frame 1.5 mm inside
        // its border all around: the cut must keep the strip outside the frame
        for deg in [0.0f32, 2.0] {
            let (cx, cy, w, h) = (1300.0f32, 410.0f32, 1004.0f32, 650.0f32);
            let (s, c) = deg.to_radians().sin_cos();
            let img = RgbImage::from_fn(2608, 832, |x, y| {
                let (dx, dy) = (x as f32 - cx, y as f32 - cy);
                let u = (dx * c + dy * s).abs();
                let v = (-dx * s + dy * c).abs();
                let inside = u <= w / 2.0 && v <= h / 2.0;
                let (fu, fv) = (w / 2.0 - 18.0 - u, h / 2.0 - 18.0 - v);
                let frame = fu > -1.5 && fv > -1.5 && (fu < 1.5 || fv < 1.5);
                let g = if inside && w / 2.0 - u < 2.5 {
                    185
                } else if inside && frame {
                    40
                } else if inside {
                    250
                } else {
                    236 + (x * 7 / 2608) as u8
                };
                Rgb([g, g, g])
            });
            let p = find_paper(&encode(&img)).unwrap().expect("card found");
            holds(&p, (cx, cy, w, h, deg), 2608.0);
        }
    }

    /// A torn-off till receipt at 300 dpi: about 80 mm wide, turned by `deg`, white thermal paper
    /// on the light feeder with a shadow ramp along both sides. Its top is torn (jagged, no
    /// straight edge, no shadow), its bottom is torn too and runs on to the very end of the scan.
    /// Monospace print over most of its width, a bold block (a logo) near the bottom.
    const RECEIPT: (f32, f32, f32) = (1180.0, 944.0, 1.5);

    fn torn_receipt(deg: f32) -> Vec<u8> {
        torn_receipt_in(deg, 2968)
    }

    /// [`torn_receipt`] in a scan `ih` pixels long.
    fn torn_receipt_in(deg: f32, ih: u32) -> Vec<u8> {
        let (cx, w, _) = RECEIPT;
        let iw = 2608u32;
        let cy = ih as f32 / 2.0;
        let (s, c) = deg.to_radians().sin_cos();
        let img = RgbImage::from_fn(iw, ih, |x, y| {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            let u = dx * c + dy * s + w / 2.0;
            let v = -dx * s + dy * c + cy;
            // the torn ends: jagged, a few millimetres up and down along the width
            let jag = |k: f32| 14.0 * (u / 23.0 + k).sin() + 9.0 * (u / 7.0 + 2.0 * k).sin();
            let top = 70.0 + jag(0.0);
            let bottom = ih as f32 - 10.0 + jag(1.3).abs() * 1.5;
            let feeder = 237.0 + 4.0 * x as f32 / iw as f32;
            let along = (top..bottom).contains(&v);
            let g = if along && (-28.0..0.0).contains(&u) {
                feeder - 40.0 * (28.0 + u) / 28.0
            } else if along && (w..w + 30.0).contains(&u) {
                205.0 + 36.0 * (u - w) / 30.0
            } else if !(0.0..w).contains(&u) || !along {
                feeder
            } else {
                let (row, col) = (v - 190.0, u - 50.0);
                // monospace: 42 columns of 20 px cells, 44 px line pitch, ink 14 x 26 px
                let print = (0.0..2650.0).contains(&row)
                    && (0.0..840.0).contains(&col)
                    && row % 44.0 < 26.0
                    && col % 20.0 < 14.0
                    && ((row / 44.0) as u32 * 7 + (col / 20.0) as u32 * 3) % 11 > 2;
                let logo = (2400.0..2600.0).contains(&row) && (120.0..760.0).contains(&col);
                if logo {
                    45.0
                } else if print {
                    35.0
                } else {
                    250.0
                }
            };
            let g = g.round() as u8;
            Rgb([g, g, g])
        });
        encode(&img)
    }

    #[test]
    fn a_torn_receipt_is_cut_to_its_sides() {
        let (cx, w, deg) = RECEIPT;
        let j = torn_receipt(deg);
        let p = find_paper(&j).unwrap().expect("receipt found");
        assert!((p.angle - deg).abs() < 0.3, "{p:?}");
        // the paper found is its width, centred on it, at most about 1 mm (12 px) too wide
        assert!(p.width >= w - 2.0 && p.width <= w + 12.0, "{p:?}");
        assert!((p.cx - cx).abs() < 8.0, "{p:?}");
        let (out, ow, oh) = crop_jpeg(&j).unwrap().unwrap();
        let m = 2.0 * MARGIN * 2608.0;
        assert!((ow as f32 - w - m).abs() <= 14.0, "{ow} x {oh}");
        // the full length of the scan: no margin added, and every scanned pixel of the paper
        // lies in the cut, also at the corner where the torn end runs out of the scan's last row
        assert!((2968..=2968 + 40).contains(&oh), "{ow} x {oh}");
        let (s, c) = deg.to_radians().sin_cos();
        let (ps, pc) = p.angle.to_radians().sin_cos();
        let y = 2967.0f32;
        for x in (0..2608).map(|x| x as f32) {
            let u = (x - cx) * c + (y - 1484.0) * s;
            if u.abs() > w / 2.0 {
                continue;
            }
            let (dx, dy) = (x - p.cx, y - p.cy);
            let pv = -dx * ps + dy * pc;
            assert!(pv.abs() <= p.height / 2.0 + 1.0, "{x} cut off: {p:?}");
        }
        // the receipt fills the middle, a little feeder is left at the sides
        let i = image::load_from_memory(&out).unwrap().to_luma8();
        let row = oh / 2;
        assert!(i.get_pixel(2, row)[0] < 246, "{:?}", i.get_pixel(2, row));
        assert!(
            i.get_pixel(ow - 3, row)[0] < 246,
            "{:?}",
            i.get_pixel(ow - 3, row)
        );
    }

    #[test]
    fn a_receipt_fed_far_askew_loses_nothing_where_it_runs_out_of_the_scan() {
        // turned beyond the first search, its corners about a centimetre outside the scan: it
        // was cut at the largest turn of that search and at its logo instead
        let (cx, w, _) = RECEIPT;
        // …and a longer one, the scan longer than 265 mm
        let turns = [-11.0f32, -8.0, -6.8, -6.3, 6.3, 6.8, 8.0, 11.0];
        let long = [-6.8f32, 6.8].map(|d| (d, 3400));
        for (deg, ih) in turns.map(|d| (d, 2968)).into_iter().chain(long) {
            let (cy, last) = (ih as f32 / 2.0, ih as f32 - 1.0);
            let rgb = decode(&torn_receipt_in(deg, ih)).unwrap();
            let p = paper_cut(&rgb).unwrap_or_else(|| panic!("{deg}: not cut"));
            assert!((p.angle - deg).abs() <= 0.3, "{deg}: {p:?}");
            assert!(p.width - w < 95.0, "{deg}: {p:?}");
            let (s, c) = deg.to_radians().sin_cos();
            let (ps, pc) = p.angle.to_radians().sin_cos();
            for y in [0.0f32, cy, last] {
                for x in (0..2608).map(|x| x as f32) {
                    if ((x - cx) * c + (y - cy) * s).abs() > w / 2.0 {
                        continue;
                    }
                    let (dx, dy) = (x - p.cx, y - p.cy);
                    let (u, v) = (dx * pc + dy * ps, -dx * ps + dy * pc);
                    assert!(
                        u.abs() <= p.width / 2.0 + 1.0 && v.abs() <= p.height / 2.0 + 1.0,
                        "{deg}: {x} {y} cut off: {p:?}"
                    );
                }
            }
        }
    }

    /// A punched A4 letter on grey recycled paper at 300 dpi (values measured on real scans): the
    /// paper as grey as the feeder or a little darker (the feeder gets lighter to the right), its
    /// side edges only a shadow line, the bright glow in front of its leading edge and no line
    /// there, a dark shadow under its trailing edge. Two punch holes near the left edge, where
    /// the feeder shows through, a short dark strip on the feeder at the top right corner, a few
    /// lines of print just below the top, the body text further down.
    fn punched_letter(deg: f32) -> ((f32, f32, f32, f32, f32), Vec<u8>) {
        let (iw, ih) = (2608u32, 3696u32);
        let (cx, cy, w, h) = (1300.0f32, 1840.0f32, 2480.0f32, 3508.0f32);
        let (s, c) = deg.to_radians().sin_cos();
        let img = RgbImage::from_fn(iw, ih, |x, y| {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            let u = dx * c + dy * s + w / 2.0;
            let v = -dx * s + dy * c + h / 2.0;
            let feeder = 241.0 + 4.0 * x as f32 / iw as f32;
            let along = (0.0..h + 16.0).contains(&v);
            let across = (-4.0..w + 4.0).contains(&u);
            let hole = [h / 2.0 - 472.0, h / 2.0 + 472.0]
                .iter()
                .map(|&hv| (u - 142.0).hypot(v - hv))
                .fold(f32::INFINITY, f32::min);
            // the shadow along a side: darkest right at the paper, fading out over 2 mm
            let side = (-u).max(u - w);
            let g = if along && (0.0..25.0).contains(&side) {
                205.0 + (feeder - 205.0) * side / 25.0
            } else if across && (h..h + 16.0).contains(&v) {
                85.0
            } else if across && (h + 16.0..h + 24.0).contains(&v) {
                200.0
            } else if (w - 190.0..w - 70.0).contains(&u) && (-14.0..-4.0).contains(&v) {
                // the dark strip at the corner
                60.0
            } else if (0.0..w).contains(&u) && (-46.0..0.0).contains(&v) {
                (255.0 - ((v + 26.0).abs() - 8.0).max(0.0) * 0.8).max(feeder)
            } else if !(0.0..w).contains(&u) || !(0.0..h).contains(&v) || hole < 31.0 {
                feeder
            } else if hole < 34.0 {
                215.0
            } else {
                // sender lines right below the top, then the body
                let head = (70.0..330.0).contains(&v)
                    && (v - 70.0) % 40.0 < 14.0
                    && (260.0..1500.0).contains(&u)
                    && u % 22.0 < 13.0;
                let body = (600.0..3000.0).contains(&v)
                    && (v - 600.0) % 60.0 < 18.0
                    && (230.0..2250.0).contains(&u)
                    && u % 26.0 < 16.0;
                if head || body { 50.0 } else { 240.0 }
            };
            let g = g.round() as u8;
            Rgb([g, g, g])
        });
        ((cx, cy, w, h, deg), encode(&img))
    }

    #[test]
    fn a_punched_letter_on_grey_paper_is_cut() {
        for deg in [-1.0f32, 0.8] {
            let (sheet, j) = punched_letter(deg);
            let p = find_paper(&j).unwrap().expect("letter found");
            assert!((p.angle - deg).abs() < 0.3, "{deg}: {p:?}");
            let (dw, dh) = holds(&p, sheet, 2608.0);
            // at most about 2 mm (24 px) larger than the sheet
            assert!(dw <= 24.0 && dh <= 24.0, "{deg}: {dw} {dh} {p:?}");
            assert!(crop_jpeg(&j).unwrap().is_some());
        }
    }

    /// The back of an A4 sheet at 300 dpi, turned by 1.5 degrees, centred at `cx` across: white
    /// paper only a little lighter than the feeder at the left and as light as it at the right
    /// (the feeder gets lighter to the right), shadow lines along both sides, the bright glow in
    /// front of the leading edge and no line there, a shadow under the trailing edge. Print only
    /// from the middle of the sheet down: rows of text and a ruled table below them. The first
    /// row is the outermost line found across, so the sides are first looked at below it.
    const EDGE_SHEET: (f32, f32, f32, f32) = (1844.0, 2480.0, 3508.0, 1.5);

    fn sheet_at_the_edge(cx: f32) -> ((f32, f32, f32, f32, f32), Vec<u8>) {
        let (cy, w, h, deg) = EDGE_SHEET;
        let (iw, ih) = (2608u32, 3688u32);
        let (s, c) = deg.to_radians().sin_cos();
        let img = RgbImage::from_fn(iw, ih, |x, y| {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            let u = dx * c + dy * s + w / 2.0;
            let v = -dx * s + dy * c + h / 2.0;
            let feeder = 241.0 + 4.0 * x as f32 / iw as f32;
            let along = (0.0..h + 16.0).contains(&v);
            let across = (-4.0..w + 4.0).contains(&u);
            let side = (-u).max(u - w);
            let g = if along && (0.0..25.0).contains(&side) {
                205.0 + (feeder - 205.0) * side / 25.0
            } else if across && (h..h + 16.0).contains(&v) {
                85.0
            } else if across && (h + 16.0..h + 24.0).contains(&v) {
                200.0
            } else if (0.0..w).contains(&u) && (-46.0..0.0).contains(&v) {
                (255.0 - ((v + 26.0).abs() - 8.0).max(0.0) * 0.8).max(feeder)
            } else if !(0.0..w).contains(&u) || !(0.0..h).contains(&v) {
                feeder
            } else {
                let text = (2100.0..2750.0).contains(&v)
                    && (v - 2100.0) % 60.0 < 18.0
                    && (230.0..2250.0).contains(&u)
                    && u % 26.0 < 16.0;
                let table = (2900.0..3303.0).contains(&v) && (230.0..2253.0).contains(&u);
                let rule = table
                    && ((v - 2900.0) % 100.0 < 3.0
                        || [230.0, 900.0, 1600.0, 2250.0]
                            .iter()
                            .any(|&r| (r..r + 3.0).contains(&u)));
                let cell = table
                    && (v - 2900.0) % 100.0 > 35.0
                    && (v - 2900.0) % 100.0 < 55.0
                    && (u - 230.0) % 670.0 > 40.0
                    && (u - 230.0) % 670.0 < 400.0
                    && u % 22.0 < 13.0;
                if text || rule || cell { 50.0 } else { 245.0 }
            };
            let g = g.round() as u8;
            Rgb([g, g, g])
        });
        ((cx, cy, w, h, deg), encode(&img))
    }

    #[test]
    fn a_sheet_close_to_the_scans_side_is_cut() {
        // its lower left corner right at the scan's left border (2 px inside), the left edge
        // about 4 mm (48 px) from it halfway down: next to the print, where the side is looked
        // at, the feeder beyond the left side lies off the scan
        let (sheet, j) = sheet_at_the_edge(1288.0);
        let p = find_paper(&j).unwrap().expect("sheet found");
        assert!((p.angle - 1.5).abs() < 0.3, "{p:?}");
        let (dw, dh) = holds(&p, sheet, 2608.0);
        // at most about 2 mm (24 px) larger than the sheet
        assert!(dw <= 24.0 && dh <= 24.0, "{dw} {dh} {p:?}");
        assert!(crop_jpeg(&j).unwrap().is_some());
        // the same at the right border
        let j = encode(&image::imageops::flip_horizontal(&decode(&j).unwrap()));
        let p = find_paper(&j).unwrap().expect("sheet found at the right");
        assert!((p.angle + 1.5).abs() < 0.3, "{p:?}");
        let (cx, cy, w, h, deg) = sheet;
        let (dw, dh) = holds(&p, (2608.0 - cx, cy, w, h, -deg), 2608.0);
        assert!(dw <= 24.0 && dh <= 24.0, "{dw} {dh} {p:?}");
    }

    #[test]
    fn the_same_sheet_sticking_out_at_the_side_is_cut_whole_or_left_alone() {
        // its lower left corner 1.3 mm out of the scan: cut, and all of the sheet lies in it
        let (sheet, j) = sheet_at_the_edge(1270.0);
        let p = find_paper(&j).unwrap().expect("sheet found");
        assert!((p.angle - 1.5).abs() < 0.3, "{p:?}");
        let (dw, dh) = holds(&p, sheet, 2608.0);
        assert!(dw <= 24.0 && dh <= 24.0, "{dw} {dh} {p:?}");
        // 4.7 and 11.5 mm out: no feeder shows beyond that side any more
        for cx in [1230.0f32, 1150.0] {
            let (_, j) = sheet_at_the_edge(cx);
            assert_eq!(find_paper(&j).unwrap(), None, "{cx}");
            assert_eq!(crop_jpeg(&j).unwrap(), None, "{cx}");
            let j = encode(&image::imageops::flip_horizontal(&decode(&j).unwrap()));
            assert_eq!(crop_jpeg(&j).unwrap(), None, "{cx} at the right");
        }
    }

    /// A letter `w` px wide (A4: 2480) and as long as A4 at 300 dpi, fed without the paper
    /// guides, lying against the left side of the feed: turned by `deg`, its leftmost corner
    /// `out` px beyond the scan's left border (negative: inside it), the feeder at the right and
    /// after the trailing edge. White paper a little lighter than the feeder, a shadow line along
    /// its right side, the bright glow in front of its leading edge and no line there, a shadow
    /// under its trailing edge. Print from 2 cm off the left edge: a letterhead, rows of text and
    /// a ruled table, the letterhead the outermost line across. Returns the sheet (centre, size,
    /// turn) and the scan, 2608 x 3704 px.
    fn sheet_against_side(deg: f32, out: f32, w: f32) -> ((f32, f32, f32, f32, f32), Vec<u8>) {
        sheet_against_side_on(deg, out, w, false)
    }

    /// [`sheet_against_side`], with `dark` ends as the device shows them under some sheets: no
    /// glow and no shadow line at either end, but a soft shadow from the paper down to the dark
    /// backing over 20 px, then a strip of the backing 18 px wide (1.5 mm), then the feeder.
    fn sheet_against_side_on(
        deg: f32,
        out: f32,
        w: f32,
        dark: bool,
    ) -> ((f32, f32, f32, f32, f32), Vec<u8>) {
        let (iw, ih) = (2608u32, 3704u32);
        let h = 3508.0f32;
        let (s, c) = deg.to_radians().sin_cos();
        let cx = -out + w / 2.0 * c + h / 2.0 * s.abs();
        let cy = 50.0 + w / 2.0 * s.abs() + h / 2.0 * c;
        let img = RgbImage::from_fn(iw, ih, |x, y| {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            let u = dx * c + dy * s + w / 2.0;
            let v = -dx * s + dy * c + h / 2.0;
            let feeder = 241.0 + 4.0 * x as f32 / iw as f32;
            let along = (0.0..h + 16.0).contains(&v);
            let across = (-4.0..w + 4.0).contains(&u);
            let side = (-u).max(u - w);
            // how far beyond the nearer end
            let beyond = (-v).max(v - h);
            let g = if along && (0.0..25.0).contains(&side) {
                205.0 + (feeder - 205.0) * side / 25.0
            } else if dark && across && (0.0..20.0).contains(&beyond) {
                248.0 - (248.0 - 60.0) * beyond / 20.0
            } else if dark && across && (20.0..38.0).contains(&beyond) {
                60.0
            } else if dark && across && beyond >= 0.0 {
                feeder
            } else if across && (h..h + 16.0).contains(&v) {
                85.0
            } else if across && (h + 16.0..h + 24.0).contains(&v) {
                200.0
            } else if (0.0..w).contains(&u) && (-46.0..0.0).contains(&v) {
                (255.0 - ((v + 26.0).abs() - 8.0).max(0.0) * 0.8).max(feeder)
            } else if !(0.0..w).contains(&u) || !(0.0..h).contains(&v) {
                feeder
            } else {
                let head = (150.0..260.0).contains(&v)
                    && (230.0..1100.0).contains(&u)
                    && (v - 150.0) % 40.0 < 22.0
                    && u % 24.0 < 15.0;
                let text = (700.0..2750.0).contains(&v)
                    && (v - 700.0) % 60.0 < 18.0
                    && (230.0..2250.0).contains(&u)
                    && u % 26.0 < 16.0;
                let table = (2900.0..3303.0).contains(&v) && (230.0..2253.0).contains(&u);
                let rule = table
                    && ((v - 2900.0) % 100.0 < 3.0
                        || [230.0, 900.0, 1600.0, 2250.0]
                            .iter()
                            .any(|&r| (r..r + 3.0).contains(&u)));
                if head || text || rule { 50.0 } else { 248.0 }
            };
            let g = g.round() as u8;
            Rgb([g, g, g])
        });
        ((cx, cy, w, h, deg), encode(&img))
    }

    /// The corners of a cut (the paper found plus the margin) in the scan, left to right.
    fn cut_corners(p: &Paper) -> [(f32, f32); 4] {
        let (s, c) = p.angle.to_radians().sin_cos();
        let mut out = [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)].map(|(a, b)| {
            let (u, v) = (a * p.width / 2.0, b * p.height / 2.0);
            (p.cx + u * c - v * s, p.cy + u * s + v * c)
        });
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out
    }

    /// Checks the cut `p` (see [`paper_cut`]) of a sheet lying against the left side of a scan
    /// `scan_w` px wide (`sheet` as [`sheet_against_side`] gives it): the cut reaches exactly to
    /// the scan's left border, holds all of the sheet that was scanned and is at most about 2 mm
    /// (24 px) wider and longer than that with its margin.
    fn assert_cut_at_left(
        p: Paper,
        scan_w: f32,
        (cx, cy, w, h, deg): (f32, f32, f32, f32, f32),
        what: &str,
    ) {
        assert!(p.angle.abs() < STRAIGHT, "{what}: {p:?}");
        let corners = cut_corners(&p);
        // exactly at the border where the border lies furthest in (a cut turned a little
        // reaches a few pixels beyond it at the other end): not into the scan
        let inner = corners[0].0.max(corners[1].0);
        assert!(inner.abs() <= 1.0, "{what}: {corners:?}");
        assert!(
            corners[0].0.min(corners[1].0) >= -10.0,
            "{what}: {corners:?}"
        );
        let m = STRAIGHT_MARGIN * scan_w;
        let (s, c) = deg.to_radians().sin_cos();
        let (ps, pc) = p.angle.to_radians().sin_cos();
        let mut right = 0f32;
        for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            let (u, v) = (a * w / 2.0, b * h / 2.0);
            // what of the sheet was scanned
            let x = (cx + u * c - v * s).max(0.0);
            let y = cy + u * s + v * c;
            right = right.max(x);
            let (dx, dy) = (x - p.cx, y - p.cy);
            let (pu, pv) = (dx * pc + dy * ps, -dx * ps + dy * pc);
            assert!(
                pu.abs() <= p.width / 2.0 + 1.0 && pv.abs() <= p.height / 2.0 + 1.0,
                "{what}: corner {a},{b} cut off: {p:?}"
            );
        }
        assert!(
            p.width - right <= 24.0 + m,
            "{what}: {} wider: {p:?}",
            p.width - right
        );
        assert!(
            p.height - h <= 24.0 + 2.0 * m,
            "{what}: {} longer: {p:?}",
            p.height - h
        );
    }

    #[test]
    fn a_sheet_lying_against_a_side_of_the_scan_is_cut_on_its_other_three() {
        // straight along the side of the feed: 1 mm inside the border, right at it, and 0.5 and
        // 2 mm beyond it. The letterhead and the text column 2 cm in are no edges.
        for out in [-12.0f32, 0.0, 6.0, 24.0] {
            let (sheet, j) = sheet_against_side(0.0, out, 2480.0);
            let rgb = decode(&j).unwrap();
            let p = paper_cut(&rgb).unwrap_or_else(|| panic!("left {out}: not cut"));
            assert_cut_at_left(p, 2608.0, sheet, &format!("left {out}"));
            // the same at the right border, its cut mirrored back
            let flipped = image::imageops::flip_horizontal(&rgb);
            let p = paper_cut(&decode(&encode(&flipped)).unwrap())
                .unwrap_or_else(|| panic!("right {out}: not cut"));
            let back = Paper {
                angle: -p.angle,
                cx: 2608.0 - p.cx,
                ..p
            };
            assert_cut_at_left(back, 2608.0, sheet, &format!("right {out}"));
            // and the cut-out keeps the paper's size
            let (_, cw, ch) = crop_jpeg(&j).unwrap().expect("cut");
            assert!(
                cw as f32 >= 2480.0 - out.max(0.0) && ch as f32 >= 3508.0,
                "{cw} x {ch}"
            );
        }
    }

    #[test]
    fn a_sheet_lying_against_a_side_keeps_no_dark_bar_at_its_ends() {
        // the soft shadow at each end runs into a strip of the dark backing: the cut ends at the
        // paper, at most about 1 mm (12 px) of shadow stays, and nothing of the paper goes
        for out in [0.0f32, 6.0] {
            let (_, j) = sheet_against_side_on(0.0, out, 2480.0, true);
            let rgb = decode(&j).unwrap();
            for (side, rgb) in [
                ("left", rgb.clone()),
                ("right", image::imageops::flip_horizontal(&rgb)),
            ] {
                let cut = crop_image(&rgb).unwrap_or_else(|| panic!("{side} {out}: not cut"));
                let (cw, ch) = cut.dimensions();
                let what = format!("{side} {out}: {cw} x {ch}");
                assert!((3508..=3508 + 2 * 12).contains(&ch), "{what}");
                let grey = image::DynamicImage::ImageRgb8(cut).to_luma8();
                // the median of a row of the cut (its middle 80 %: the page's margins at the
                // ends hold no print)
                let row = |y: u32| {
                    let mut g: Vec<f32> = (cw / 10..cw * 9 / 10)
                        .map(|x| f32::from(grey.get_pixel(x, y)[0]))
                        .collect();
                    g.sort_by(f32::total_cmp);
                    g[g.len() / 2]
                };
                // plain paper 50 to 90 px from each end
                let paper = |ys: &mut dyn Iterator<Item = u32>| {
                    let mut g: Vec<f32> = ys.map(row).collect();
                    g.sort_by(f32::total_cmp);
                    g[g.len() / 2]
                };
                let top = paper(&mut (50..90));
                let bottom = paper(&mut (ch - 90..ch - 50));
                for d in 12..90 {
                    assert!(
                        row(d) >= top - 6.0,
                        "{what}: row {d} from the top {}",
                        row(d)
                    );
                    let y = ch - 1 - d;
                    assert!(
                        row(y) >= bottom - 6.0,
                        "{what}: row {d} from the bottom {}",
                        row(y)
                    );
                }
            }
        }
    }

    #[test]
    fn a_turned_sheet_with_a_corner_at_a_side_of_the_scan_is_cut() {
        // 1.5 degrees, its corner 1 mm inside the border or right at it
        for (deg, out) in [(1.5f32, -12.0f32), (1.5, 0.0), (-1.5, -12.0), (-1.5, 0.0)] {
            let (sheet, j) = sheet_against_side(deg, out, 2480.0);
            let p = find_paper(&j)
                .unwrap()
                .unwrap_or_else(|| panic!("{deg} {out}"));
            assert!((p.angle - deg).abs() < 0.3, "{deg} {out}: {p:?}");
            let (dw, dh) = holds(&p, sheet, 2608.0);
            assert!(dw <= 24.0 && dh <= 24.0, "{deg} {out}: {dw} {dh} {p:?}");
            let j = encode(&image::imageops::flip_horizontal(&decode(&j).unwrap()));
            let p = find_paper(&j)
                .unwrap()
                .unwrap_or_else(|| panic!("{deg} {out} right"));
            let (cx, cy, w, h, _) = sheet;
            let (dw, dh) = holds(&p, (2608.0 - cx, cy, w, h, -deg), 2608.0);
            assert!(
                dw <= 24.0 && dh <= 24.0,
                "{deg} {out} right: {dw} {dh} {p:?}"
            );
        }
    }

    #[test]
    fn a_sheet_running_off_a_side_of_the_scan_turned_or_too_wide_is_left_alone() {
        // turned: where its side leaves the scan cannot be told. Before, the text column 2 cm
        // in was taken for its edge.
        for (deg, out, w) in [
            (0.6f32, 24.0f32, 2480.0f32),
            (1.0, 24.0, 2480.0),
            (-1.0, 24.0, 2480.0),
            // wider than the scan: no feeder at either side
            (0.0, 46.0, 2700.0),
        ] {
            let (_, j) = sheet_against_side(deg, out, w);
            let rgb = decode(&j).unwrap();
            assert_eq!(paper_cut(&rgb), None, "{deg} {out} {w}");
            let flipped = image::imageops::flip_horizontal(&rgb);
            let rgb = decode(&encode(&flipped)).unwrap();
            assert_eq!(paper_cut(&rgb), None, "{deg} {out} {w} at the right");
        }
    }
    /// The nearly empty back of a punched A4 letter at 300 dpi, turned by `deg` (values measured
    /// on real scans): white paper about 2.5 steps lighter than the feeder at the left and a
    /// little darker than it at the right (the feeder gets lighter to the right), about 5 mm from
    /// both sides of the scan, shadow lines along its sides, the bright glow in front of its
    /// leading edge and no line there, a faint dip a few millimetres into the paper, a shadow
    /// under its trailing edge and a light band after that. On it only two punch holes, a small
    /// square code near the left edge, a short column of print near the right edge and the
    /// front's print shining through. The trailing edge is the only line across. Centred at `cx`
    /// across.
    fn nearly_empty_back(cx: f32, deg: f32) -> ((f32, f32, f32, f32, f32), Vec<u8>) {
        let (iw, ih) = (2608u32, 3696u32);
        let (cy, w, h) = (1834.0f32, 2480.0f32, 3508.0f32);
        let (s, c) = deg.to_radians().sin_cos();
        let img = RgbImage::from_fn(iw, ih, |x, y| {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            let u = dx * c + dy * s + w / 2.0;
            let v = -dx * s + dy * c + h / 2.0;
            let feeder = 242.5 + 3.5 * x as f32 / iw as f32;
            let along = (0.0..h + 16.0).contains(&v);
            let across = (-4.0..w + 4.0).contains(&u);
            let hole = [h / 2.0 - 472.0, h / 2.0 + 472.0]
                .iter()
                .map(|&hv| (u - 142.0).hypot(v - hv))
                .fold(f32::INFINITY, f32::min);
            let side = (-u).max(u - w);
            let g = if along && (0.0..25.0).contains(&side) {
                205.0 + (feeder - 205.0) * side / 25.0
            } else if across && (h..h + 12.0).contains(&v) {
                94.0
            } else if across && (h + 12.0..h + 20.0).contains(&v) {
                190.0
            } else if across && (h + 20.0..h + 50.0).contains(&v) {
                248.0
            } else if (0.0..w).contains(&u) && (-46.0..0.0).contains(&v) {
                (255.0 - ((v + 26.0).abs() - 8.0).max(0.0) * 0.8).max(feeder)
            } else if !(0.0..w).contains(&u) || !(0.0..h).contains(&v) || hole < 31.0 {
                feeder
            } else if hole < 34.0 {
                215.0
            } else {
                // a square code of 4 px modules, 18 x 18 of them
                let (qu, qv) = (u - 150.0, v - 3000.0);
                let code = (0.0..72.0).contains(&qu)
                    && (0.0..72.0).contains(&qv)
                    && ((qu / 4.0) as u32 * 7 + (qv / 4.0) as u32 * 13) % 5 < 2;
                // about 15 characters running down the page
                let (lu, lv) = (u - (w - 130.0), v - 2400.0);
                let column = (0.0..16.0).contains(&lu)
                    && (0.0..330.0).contains(&lv)
                    && lv % 22.0 < 15.0
                    && (lv / 22.0) as u32 != 9;
                // the front's print shining through
                let through = (500.0..3000.0).contains(&v)
                    && (v - 500.0) % 60.0 < 18.0
                    && (230.0..2250.0).contains(&u)
                    && u % 26.0 < 16.0;
                if code || column {
                    40.0
                } else if through {
                    238.0
                } else if (20.0..40.0).contains(&v) {
                    243.0
                } else {
                    245.0
                }
            };
            let g = g.round() as u8;
            Rgb([g, g, g])
        });
        ((cx, cy, w, h, deg), encode(&img))
    }

    #[test]
    fn a_nearly_empty_back_is_cut_by_its_sides_and_trailing_edge() {
        for deg in [0.0f32, 0.8, -1.2] {
            let (sheet, j) = nearly_empty_back(1304.0, deg);
            let p = find_paper(&j).unwrap().expect("back found");
            assert!((p.angle - deg).abs() < 0.3, "{deg}: {p:?}");
            let (dw, dh) = holds(&p, sheet, 2608.0);
            // at most about 2 mm (24 px) larger than the sheet
            assert!(dw <= 24.0 && dh <= 24.0, "{deg}: {dw} {dh} {p:?}");
            assert!(crop_jpeg(&j).unwrap().is_some());
        }
    }

    #[test]
    fn the_same_back_sticking_out_at_the_side_is_left_alone() {
        // its left edge 0.8 and 7.6 mm out of the scan, straight and turned
        for (cx, deg) in [
            (1230.0f32, 0.0f32),
            (1150.0, 0.0),
            (1230.0, 0.8),
            (1150.0, -1.2),
        ] {
            let (_, j) = nearly_empty_back(cx, deg);
            assert_eq!(crop_jpeg(&j).unwrap(), None, "{cx} {deg}");
            let j = encode(&image::imageops::flip_horizontal(&decode(&j).unwrap()));
            assert_eq!(crop_jpeg(&j).unwrap(), None, "{cx} {deg} at the right");
        }
    }

    /// An A4 letter on grey recycled paper as the iX1600 scans it at 300 dpi (made up after a
    /// real scan): the paper about 20 steps darker than the feeder, shadow ramps along its sides
    /// (darkest at the paper), the bright glow in front of its leading edge, a dark shadow line
    /// under its trailing edge and a light band after it. A sender block, rows of text and a
    /// table, the last print 4 mm above the trailing edge. Turned by `deg` around `cx` across.
    /// Returns the sheet (centre, size, turn) and the scan, 2608 x 3696 px.
    fn grey_letter(deg: f32, cx: f32) -> ((f32, f32, f32, f32, f32), RgbImage) {
        grey_letter_with(deg, cx, 48.0, 222.0)
    }

    /// [`grey_letter`] with the last print `foot` px before the trailing edge, on paper of grey
    /// `paper` (its side shadows 19 darker, at most 205).
    fn grey_letter_with(
        deg: f32,
        cx: f32,
        foot: f32,
        paper: f32,
    ) -> ((f32, f32, f32, f32, f32), RgbImage) {
        grey_letter_shaded(deg, cx, foot, paper, (paper - 19.0).min(205.0))
    }

    /// [`grey_letter_with`] with the side shadows as dark as `shadow` at the paper (the real
    /// letter fed with the paper guides: about 192 on paper of 226).
    fn grey_letter_shaded(
        deg: f32,
        cx: f32,
        foot: f32,
        paper: f32,
        shadow: f32,
    ) -> ((f32, f32, f32, f32, f32), RgbImage) {
        let ramp = 25.0;
        let (iw, ih) = (2608u32, 3696u32);
        let (cy, w, h) = (1840.0f32, 2480.0f32, 3508.0f32);
        let (s, c) = deg.to_radians().sin_cos();
        let img = RgbImage::from_fn(iw, ih, |x, y| {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let u = dx * c + dy * s + w / 2.0;
            let v = -dx * s + dy * c + h / 2.0;
            let feeder = 241.0 + 4.0 * x as f32 / iw as f32;
            let along = (0.0..h).contains(&v);
            let across = (-4.0..w + 4.0).contains(&u);
            let side = (-u).max(u - w);
            let g = if along && (0.0..ramp).contains(&side) {
                shadow + (feeder - shadow) * side / ramp
            } else if across && (h..h + 12.0).contains(&v) {
                80.0
            } else if across && (h + 12.0..h + 20.0).contains(&v) {
                80.0 + (feeder - 80.0) * (v - h - 12.0) / 8.0
            } else if (0.0..w).contains(&u) && (-40.0..0.0).contains(&v) {
                (255.0 - ((v + 20.0).abs() - 6.0).max(0.0) * 0.8).max(feeder)
            } else if !(0.0..w).contains(&u) || !(0.0..h).contains(&v) {
                feeder
            } else {
                let head = (200.0..520.0).contains(&v)
                    && (v - 200.0) % 45.0 < 15.0
                    && (230.0..1300.0).contains(&u)
                    && u % 22.0 < 13.0;
                let body = (800.0..2600.0).contains(&v)
                    && (v - 800.0) % 60.0 < 18.0
                    && (230.0..2250.0).contains(&u)
                    && u % 26.0 < 16.0;
                let table = (2800.0..3300.0).contains(&v) && (230.0..2253.0).contains(&u);
                let rule = table && ((v - 2800.0) % 100.0 < 3.0 || u < 233.0 || u > 2250.0);
                let foot = (h - foot - 42.0..h - foot).contains(&v)
                    && (230.0..1800.0).contains(&u)
                    && u % 20.0 < 11.0;
                if head || body || rule || foot {
                    50.0
                } else {
                    paper
                }
            };
            let g = g.round() as u8;
            Rgb([g, g, g])
        });
        ((cx, cy, w, h, deg), img)
    }

    /// A letter (A4, 300 dpi) whose trailing edge is not square to its sides: slanted by
    /// `slant` degrees (the sheet cut off askew, or turned while fed), its sides and print
    /// turned by `deg`. Paper of grey `paper`, side shadows, the glow before the leading edge,
    /// under the trailing edge a dark line 10 px thick (darkest at the paper) fading out over
    /// 12 px. The last line of print lies `foot` px from where the trailing edge comes closest;
    /// with `near` also a short line 1 mm from the edge there. Returns the sheet's centre, size,
    /// turn and slant, and the scan.
    fn slanted_letter(
        paper: f32,
        deg: f32,
        slant: f32,
        foot: f32,
        near: bool,
    ) -> ((f32, f32, f32, f32, f32, f32), RgbImage) {
        slanted_letter_at(paper, deg, slant, foot, near, 1304.0)
    }

    /// [`slanted_letter`] with its centre at `cx` across.
    fn slanted_letter_at(
        paper: f32,
        deg: f32,
        slant: f32,
        foot: f32,
        near: bool,
        cx: f32,
    ) -> ((f32, f32, f32, f32, f32, f32), RgbImage) {
        let (iw, ih) = (2608u32, 3696u32);
        let (cy, w, h) = (1830.0f32, 2480.0f32, 3508.0f32);
        let (s, c) = deg.to_radians().sin_cos();
        let tilt = slant.to_radians().tan();
        let end = |u: f32| h + (u - w / 2.0) * tilt;
        let closest = h - w / 2.0 * tilt.abs();
        // where the edge comes closest: the end of the near line there
        let near_u = if tilt > 0.0 {
            60.0..360.0
        } else {
            w - 360.0..w - 60.0
        };
        let near_end = end(near_u.start).min(end(near_u.end)) - 12.0;
        let img = RgbImage::from_fn(iw, ih, |x, y| {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let u = dx * c + dy * s + w / 2.0;
            let v = -dx * s + dy * c + h / 2.0;
            let feeder = 241.0 + 4.0 * x as f32 / iw as f32;
            let beyond = v - end(u);
            let along = v >= 0.0 && beyond < 0.0;
            let across = (-4.0..w + 4.0).contains(&u);
            let side = (-u).max(u - w);
            let shadow = (paper - 19.0).min(205.0);
            let g = if along && (0.0..25.0).contains(&side) {
                shadow + (feeder - shadow) * side / 25.0
            } else if across && (0.0..10.0).contains(&beyond) {
                72.0 + 2.0 * beyond
            } else if across && (10.0..22.0).contains(&beyond) {
                92.0 + (feeder - 92.0) * (beyond - 10.0) / 12.0
            } else if (0.0..w).contains(&u) && (-40.0..0.0).contains(&v) {
                (255.0 - ((v + 20.0).abs() - 6.0).max(0.0) * 0.8).max(feeder)
            } else if !(0.0..w).contains(&u) || !along {
                feeder
            } else {
                let body = (300.0..2600.0).contains(&v)
                    && (v - 300.0) % 60.0 < 18.0
                    && (230.0..2250.0).contains(&u)
                    && u % 26.0 < 16.0;
                let last = (closest - foot - 30.0..closest - foot).contains(&v)
                    && (230.0..2250.0).contains(&u)
                    && u % 20.0 < 11.0;
                let close = near
                    && near_u.contains(&u)
                    && (near_end - 24.0..near_end).contains(&v)
                    && u % 18.0 < 10.0;
                if body || last || close {
                    45.0
                } else if v < 3.0 {
                    // the faint dip where the paper starts behind the glow
                    paper - 6.0
                } else {
                    paper
                }
            };
            let g = g.round() as u8;
            Rgb([g, g, g])
        });
        ((cx, cy, w, h, deg, slant), img)
    }

    /// What [`crop_or_clear`] does to a [`slanted_letter`]: pixels of the sheet (more than
    /// 1.5 px in from its edges) changed, pixels of its print cut off, and dark pixels (darker
    /// than 150) of the line under its trailing edge (2 px or more past it, but for the last
    /// 1 mm at each end) that are left.
    fn slanted_result(
        rgb: &RgbImage,
        sheet: (f32, f32, f32, f32, f32, f32),
    ) -> (usize, usize, usize) {
        let (cropped, place) = crop_or_clear_planned(rgb);
        slanted_by(rgb, sheet, cropped, place)
    }

    /// [`slanted_result`] with what [`crop_or_clear_planned`] made of `rgb`.
    fn slanted_by(
        rgb: &RgbImage,
        (cx, cy, w, h, deg, slant): (f32, f32, f32, f32, f32, f32),
        cropped: Cropped,
        place: Option<Paper>,
    ) -> (usize, usize, usize) {
        let (s, c) = deg.to_radians().sin_cos();
        let tilt = slant.to_radians().tan();
        let frame = |x: f32, y: f32| {
            let (dx, dy) = (x - cx, y - cy);
            let (u, v) = (dx * c + dy * s + w / 2.0, -dx * s + dy * c + h / 2.0);
            (u, v, v - (h + (u - w / 2.0) * tilt))
        };
        let on = |u: f32, v: f32, beyond: f32| u > 1.5 && u < w - 1.5 && v > 1.5 && beyond < -1.5;
        // (the last 1 mm at each end, the corners, are left out)
        let line =
            |u: f32, beyond: f32| (12.0..w - 12.0).contains(&u) && (2.0..22.0).contains(&beyond);
        let luma = |p: &Rgb<u8>| image::Pixel::to_luma(p)[0];
        let (mut painted, mut cut_off, mut left) = (0, 0, 0);
        match cropped {
            Cropped::Cut(out) => {
                let p = place.unwrap();
                let plain = cut_filled(rgb, &p, Rgb([255, 255, 255]));
                let (ps, pc) = p.angle.to_radians().sin_cos();
                for (i, j, px) in out.enumerate_pixels() {
                    let (a, b) = (
                        i as f32 + 0.5 - p.width / 2.0,
                        j as f32 + 0.5 - p.height / 2.0,
                    );
                    let (u, v, beyond) = frame(p.cx + a * pc - b * ps, p.cy + a * ps + b * pc);
                    if on(u, v, beyond) && px != plain.get_pixel(i, j) {
                        painted += 1;
                    }
                    if line(u, beyond) && luma(px) < 150 {
                        left += 1;
                    }
                }
                for (x, y, px) in rgb.enumerate_pixels() {
                    let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                    let (u, v, beyond) = frame(fx, fy);
                    if luma(px) < 128 && on(u, v, beyond) {
                        let (dx, dy) = (fx - p.cx, fy - p.cy);
                        let (a, b) = (dx * pc + dy * ps, -dx * ps + dy * pc);
                        if a.abs() > p.width / 2.0 - 0.5 || b.abs() > p.height / 2.0 - 0.5 {
                            cut_off += 1;
                        }
                    }
                }
            }
            other => {
                let out = match other {
                    Cropped::Cleared(out) => out,
                    _ => rgb.clone(),
                };
                for (x, y, px) in out.enumerate_pixels() {
                    let (u, v, beyond) = frame(x as f32 + 0.5, y as f32 + 0.5);
                    if on(u, v, beyond) && px != rgb.get_pixel(x, y) {
                        painted += 1;
                    }
                    if line(u, beyond) && luma(px) < 150 {
                        left += 1;
                    }
                }
            }
        }
        (painted, cut_off, left)
    }

    #[test]
    fn a_letter_with_a_slanted_trailing_edge_keeps_no_line() {
        // white and grey paper, the trailing edge slanted 0.4 to 1.9 degrees against the sides
        // (both ways), print 5 or 15 mm from it where it comes closest: no line is left under
        // it, nothing of the sheet is painted and none of its print cut off
        let mut cases = Vec::new();
        for paper in [250.0f32, 222.0] {
            for slant in [0.4f32, -0.4, 0.8, -0.8, 1.2, -1.2, 1.9, -1.9] {
                for foot in [59.0f32, 177.0] {
                    cases.push((paper, slant, foot));
                }
            }
        }
        let bad = std::sync::Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            for &(paper, slant, foot) in &cases {
                let bad = &bad;
                scope.spawn(move || {
                    let (sheet, img) = slanted_letter(paper, 0.0, slant, foot, false);
                    let rgb = decode(&encode(&img)).unwrap();
                    let (cropped, place) = crop_or_clear_planned(&rgb);
                    let kind = match &cropped {
                        Cropped::Cut(c) => format!("cut {}x{}", c.width(), c.height()),
                        Cropped::Cleared(_) => "cleared".into(),
                        Cropped::Whole => "whole".into(),
                    };
                    let r = slanted_by(&rgb, sheet, cropped, place);
                    eprintln!("{paper} {slant} {foot}: {kind} {r:?}");
                    if r != (0, 0, 0) {
                        bad.lock().unwrap().push((paper, slant, foot, kind, r));
                    }
                });
            }
        });
        let bad = bad.into_inner().unwrap();
        assert!(bad.is_empty(), "{} of {}: {bad:?}", bad.len(), cases.len());
    }

    /// [`slanted_letter`] as a letter that was folded and handled looks on the device: the paper
    /// up to 16 steps darker over the last 30 px before its trailing edge, that edge wavy (up to
    /// 4 px further out), the line under it 8 px at 100 and then a ramp of 16 px, and light grey
    /// specks of 3 px in the paper 8 px in from every edge.
    fn handled_letter(
        paper: f32,
        deg: f32,
        slant: f32,
        near: bool,
    ) -> ((f32, f32, f32, f32, f32, f32), RgbImage) {
        handled_letter_at(paper, deg, slant, near, 1304.0)
    }

    /// [`handled_letter`] with its centre at `cx` across.
    fn handled_letter_at(
        paper: f32,
        deg: f32,
        slant: f32,
        near: bool,
        cx: f32,
    ) -> ((f32, f32, f32, f32, f32, f32), RgbImage) {
        waved_letter(paper, deg, slant, near, cx, (2.0, 180.0))
    }

    /// [`handled_letter_at`] with waves of `wave` (their height in px, and the length of one
    /// divided by 2 pi).
    fn waved_letter(
        paper: f32,
        deg: f32,
        slant: f32,
        near: bool,
        cx: f32,
        wave: (f32, f32),
    ) -> ((f32, f32, f32, f32, f32, f32), RgbImage) {
        let (sheet, mut img) = slanted_letter_at(paper, deg, slant, 177.0, near, cx);
        let (cx, cy, w, h, ..) = sheet;
        let (s, c) = deg.to_radians().sin_cos();
        let tilt = slant.to_radians().tan();
        let speck = |along: f32, inside: f32| {
            (8.0..11.0).contains(&inside) && (along + 250.0).rem_euclid(500.0) < 3.0
        };
        for (x, y, px) in img.enumerate_pixels_mut() {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let u = dx * c + dy * s + w / 2.0;
            let v = -dx * s + dy * c + h / 2.0;
            if !(0.0..w).contains(&u) || v < 0.0 {
                continue;
            }
            // (past the straight end the letter's own line lies, under the paper of a wave)
            let straight = v - (h + (u - w / 2.0) * tilt);
            let beyond = straight - wave.0 - wave.0 * (u / wave.1).sin();
            let old = f32::from(px[0]);
            let g = if (0.0..8.0).contains(&beyond) {
                100.0
            } else if (8.0..24.0).contains(&beyond) {
                120.0 + 116.0 * (beyond - 8.0) / 16.0
            } else if beyond >= 0.0 {
                old
            } else if speck(u, v) || speck(u, -beyond) || speck(v, u) || speck(v, w - u) {
                old.min(paper - 45.0)
            } else if beyond > -30.0 && (old >= paper - 7.0 || beyond > -5.0 || straight > -1.0) {
                paper - 16.0 * (1.0 + beyond / 30.0)
            } else {
                old
            };
            let g = g.round() as u8;
            *px = Rgb([g, g, g]);
        }
        (sheet, img)
    }

    #[test]
    fn a_folded_and_handled_letter_keeps_no_line() {
        for (paper, deg, slant, near) in [
            (245.0f32, 0.0f32, 0.0f32, false),
            (245.0, -0.6, 0.0, false),
            (245.0, 0.0, 0.8, false),
            (245.0, 0.4, 0.3, true),
            (250.0, 0.4, 0.3, false),
        ] {
            let what = format!("{paper} {deg} {slant} {near}");
            let (sheet, img) = handled_letter(paper, deg, slant, near);
            let rgb = decode(&encode(&img)).unwrap();
            let (painted, cut_off, left) = slanted_result(&rgb, sheet);
            assert_eq!((painted, cut_off), (0, 0), "{what}");
            // where the wavy edge lies further in than the straight line through it, up to 2 px
            // of the line stay (11 px of it are dark in every column)
            assert!(left < 2480 * 3 / 2, "{what}: {left} left");
        }
    }

    #[test]
    fn a_letter_with_a_wavy_end_keeps_no_piece_of_the_line() {
        // the end's edge waves by up to 8 px: where it lies further in than the straight line
        // through it, the shadow line goes as well. Nothing of the paper does, also not a mark
        // printed right at that edge, which runs into the shadow
        let mut cases = Vec::new();
        for wave in [(2.0f32, 180.0f32), (3.0, 120.0), (4.0, 180.0), (4.0, 80.0)] {
            for (deg, slant) in [(0.0f32, 0.0f32), (-0.6, 0.0), (0.4, 0.3)] {
                for mark in [None, Some(700.0f32), Some(1130.0), Some(1500.0)] {
                    cases.push((wave, deg, slant, mark));
                }
            }
        }
        let bad = std::sync::Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            for part in cases.chunks(cases.len().div_ceil(6)) {
                let bad = &bad;
                scope.spawn(move || {
                    for &(wave, deg, slant, mark) in part {
                        let (sheet, mut img) = waved_letter(245.0, deg, slant, false, 1304.0, wave);
                        let (cx, cy, w, h, ..) = sheet;
                        let (s, c) = deg.to_radians().sin_cos();
                        // where a point lies along the end, and how far past the paper's edge
                        let place = |x: f32, y: f32| {
                            let (dx, dy) = (x - cx, y - cy);
                            let (u, v) = (dx * c + dy * s + w / 2.0, -dx * s + dy * c + h / 2.0);
                            let end = h + (u - w / 2.0) * slant.to_radians().tan();
                            (u, v - end - wave.0 - wave.0 * (u / wave.1).sin())
                        };
                        for (x, y, px) in img.enumerate_pixels_mut() {
                            let (u, past) = place(x as f32 + 0.5, y as f32 + 0.5);
                            if mark.is_some_and(|m| (u - m).abs() < 40.0)
                                && (-8.0..0.0).contains(&past)
                            {
                                *px = Rgb([40, 40, 40]);
                            }
                        }
                        let rgb = decode(&encode(&img)).unwrap();
                        let (cropped, p) = crop_or_clear_planned(&rgb);
                        let (Cropped::Cut(out), Some(p)) = (&cropped, &p) else {
                            panic!("{wave:?} {deg} {slant} {mark:?}: not cut");
                        };
                        let plain = cut_filled(&rgb, p, Rgb([255, 255, 255]));
                        let (ps, pc) = p.angle.to_radians().sin_cos();
                        let mut painted = 0;
                        for (i, j, px) in out.enumerate_pixels() {
                            let a = i as f32 + 0.5 - p.width / 2.0;
                            let b = j as f32 + 0.5 - p.height / 2.0;
                            let (u, past) = place(p.cx + a * pc - b * ps, p.cy + a * ps + b * pc);
                            let on =
                                (1.5..w - 1.5).contains(&u) && (-h / 2.0..-1.5).contains(&past);
                            painted += usize::from(on && px != plain.get_pixel(i, j));
                        }
                        let (_, cut_off, left) = slanted_result(&rgb, sheet);
                        // beside a mark the line keeps its margin
                        if painted > 0 || cut_off > 0 || (mark.is_none() && left > 2000) {
                            let case = (wave, deg, slant, mark);
                            bad.lock().unwrap().push((case, painted, cut_off, left));
                        }
                    }
                });
            }
        });
        let bad = bad.into_inner().unwrap();
        assert!(bad.is_empty(), "{} of {}: {bad:#?}", bad.len(), cases.len());
    }

    #[test]
    fn a_grey_letter_almost_like_the_feeder_is_not_cut_at_its_text() {
        // paper 5 to 11 darker than the feeder: the shadows along its sides are too faint for
        // the first look, and past the edge of its text the paper is as light as before it. In
        // the middle and shifted sideways, its trailing edge square and slanted: none of its
        // print is cut off and nothing of it painted
        let mut cases = Vec::new();
        for handled in [false, true] {
            for paper in [234.0f32, 236.0, 238.0] {
                for (deg, slant) in [(0.0f32, 0.0f32), (0.0, -0.6), (-0.6, 0.6), (0.6, 1.2)] {
                    for cx in [1264.0f32, 1304.0, 1344.0] {
                        cases.push((handled, paper, deg, slant, cx));
                    }
                }
            }
        }
        let bad = std::sync::Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            for part in cases.chunks(cases.len().div_ceil(6)) {
                let bad = &bad;
                scope.spawn(move || {
                    for &(handled, paper, deg, slant, cx) in part {
                        let (sheet, img) = if handled {
                            handled_letter_at(paper, deg, slant, false, cx)
                        } else {
                            slanted_letter_at(paper, deg, slant, 177.0, false, cx)
                        };
                        let rgb = decode(&encode(&img)).unwrap();
                        let (painted, cut_off, _) = slanted_result(&rgb, sheet);
                        if (painted, cut_off) != (0, 0) {
                            let case = (handled, paper, deg, slant, cx);
                            bad.lock().unwrap().push((case, painted, cut_off));
                        }
                    }
                });
            }
        });
        let bad = bad.into_inner().unwrap();
        assert!(bad.is_empty(), "{} of {}: {bad:?}", bad.len(), cases.len());
    }

    #[test]
    fn a_whole_white_letter_without_the_glow_keeps_no_line() {
        // a white letter a corner of which lies past the scan's side, its leading edge not
        // found (no glow before it) and the feeder about as light as the paper: the page stays
        // whole, the line under its end goes
        for (deg, slant) in [(1.5f32, 0.0f32), (1.5, 0.8), (-1.0, 0.0)] {
            let (s, c) = deg.to_radians().sin_cos();
            let cx = 2608.0 + 24.0 - (1240.0 * c + 1754.0 * s.abs());
            let (sheet, mut img) = handled_letter_at(245.0, deg, slant, false, cx);
            for (x, y, px) in img.enumerate_pixels_mut() {
                let v = -(x as f32 - cx) * s + (y as f32 - sheet.1) * c + sheet.3 / 2.0;
                if v < 0.0 {
                    *px = Rgb([243, 243, 243]);
                }
            }
            let rgb = decode(&encode(&img)).unwrap();
            let (cropped, place) = crop_or_clear_planned(&rgb);
            let whole = !matches!(cropped, Cropped::Cut(_));
            let (painted, _, left) = slanted_by(&rgb, sheet, cropped, place);
            assert!(whole, "{deg} {slant}: cut");
            assert_eq!(painted, 0, "{deg} {slant}");
            assert!(left < 2480 * 3 / 2, "{deg} {slant}: {left} left");
        }
    }

    /// [`handled_letter_at`] without print and glow, on a feeder as light as the paper: the back
    /// of a letter.
    fn blank_back_at(deg: f32, slant: f32, cx: f32) -> ((f32, f32, f32, f32, f32, f32), RgbImage) {
        let (sheet, mut img) = handled_letter_at(245.0, deg, slant, false, cx);
        let (s, c) = deg.to_radians().sin_cos();
        for (x, y, px) in img.enumerate_pixels_mut() {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - sheet.1);
            let (u, v) = (
                dx * c + dy * s + sheet.2 / 2.0,
                -dx * s + dy * c + sheet.3 / 2.0,
            );
            if v < 0.0 {
                *px = Rgb([243, 243, 243]);
            } else if (100.0..sheet.2 - 100.0).contains(&u) && v < sheet.3 - 120.0 {
                *px = Rgb([245, 245, 245]);
            }
        }
        (sheet, img)
    }

    #[test]
    fn a_blank_back_running_off_the_scans_side_keeps_no_line() {
        // one side lies past the scan's border along its whole length: only the other side and
        // the shadow line under the end are found
        for (deg, slant, right) in [(0.0f32, 0.0f32, true), (0.5, 0.0, true), (0.0, 0.5, false)] {
            let cx = if right {
                2608.0 - 1240.0 + 60.0
            } else {
                1240.0 - 60.0
            };
            let (sheet, img) = blank_back_at(deg, slant, cx);
            let rgb = decode(&encode(&img)).unwrap();
            let (cropped, place) = crop_or_clear_planned(&rgb);
            let (painted, _, left) = slanted_by(&rgb, sheet, cropped, place);
            assert_eq!(painted, 0, "{deg} {slant} {right}");
            assert!(left < 2480 * 3 / 2, "{deg} {slant} {right}: {left} left");
        }
    }

    #[test]
    fn a_dark_line_right_at_the_scans_end_is_no_bar() {
        // the scan ends one pixel after an even dark level: nothing to look at past it
        for n in 3..8 {
            let mut g = vec![245.0f32; 5];
            g.extend(std::iter::repeat_n(60.0, n));
            assert!(!two_levels(&g, 245.0), "{n}");
        }
    }

    #[test]
    fn a_bar_under_a_form_with_one_upright_rule_stays() {
        // a page without the feeder around it: an upright rule and a bar across near the end
        // look like one side and the end of a sheet running off the scan
        for (rule, thick) in [(110u32, 8u32), (110, 12), (2480, 10)] {
            let img = RgbImage::from_fn(2608, 3696, |x, y| {
                let bar = (3500..3500 + thick).contains(&y);
                let upright = (rule..rule + 6).contains(&x) && y < 3500;
                let g = if bar || upright { 60 } else { 246 };
                Rgb([g, g, g])
            });
            let rgb = decode(&encode(&img)).unwrap();
            assert!(
                matches!(crop_or_clear(&rgb), Cropped::Whole),
                "{rule} {thick}"
            );
        }
    }

    #[test]
    fn a_black_bar_across_a_page_without_the_feeder_stays() {
        // a page filling the scan with a bar as thick as a shadow line printed across it near
        // its end, nothing after it: sharp on both sides, so no shadow
        for thick in [8u32, 12, 20] {
            for paper in [245u8, 250] {
                let img = RgbImage::from_fn(2608, 3696, |x, y| {
                    let text =
                        (240..2200).contains(&x) && (400..2800).contains(&y) && (y - 400) % 80 < 28;
                    let bar = (3580..3580 + thick).contains(&y);
                    let g = if text || bar { 45 } else { paper };
                    Rgb([g, g, g])
                });
                let rgb = decode(&encode(&img)).unwrap();
                let painted = matches!(crop_or_clear(&rgb), Cropped::Cleared(_));
                assert!(!painted, "{thick} {paper}: taken for a shadow");
            }
        }
    }

    #[test]
    fn a_bar_printed_to_a_letters_trailing_edge_stays() {
        // 0.4 to 3 mm of black along the end of the paper, the shadow line right under it: it is
        // neither painted over nor cut off, also along a slanted edge; under a letter that was
        // handled (wavy, a grey line) and under a flat one (straight, a black line)
        for (bar, deg, slant, flat) in [
            (4.0f32, 0.0f32, 0.0f32, true),
            (7.0, 0.0, 0.8, true),
            (12.0, 1.2, 0.0, true),
            (5.0, 0.0, 0.0, false),
            (5.0, 0.0, -0.8, false),
            (7.0, 0.0, 0.0, false),
            (7.0, 0.0, 0.8, false),
            (9.0, -0.6, 0.0, false),
            (12.0, 0.0, 0.8, false),
            (36.0, 0.0, 0.0, false),
        ] {
            let (sheet, mut img) = if flat {
                slanted_letter(245.0, deg, slant, 177.0, false)
            } else {
                handled_letter(245.0, deg, slant, false)
            };
            let (cx, cy, w, h, ..) = sheet;
            let (s, c) = deg.to_radians().sin_cos();
            let tilt = slant.to_radians().tan();
            for (x, y, px) in img.enumerate_pixels_mut() {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                let u = dx * c + dy * s + w / 2.0;
                let v = -dx * s + dy * c + h / 2.0;
                let wave = if flat {
                    0.0
                } else {
                    2.0 + 2.0 * (u / 180.0).sin()
                };
                let beyond = v - (h + (u - w / 2.0) * tilt) - wave;
                if (30.0..w - 30.0).contains(&u) && (-bar..0.0).contains(&beyond) {
                    *px = Rgb([40, 40, 40]);
                }
            }
            let rgb = decode(&encode(&img)).unwrap();
            let (painted, cut_off, _) = slanted_result(&rgb, sheet);
            assert_eq!(painted, 0, "{bar} {deg} {slant} {flat}");
            assert_eq!(cut_off, 0, "{bar} {deg} {slant} {flat}");
        }
    }

    #[test]
    fn a_whole_page_keeps_no_slanted_end_line() {
        // the same letter turned 1.5 degrees with a corner 2 mm past the scan's side: the page
        // stays whole, and the slanted line under its trailing edge goes all the same
        for paper in [250.0f32, 222.0] {
            for slant in [0.8f32, 1.9, -1.9] {
                let deg = 1.5f32;
                let (s, c) = deg.to_radians().sin_cos();
                let cx = 2608.0 + 24.0 - (1240.0 * c + 1754.0 * s);
                let (sheet, img) = slanted_letter_at(paper, deg, slant, 177.0, false, cx);
                let rgb = decode(&encode(&img)).unwrap();
                let (cropped, place) = crop_or_clear_planned(&rgb);
                let whole = !matches!(cropped, Cropped::Cut(_));
                let r = slanted_by(&rgb, sheet, cropped, place);
                assert!(
                    whole && r == (0, 0, 0),
                    "{paper} {slant}: whole {whole} {r:?}"
                );
            }
        }
    }

    #[test]
    fn print_close_to_a_slanted_trailing_edge_stays() {
        // a short line 1 mm from the slanted edge where it comes closest: untouched, whatever
        // happens to the line under the edge
        for paper in [250.0f32, 222.0] {
            for slant in [0.8f32, -0.8, 1.9] {
                let (sheet, img) = slanted_letter(paper, 0.0, slant, 177.0, true);
                let rgb = decode(&encode(&img)).unwrap();
                let (painted, cut_off, _) = slanted_result(&rgb, sheet);
                assert_eq!((painted, cut_off), (0, 0), "{paper} {slant}");
            }
        }
    }

    /// Where `x`, `y` of the scan lies on `sheet` (centre, size, turn): `u` across, `v` along.
    fn on_sheet((cx, cy, w, h, deg): (f32, f32, f32, f32, f32), x: f32, y: f32) -> (f32, f32) {
        let (s, c) = deg.to_radians().sin_cos();
        let (dx, dy) = (x - cx, y - cy);
        (dx * c + dy * s + w / 2.0, -dx * s + dy * c + h / 2.0)
    }

    /// What [`crop_or_clear`] does to the sheet (centre, size, turn) in the scan `rgb`: how
    /// many of its pixels (more than 1.5 px in from its edges, on the scan) come out changed or,
    /// of its print, are missing from the result. A cut is compared with the same cut taken
    /// straight from the scan, a page cleared but not cut with the scan itself.
    fn sheet_changed(rgb: &RgbImage, sheet: (f32, f32, f32, f32, f32)) -> usize {
        let (painted, cut_off) = sheet_lost(rgb, sheet);
        painted + cut_off
    }

    /// [`sheet_changed`] in two: the pixels of the sheet painted or changed, and those of its
    /// print (darker than 128 on the sheet) cut off. Blank paper outside the cut does not
    /// count: a sheet whose edges cannot be seen is cut at its print.
    fn sheet_lost(rgb: &RgbImage, sheet: (f32, f32, f32, f32, f32)) -> (usize, usize) {
        let (cropped, place) = crop_or_clear_planned(rgb);
        lost_by(rgb, sheet, &cropped, place)
    }

    /// [`sheet_lost`] with what [`crop_or_clear_planned`] made of `rgb`.
    fn lost_by(
        rgb: &RgbImage,
        sheet: (f32, f32, f32, f32, f32),
        cropped: &Cropped,
        place: Option<Paper>,
    ) -> (usize, usize) {
        let (cx, cy, w, h, deg) = sheet;
        let (s, c) = deg.to_radians().sin_cos();
        let on_sheet = |x: f32, y: f32| {
            let (dx, dy) = (x - cx, y - cy);
            let (u, v) = (dx * c + dy * s + w / 2.0, -dx * s + dy * c + h / 2.0);
            u > 1.5 && u < w - 1.5 && v > 1.5 && v < h - 1.5
        };
        let (iw, ih) = rgb.dimensions();
        match cropped {
            Cropped::Whole => (0, 0),
            Cropped::Cleared(out) => (
                out.enumerate_pixels()
                    .filter(|(x, y, p)| {
                        on_sheet(*x as f32 + 0.5, *y as f32 + 0.5) && *p != rgb.get_pixel(*x, *y)
                    })
                    .count(),
                0,
            ),
            Cropped::Cut(out) => {
                let p = place.unwrap();
                let plain = cut_filled(rgb, &p, Rgb([255, 255, 255]));
                let (ps, pc) = p.angle.to_radians().sin_cos();
                let painted = out
                    .enumerate_pixels()
                    .filter(|(i, j, px)| {
                        let (u, v) = (
                            *i as f32 + 0.5 - p.width / 2.0,
                            *j as f32 + 0.5 - p.height / 2.0,
                        );
                        let (x, y) = (p.cx + u * pc - v * ps, p.cy + u * ps + v * pc);
                        on_sheet(x, y) && *px != plain.get_pixel(*i, *j)
                    })
                    .count();
                // and what of the sheet's print on the scan lies outside the cut
                let gray = image::DynamicImage::ImageRgb8(rgb.clone()).to_luma8();
                let mut cut_off = 0;
                for y in 0..ih {
                    for x in 0..iw {
                        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                        if gray.get_pixel(x, y)[0] < 128 && on_sheet(fx, fy) {
                            let (dx, dy) = (fx - p.cx, fy - p.cy);
                            let (u, v) = (dx * pc + dy * ps, -dx * ps + dy * pc);
                            if u.abs() > p.width / 2.0 - 0.5 || v.abs() > p.height / 2.0 - 0.5 {
                                cut_off += 1;
                            }
                        }
                    }
                }
                (painted, cut_off)
            }
        }
    }

    /// A letter (A4) at 150 dpi on the feeder for the safety test: paper of grey `paper` (the
    /// feeder is 241-245), turned by `deg`, lying `place`: 0 in the middle, 1 with its leftmost
    /// corner 1 px inside the scan's left border, 2 with it 2 mm beyond. Side shadows (darkest
    /// at the paper), the glow in front of the leading edge and a dark shadow line (1 mm) under
    /// the trailing edge. Print 2 mm high: a line `near` mm from each end, a column of marks
    /// `near` mm from each side, body text in the middle. With `flip` the scan is turned upside
    /// down (the trailing edge at the top). Returns the sheet (centre, size, turn) and the scan.
    ///
    /// With `marks` also printed right at its edges: a bar 1 mm deep and
    /// 1 cm long along each corner of the trailing edge, and a mark 2 mm long and 0.5 mm wide
    /// right at each side halfway down.
    fn safety_letter(
        paper: f32,
        deg: f32,
        place: u8,
        near: f32,
        flip: bool,
        marks: bool,
    ) -> ((f32, f32, f32, f32, f32), RgbImage) {
        let (iw, ih) = (1304u32, 1868u32);
        let (w, h) = (1240.0f32, 1754.0f32);
        let mm = |v: f32| v * 150.0 / 25.4;
        let (s, c) = deg.to_radians().sin_cos();
        // the leftmost corner's x for a sheet centred at 0
        let left = -(w / 2.0 * c + h / 2.0 * s.abs());
        let cx = match place {
            0 => iw as f32 / 2.0,
            1 => 1.0 - left,
            _ => -mm(2.0) - left,
        };
        let cy = ih as f32 / 2.0;
        let shadow = (paper - 19.0).min(205.0);
        let d = mm(near);
        let img = RgbImage::from_fn(iw, ih, |x, y| {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let u = dx * c + dy * s + w / 2.0;
            let v = -dx * s + dy * c + h / 2.0;
            let feeder = 241.0 + 4.0 * x as f32 / iw as f32;
            let along = (0.0..h).contains(&v);
            let across = (-2.0..w + 2.0).contains(&u);
            let side = (-u).max(u - w);
            let g = if along && (0.0..12.0).contains(&side) {
                shadow + (feeder - shadow) * side / 12.0
            } else if across && (h..h + 6.0).contains(&v) {
                80.0
            } else if across && (h + 6.0..h + 10.0).contains(&v) {
                80.0 + (feeder - 80.0) * (v - h - 6.0) / 4.0
            } else if (0.0..w).contains(&u) && (-14.0..-4.0).contains(&v) {
                254.0
            } else if !(0.0..w).contains(&u) || !(0.0..h).contains(&v) {
                feeder
            } else {
                let tall = mm(2.0);
                let letters = |t: f32| t % 13.0 < 6.0;
                let row = |at: f32| (at..at + tall).contains(&v) && (d..w - d).contains(&u);
                let col = |at: f32| (at..at + tall).contains(&u) && (d..h - d).contains(&v);
                let edge_marks = marks
                    && (((h - mm(1.0)..h).contains(&v) && (u < mm(10.0) || u > w - mm(10.0)))
                        || ((h * 0.5..h * 0.5 + mm(2.0)).contains(&v)
                            && (u < mm(0.5) || u > w - mm(0.5))));
                let print = edge_marks
                    || ((row(d) || row(h - d - tall)) && letters(u))
                    || ((col(d) || col(w - d - tall)) && letters(v))
                    || ((h * 0.3..h * 0.7).contains(&v)
                        && (w * 0.2..w * 0.8).contains(&u)
                        && (v % 30.0) < 9.0
                        && letters(u));
                if print { 40.0 } else { paper }
            };
            let g = g.round() as u8;
            Rgb([g, g, g])
        });
        let sheet = (cx, cy, w, h, deg);
        if flip {
            let img = image::imageops::flip_vertical(&img);
            ((cx, ih as f32 - cy, w, h, -deg), img)
        } else {
            (sheet, img)
        }
    }

    /// Runs [`safety_letter`] for every paper grey (white to dark grey), turn (both ways),
    /// place (in the middle, touching the scan's side, beyond it), distance `nears` of the print
    /// and end first, side by side: whatever the cut does, nothing on the sheet is painted and
    /// none of its print on the scan is cut off. With `marks` only what the cut inside the paper
    /// takes off counts as cut off (see [`print_trimmed`]): a sheet whose edges cannot be seen
    /// is cut at its print, as before, and marks outside its print are left out with the
    /// paper. Returns how many were cut.
    fn no_print_lost_with(nears: &[f32], marks: bool) -> usize {
        let mut cases = Vec::new();
        for paper in [240.0f32, 232.0, 224.0, 214.0, 205.0] {
            for deg in [-1.5f32, -0.6, 0.0, 0.6, 1.5] {
                for place in [0u8, 1, 2] {
                    for &near in nears {
                        for flip in [false, true] {
                            cases.push((paper, deg, place, near, flip));
                        }
                    }
                }
            }
        }
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let done = std::sync::Mutex::new(Vec::new());
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(&(paper, deg, place, near, flip)) = cases.get(i) else {
                            break;
                        };
                        let (sheet, img) = safety_letter(paper, deg, place, near, flip, marks);
                        let rgb = decode(&encode(&img)).unwrap();
                        let (cropped, place) = crop_or_clear_planned(&rgb);
                        let kind = match cropped {
                            Cropped::Cut(_) => "cut",
                            Cropped::Cleared(_) => "cleared",
                            Cropped::Whole => "whole",
                        };
                        let mut lost = lost_by(&rgb, sheet, &cropped, place);
                        if marks {
                            lost.1 = trimmed_by(&rgb, sheet, place);
                        }
                        done.lock()
                            .unwrap()
                            .push((paper, deg, place, near, flip, kind, lost));
                    }
                });
            }
        });
        let done = done.into_inner().unwrap();
        let count = |k: &str| done.iter().filter(|c| c.5 == k).count();
        eprintln!(
            "{} cases: {} cut, {} cleared, {} whole",
            done.len(),
            count("cut"),
            count("cleared"),
            count("whole")
        );
        let bad: Vec<_> = done.iter().filter(|c| c.6 != (0, 0)).collect();
        assert!(
            bad.is_empty(),
            "{} with the sheet changed: {bad:?}",
            bad.len()
        );
        count("cut")
    }

    /// The print of the sheet (centre, size, turn) in `rgb` (darker than 128, more than 1.5 px
    /// in from its edges) that the cut with its usual margin holds and the cut inside the paper
    /// does not.
    fn print_trimmed(rgb: &RgbImage, sheet: (f32, f32, f32, f32, f32)) -> usize {
        trimmed_by(rgb, sheet, paper_cut(rgb))
    }

    /// [`print_trimmed`] with the place of the cut.
    fn trimmed_by(
        rgb: &RgbImage,
        (cx, cy, w, h, deg): (f32, f32, f32, f32, f32),
        place: Option<Paper>,
    ) -> usize {
        let Some((fin, (paper, _))) = place.and_then(|p| Some((p, locate_rgb(rgb)?))) else {
            return 0;
        };
        let wide = with_margin(paper, rgb);
        let gray = image::DynamicImage::ImageRgb8(rgb.clone()).to_luma8();
        let (s, c) = deg.to_radians().sin_cos();
        let inside = |p: &Paper, x: f32, y: f32| {
            let (ps, pc) = p.angle.to_radians().sin_cos();
            let (dx, dy) = (x - p.cx, y - p.cy);
            let (u, v) = (dx * pc + dy * ps, -dx * ps + dy * pc);
            u.abs() <= p.width / 2.0 - 0.5 && v.abs() <= p.height / 2.0 - 0.5
        };
        gray.enumerate_pixels()
            .filter(|(x, y, g)| {
                let (fx, fy) = (*x as f32 + 0.5, *y as f32 + 0.5);
                let (dx, dy) = (fx - cx, fy - cy);
                let (u, v) = (dx * c + dy * s + w / 2.0, -dx * s + dy * c + h / 2.0);
                g[0] < 128
                    && u > 1.5
                    && u < w - 1.5
                    && v > 1.5
                    && v < h - 1.5
                    && inside(&wide, fx, fy)
                    && !inside(&fin, fx, fy)
            })
            .count()
    }

    #[test]
    fn no_print_is_ever_lost_or_lightened() {
        // print 1 to 8 mm from every edge: also where an edge is cut inside the paper
        assert!(no_print_lost_with(&[1.0, 2.0, 4.0, 8.0], false) > 0);
    }

    #[test]
    fn no_mark_at_the_paper_edge_is_cut_off_by_the_inner_cut() {
        // bars at the corners of the trailing edge and marks right at the sides are print too:
        // an edge next to them keeps its margin
        assert!(no_print_lost_with(&[2.0, 8.0], true) > 0);
    }

    #[test]
    fn a_letter_without_print_near_its_edges_keeps_no_dark_line() {
        // white and grey paper, straight and turned (0.6 degrees among them), its print 4 mm
        // and more from every edge, the dark shadow line under its trailing edge: each edge is
        // cut inside the paper, so nothing dark is left within 2 mm of the cut's border, the
        // cut is smaller than the sheet, and none of its print is lost
        let mut cases = Vec::new();
        for paper in [250.0f32, 222.0] {
            for deg in [-1.5f32, -0.6, 0.0, 0.6, 1.5] {
                cases.push((paper, deg));
            }
        }
        std::thread::scope(|scope| {
            for (paper, deg) in cases {
                scope.spawn(move || {
                    let what = format!("{paper} {deg}");
                    let (sheet, img) = grey_letter_with(deg, 1304.0, 48.0, paper);
                    let rgb = decode(&encode(&img)).unwrap();
                    let cut = crop_image(&rgb).unwrap_or_else(|| panic!("{what}: not cut"));
                    let (w, h) = cut.dimensions();
                    assert!(w < 2480 && h < 3508, "{what}: {w} x {h}");
                    assert_eq!(sheet_changed(&rgb, sheet), 0, "{what}");
                    let grey = image::DynamicImage::ImageRgb8(cut).to_luma8();
                    let near = (2.0 * 300.0 / 25.4) as u32;
                    let dark = grey
                        .enumerate_pixels()
                        .filter(|(x, y, g)| {
                            let border = (*x).min(*y).min(w - 1 - x).min(h - 1 - y);
                            border < near && g[0] < 128
                        })
                        .count();
                    assert_eq!(dark, 0, "{what}: dark pixels at the border");
                });
            }
        });
    }

    #[test]
    fn marks_printed_at_a_letters_edge_stay() {
        // a letter (white or grey paper, turned or not) with a mark 0.5 x 2 mm right at its
        // left side halfway down and a bar 1 mm deep and 1 cm long at the right corner of its
        // trailing edge: those edges keep their margin, nothing of the marks is cut off, the
        // other edges are cut inside the paper
        let mut cases = Vec::new();
        for paper in [250.0f32, 222.0] {
            for deg in [-1.2f32, 0.0, 0.6] {
                cases.push((paper, deg));
            }
        }
        std::thread::scope(|scope| {
            for (paper, deg) in cases {
                scope.spawn(move || {
                    let what = format!("{paper} {deg}");
                    let (sheet, mut img) = grey_letter_with(deg, 1304.0, 48.0, paper);
                    let (cx, cy, w, h, d) = sheet;
                    let (s, c) = d.to_radians().sin_cos();
                    for (x, y, px) in img.enumerate_pixels_mut() {
                        let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                        let (u, v) = (dx * c + dy * s + w / 2.0, -dx * s + dy * c + h / 2.0);
                        let side =
                            (0.0..6.0).contains(&u) && (h / 2.0..h / 2.0 + 24.0).contains(&v);
                        let bar = (w - 118.0..w).contains(&u) && (h - 12.0..h).contains(&v);
                        if side || bar {
                            *px = Rgb([40, 40, 40]);
                        }
                    }
                    let rgb = decode(&encode(&img)).unwrap();
                    assert_eq!(print_trimmed(&rgb, sheet), 0, "{what}: marks cut off");
                    assert_eq!(sheet_changed(&rgb, sheet), 0, "{what}");
                    let p = paper_cut(&rgb).unwrap_or_else(|| panic!("{what}: not cut"));
                    // the top (no marks) is cut inside the paper: shorter than sheet and margin
                    assert!(p.height < h + 2.0 * MARGIN * 2608.0 - 20.0, "{what}: {p:?}");
                });
            }
        });
    }

    #[test]
    fn the_first_print_line_near_a_grey_letters_end_stays() {
        // white and grey paper (up to 20 darker than the feeder), the last print 2 to 5 mm
        // before the trailing edge (the first line once the page is turned upright), turned a
        // little, inside the scan: nothing of the sheet is painted, none of its print cut off
        let mut cases = Vec::new();
        for paper in [250.0f32, 240.0, 234.0, 222.0] {
            for deg in [0.3f32, -1.2] {
                for foot in [24.0f32, 48.0] {
                    cases.push((paper, deg, foot));
                }
            }
        }
        std::thread::scope(|scope| {
            for (paper, deg, foot) in cases {
                scope.spawn(move || {
                    let (sheet, img) = grey_letter_with(deg, 1304.0, foot, paper);
                    let rgb = decode(&encode(&img)).unwrap();
                    assert_eq!(sheet_changed(&rgb, sheet), 0, "{paper} {deg} {foot}");
                });
            }
        });
    }

    #[test]
    fn a_grey_letter_fed_with_the_guides_close_to_a_side_is_cut() {
        // the paper guides hold the sheet 1.5 to 3 mm from one side of the scan (the real letter:
        // 17 px): straight and a little turned, at the right and (mirrored) at the left, its
        // side shadow there as dark as measured. All four edges and corners lie on the scan: it
        // is cut, and none of it is lost. (A side closer than 1 mm to the border gives no edge
        // points: those are left out within 3 small pixels of the border.)
        let mut cases = Vec::new();
        for gap in [18.0f32, 24.0, 36.0] {
            for deg in [0.0f32, 0.2, -0.3] {
                for flip in [false, true] {
                    cases.push((gap, deg, flip));
                }
            }
        }
        std::thread::scope(|scope| {
            for (gap, deg, flip) in cases {
                scope.spawn(move || {
                    let what = format!("{gap} px, {deg} degrees, flipped {flip}");
                    let (s, c) = deg.to_radians().sin_cos();
                    let cx = 2608.0 - gap - (1240.0 * c + 1754.0 * s.abs());
                    let (sheet, img) = grey_letter_shaded(deg, cx, 48.0, 222.0, 192.0);
                    let (sheet, img) = if flip {
                        let (cx, cy, w, h, deg) = sheet;
                        (
                            (2608.0 - cx, cy, w, h, -deg),
                            image::imageops::flip_horizontal(&img),
                        )
                    } else {
                        (sheet, img)
                    };
                    let rgb = decode(&encode(&img)).unwrap();
                    let p = paper_cut(&rgb).unwrap_or_else(|| panic!("{what}: not cut"));
                    assert!((p.angle - sheet.4).abs() < 0.3, "{what}: {p:?}");
                    assert!(p.width < 2560.0, "{what}: {p:?}");
                    assert_eq!(sheet_changed(&rgb, sheet), 0, "{what}");
                });
            }
        });
    }

    #[test]
    fn a_grey_letter_darker_than_the_feeder_is_cut() {
        // straight and turned, fully inside the scan, also mirrored: cut to the sheet, which
        // comes out whole
        for deg in [0.0f32, 1.4, -1.3] {
            for flip in [false, true] {
                let what = format!("{deg} {flip}");
                let (sheet, img) = grey_letter(deg, 1304.0);
                let (sheet, img) = if flip {
                    let (cx, cy, w, h, deg) = sheet;
                    let img = image::imageops::flip_horizontal(&img);
                    ((2608.0 - cx, cy, w, h, -deg), img)
                } else {
                    (sheet, img)
                };
                let j = encode(&img);
                let p = find_paper(&j)
                    .unwrap()
                    .unwrap_or_else(|| panic!("{what}: not found"));
                assert!((p.angle - sheet.4).abs() < 0.3, "{what}: {p:?}");
                let (dw, dh) = holds(&p, sheet, 2608.0);
                assert!(dw <= 24.0 && dh <= 24.0, "{what}: {dw} {dh} {p:?}");
                assert!(crop_jpeg(&j).unwrap().is_some(), "{what}");
            }
        }
    }

    #[test]
    fn a_grey_letter_running_off_the_scan_stays_whole_without_its_end_line() {
        // turned 1.5 degrees, a corner 2 mm past the scan's side (also mirrored): where its side
        // leaves the scan cannot be cut to, so the page stays as large as scanned. The shadow
        // line under its trailing edge goes (it would stay as a black line once the background
        // is cleaned), up to a hairline of 2 px next to the sheet; the sheet stays as scanned.
        for deg in [-1.5f32, 1.5] {
            let (s, c) = deg.to_radians().sin_cos();
            // the corner furthest right 24 px past the border
            let cx = 2608.0 + 24.0 - (1240.0 * c + 1754.0 * s.abs());
            for flip in [false, true] {
                let what = format!("{deg} {flip}");
                let (sheet, img) = grey_letter(deg, cx);
                let (sheet, img) = if flip {
                    let (cx, cy, w, h, deg) = sheet;
                    let img = image::imageops::flip_horizontal(&img);
                    ((2608.0 - cx, cy, w, h, -deg), img)
                } else {
                    (sheet, img)
                };
                let rgb = decode(&encode(&img)).unwrap();
                assert_eq!(paper_cut(&rgb), None, "{what}");
                let Cropped::Cleared(out) = crop_or_clear(&rgb) else {
                    panic!("{what}: not cleared");
                };
                assert_eq!(out.dimensions(), rgb.dimensions(), "{what}");
                let (before, after) = (
                    image::DynamicImage::ImageRgb8(rgb.clone()).to_luma8(),
                    image::DynamicImage::ImageRgb8(out).to_luma8(),
                );
                let (mut dark, mut changed) = (0usize, 0usize);
                for (x, y, g) in after.enumerate_pixels() {
                    let (u, v) = on_sheet(sheet, x as f32 + 0.5, y as f32 + 0.5);
                    if v > sheet.3 + 2.0 && g[0] < 180 {
                        dark += 1;
                    }
                    // the sheet, past the JPEG's blur at its edge (0.25 mm)
                    if (3.0..sheet.2 - 3.0).contains(&u) && (3.0..sheet.3 - 3.0).contains(&v) {
                        changed += usize::from(g[0] != before.get_pixel(x, y)[0]);
                    }
                }
                eprintln!("{what}: {dark} dark pixels after the sheet, {changed} of it changed");
                assert!(dark as f32 <= 2.0 * 2480.0, "{what}: the end line stays");
                assert_eq!(changed, 0, "{what}: the sheet changed");
            }
        }
    }

    #[test]
    fn a_page_without_the_feeder_keeps_its_lines() {
        // white everywhere, text and a rule across the whole width near the bottom with nothing
        // below: no sheet on the feeder (no glow in front of it), so the rule is no shadow line;
        // the same with a grey area framed by a dark rule
        let ruled = RgbImage::from_fn(1240, 1754, |x, y| {
            let text = (120..1100).contains(&x) && (200..1400).contains(&y) && (y - 200) % 40 < 14;
            let rule = (1560..1564).contains(&y);
            let g = if text || rule { 35 } else { 250 };
            Rgb([g, g, g])
        });
        let framed = RgbImage::from_fn(1304, 1868, |x, y| {
            let (bx, by) = ((260..1040).contains(&x), (300..1500).contains(&y));
            let rule = ((257..263).contains(&x) || (1037..1043).contains(&x))
                && (297..1503).contains(&y)
                || ((1497..1503).contains(&y) || (297..303).contains(&y))
                    && (257..1043).contains(&x);
            let g = if rule {
                40
            } else if bx && by {
                226
            } else {
                250
            };
            Rgb([g, g, g])
        });
        for (what, img) in [("ruled", ruled), ("framed", framed)] {
            let rgb = decode(&encode(&img)).unwrap();
            assert_eq!(crop_or_clear(&rgb), Cropped::Whole, "{what}");
        }
    }

    #[test]
    fn a_grey_area_on_a_page_without_background_is_no_grey_paper() {
        // a white page (no feeder) with nothing but a grey area: framed and clearly darker than
        // the page, or only a little darker but without a frame (no shadow line at its edge)
        for (fill, frame) in [(232u8, true), (244, false)] {
            let img = RgbImage::from_fn(1304, 1868, |x, y| {
                let (bx, by) = ((260..1040).contains(&x), (300..1500).contains(&y));
                let rule = frame
                    && ((257..263).contains(&x) || (1037..1043).contains(&x))
                    && (297..1503).contains(&y);
                let g = if rule {
                    40
                } else if bx && by {
                    fill
                } else {
                    250
                };
                Rgb([g, g, g])
            });
            let j = encode(&img);
            assert_eq!(find_paper(&j).unwrap(), None, "{fill}");
        }
    }

    /// A plastic card (ID-1, 85.6 x 54 mm, corners rounded with 3 mm) as the iX1600 scans it at
    /// 300 dpi, turned by `deg`: coloured `rgb`, getting lighter to the right by `shade`, with a glossy
    /// highlight running across it and a row of embossed digits catching the light. On the light
    /// feeder, the bright glow in front of its leading edge, light shadow ramps along its sides
    /// and a dark shadow under its trailing edge.
    fn plastic_card(deg: f32, rgb: [f32; 3], shade: f32) -> ((f32, f32, f32, f32, f32), Vec<u8>) {
        let (cx, cy, w, h, r) = (1310.0f32, 400.0f32, 1011.0f32, 638.0f32, 35.4f32);
        let (s, c) = deg.to_radians().sin_cos();
        let img = RgbImage::from_fn(2608, 840, |x, y| {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            let u = dx * c + dy * s + w / 2.0;
            let v = -dx * s + dy * c + h / 2.0;
            let feeder = 237.0 + 4.0 * x as f32 / 2608.0;
            // distance into a rounded corner's square beyond its arc
            let (ku, kv) = ((r - u).max(u - (w - r)), (r - v).max(v - (h - r)));
            let card = (0.0..w).contains(&u)
                && (0.0..h).contains(&v)
                && (ku <= 0.0 || kv <= 0.0 || ku.hypot(kv) <= r);
            let along = (0.0..h + 20.0).contains(&v);
            let across = (0.0..w).contains(&u);
            let grey = |g: f32| [g; 3];
            let px = if card {
                let light = shade * u / w;
                let gloss = if (300.0..380.0).contains(&(u + 0.6 * v)) {
                    45.0
                } else {
                    0.0
                };
                let digit = (380.0..435.0).contains(&v)
                    && (100.0..900.0).contains(&u)
                    && (u - 100.0) % 50.0 < 36.0;
                let emboss = if digit { 60.0 } else { 0.0 };
                rgb.map(|k| k + light + gloss + emboss)
            } else if along && (-28.0..0.0).contains(&u) {
                grey(feeder - 43.0 * (28.0 + u) / 28.0)
            } else if along && (w..w + 30.0).contains(&u) {
                grey(205.0 + 36.0 * (u - w) / 30.0)
            } else if across && (h..h + 6.0).contains(&v) {
                grey(68.0)
            } else if across && (h + 6.0..h + 20.0).contains(&v) {
                grey(70.0 + 170.0 * (v - h - 6.0) / 14.0)
            } else if across && (-28.0..0.0).contains(&v) {
                grey((255.0 - ((v + 10.0).abs() - 2.0).max(0.0) * 0.8).max(feeder))
            } else {
                grey(feeder)
            };
            Rgb(px.map(|k| k.round().clamp(0.0, 255.0) as u8))
        });
        ((cx, cy, w, h, deg), encode(&img))
    }

    /// Millimetres of `px` pixels at 300 dpi.
    fn mm(px: f32) -> f32 {
        px / 300.0 * 25.4
    }

    /// Checks that a plastic card is found and cut: turned as it lies, the size found about the
    /// card's own (85.6-88 x 54-56 mm), the cut holds the whole card plus the usual margin.
    fn assert_card_cut(deg: f32, rgb: [f32; 3], shade: f32) {
        let (card, j) = plastic_card(deg, rgb, shade);
        let p = find_paper(&j).unwrap().expect("card found");
        assert!((p.angle - deg).abs() < 0.3, "{deg} {rgb:?}: {p:?}");
        holds(&p, card, 2608.0);
        let (wm, hm) = (mm(p.width), mm(p.height));
        assert!(
            (85.6..=88.0).contains(&wm) && (54.0..=56.0).contains(&hm),
            "{deg} {rgb:?}: {wm} x {hm} mm, {p:?}"
        );
        let (out, w, h) = crop_jpeg(&j).unwrap().expect("card cut");
        let share = if p.angle.abs() < STRAIGHT {
            STRAIGHT_MARGIN
        } else {
            MARGIN
        };
        let m = 2.0 * share * 2608.0;
        assert!(
            (w as f32 - p.width - m).abs() <= 2.0 && (h as f32 - p.height - m).abs() <= 2.0,
            "{deg} {rgb:?}: {w} x {h}, {p:?}"
        );
        // the card fills the middle, the feeder shows in the corners
        let i = image::load_from_memory(&out).unwrap().to_luma8();
        assert!(i.get_pixel(w / 2, h / 2)[0] < 200, "{deg} {rgb:?}");
        for (x, y) in [(2, 2), (w - 3, 2), (2, h - 3), (w - 3, h - 3)] {
            assert!(
                i.get_pixel(x, y)[0] > 200,
                "{deg} {rgb:?} {x},{y}: {:?}",
                i.get_pixel(x, y)
            );
        }
    }

    #[test]
    fn a_dark_plastic_card_is_cut() {
        // dark blue and nearly black, straight and a little turned
        for rgb in [[20.0f32, 30.0, 90.0], [12.0, 12.0, 16.0]] {
            for deg in [0.0f32, 1.5] {
                assert_card_cut(deg, rgb, 70.0);
            }
        }
    }

    #[test]
    fn a_mid_coloured_card_is_cut() {
        // green, about 150 grey (170 at its lightest)
        for deg in [0.0f32, -1.5] {
            assert_card_cut(deg, [90.0, 190.0, 110.0], 20.0);
        }
    }

    /// The scan `src` of a straight object (centre, size, turn 0) turned by `deg` about its
    /// middle, longer by what that needs; past its border the pixels of the border go on.
    fn turned_scan(
        (cx, cy, w, h, _): (f32, f32, f32, f32, f32),
        src: &RgbImage,
        deg: f32,
    ) -> ((f32, f32, f32, f32, f32), RgbImage) {
        let (iw, ih) = (src.width() as f32, src.height() as f32);
        let (s, c) = deg.to_radians().sin_cos();
        let long = src.height() + (iw * s.abs()).ceil() as u32;
        let img = RgbImage::from_fn(src.width(), long, |x, y| {
            let (u, v) = (
                x as f32 + 0.5 - iw / 2.0,
                y as f32 + 0.5 - long as f32 / 2.0,
            );
            let fx = (iw / 2.0 + u * c + v * s).clamp(0.0, iw - 1.0);
            let fy = (ih / 2.0 - u * s + v * c).clamp(0.0, ih - 1.0);
            *src.get_pixel(fx as u32, fy as u32)
        });
        let (dx, dy) = (cx - iw / 2.0, cy - ih / 2.0);
        let at = (
            iw / 2.0 + dx * c - dy * s,
            long as f32 / 2.0 + dx * s + dy * c,
        );
        ((at.0, at.1, w, h, deg), img)
    }

    /// Where an object lies on a scan (centre, size, turn), and the scan.
    type Placed = ((f32, f32, f32, f32, f32), RgbImage);

    /// A white card, two plastic cards and two sticky notes, straight.
    fn small_objects() -> Vec<Placed> {
        let read = |(at, j): (_, Vec<u8>)| (at, decode(&j).unwrap());
        vec![
            read(real_card(0.0)),
            lit_card(0.0, Ends::Bar),
            read(plastic_card(0.0, [20.0, 30.0, 90.0], 70.0)),
            read(plastic_card(0.0, [90.0, 190.0, 110.0], 20.0)),
            read(sticky_note(0.0, NOTES[0], true)),
            read(sticky_note(0.0, NOTES[1], true)),
        ]
    }

    #[test]
    fn a_small_object_turned_by_up_to_twelve_degrees_is_cut_straight() {
        // cut at its own turn, not at the largest one of the first search, close to its size
        // (3 mm of margin each side and at most 2 mm more), and nothing of it lost
        for (i, (at, img)) in small_objects().into_iter().enumerate() {
            for deg in [-11.5f32, -9.0, -6.5, 6.5, 8.0, 11.5] {
                let (sheet, img) = turned_scan(at, &img, deg);
                let rgb = decode(&encode(&img)).unwrap();
                let p = paper_cut(&rgb).unwrap_or_else(|| panic!("{i} {deg}: not cut"));
                assert!((p.angle - deg).abs() <= 0.5, "{i} {deg}: {p:?}");
                let (dw, dh) = (p.width - sheet.2, p.height - sheet.3);
                assert!(dw < 95.0 && dh < 95.0, "{i} {deg}: {dw} {dh} {p:?}");
                assert_eq!(sheet_changed(&rgb, sheet), 0, "{i} {deg}");
            }
        }
    }

    #[test]
    fn a_far_turned_card_with_a_corner_before_the_scans_start_is_cut() {
        // the scan starts a little after the card's first corner: 2 mm of it missing, the card
        // is cut at its turn and all of it that was scanned lies in the cut; with 6 mm missing
        // nothing of it is lost either
        let (at, card) = {
            let (at, j) = real_card(0.0);
            (at, decode(&j).unwrap())
        };
        for deg in [-9.0f32, 9.0] {
            for off in [24.0f32, 71.0] {
                let ((cx, cy, w, h, _), img) = turned_scan(at, &card, deg);
                let (s, c) = deg.to_radians().sin_cos();
                let first = cy - (w * s.abs() + h * c) / 2.0;
                let from = (first + off).round() as u32;
                let img =
                    image::imageops::crop_imm(&img, 0, from, img.width(), img.height() - from)
                        .to_image();
                let sheet = (cx, cy - from as f32, w, h, deg);
                let rgb = decode(&encode(&img)).unwrap();
                let p = paper_cut(&rgb);
                assert_eq!(sheet_changed(&rgb, sheet), 0, "{deg} {off}");
                if off < 48.0 {
                    let p = p.unwrap_or_else(|| panic!("{deg}: not cut"));
                    assert!((p.angle - deg).abs() <= 0.5, "{deg}: {p:?}");
                }
            }
        }
    }

    #[test]
    fn a_far_turned_page_whose_edges_cannot_be_seen_is_not_cut_at_its_text() {
        // a page (A5, landscape) as light as the feeder, without shadows, with a block of text
        // 100 mm wide
        let img = RgbImage::from_fn(2608, 1440, |x, y| {
            let text = (704..1904).contains(&x) && (300..1140).contains(&y);
            let ink = text && y % 60 < 20 && x % 26 < 16;
            Rgb([if ink { 45 } else { 243 }; 3])
        });
        for deg in [-7.0f32, 7.0] {
            let (_, img) = turned_scan((1304.0, 720.0, 1748.0, 1240.0, 0.0), &img, deg);
            let rgb = decode(&encode(&img)).unwrap();
            assert_eq!(paper_cut(&rgb), None, "{deg}");
        }
    }

    #[test]
    fn a_small_object_turned_further_is_not_cut_at_a_wrong_angle() {
        for (i, (at, img)) in small_objects().into_iter().enumerate() {
            for deg in [-16.0f32, -13.5, 13.5, 16.0] {
                let (_, img) = turned_scan(at, &img, deg);
                let rgb = decode(&encode(&img)).unwrap();
                assert_eq!(paper_cut(&rgb), None, "{i} {deg}");
            }
        }
    }

    #[test]
    fn a_dark_photo_on_a_light_sheet_is_not_taken_for_the_sheet() {
        // the sheet's own edges are found as without the photo, not the photo's
        let plain = find_paper(&a4().jpeg()).unwrap().expect("sheet found");
        let j = Sheet {
            photo: true,
            ..a4()
        }
        .jpeg();
        let p = find_paper(&j).unwrap().expect("sheet with photo found");
        assert!(
            (p.angle - plain.angle).abs() < 0.15
                && (p.width - plain.width).abs() < 4.0
                && (p.height - plain.height).abs() < 4.0
                && (p.cx - plain.cx).abs() < 4.0
                && (p.cy - plain.cy).abs() < 4.0,
            "{p:?} vs {plain:?}"
        );
        holds(&p, (652.0, 934.0, 1240.0, 1754.0, 1.5), 1304.0);
    }

    /// A white C5 envelope (162 x 229 mm) as the iX1600 scans it at 300 dpi, turned by `deg`:
    /// bluish white paper that is no lighter than the feeder in grey (2-5 steps darker), the
    /// bright glow in front of its leading edge and no line there, a shadow along each side
    /// (darkest about 1 mm out), the closed flap's edge along the left side, creases across it and
    /// handwriting in its upper half (strokes in three of every `cells` cells of 24 px). Its
    /// edges are not quite straight, its trailing edge not quite square to its sides, and its
    /// lower right corner is bent up off the feeder, so the shadow next to that corner grows wider.
    /// A small dark mark on the feeder left of it.
    fn envelope(deg: f32, cells: i32) -> ((f32, f32, f32, f32, f32), Vec<u8>) {
        let (iw, ih) = (2608u32, 2920u32);
        let (cx, cy, w, h) = (1500.0f32, 1420.0f32, 1913.0f32, 2704.0f32);
        let (s, c) = deg.to_radians().sin_cos();
        let img = RgbImage::from_fn(iw, ih, |x, y| {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            let u = dx * c + dy * s + w / 2.0;
            let v = -dx * s + dy * c + h / 2.0;
            let feeder = 244.0 + 3.0 * x as f32 / iw as f32;
            // the trailing edge is not quite square to the sides (0.8 degrees)
            let end = h + 0.014 * (u - w / 2.0);
            // the sides are not quite straight either: they wave by up to 5 px
            let (left, right_edge) = (5.0 * (v / 350.0).sin(), w + 5.0 * (v / 290.0 + 1.0).sin());
            let paper = (left..right_edge).contains(&u) && (0.0..end).contains(&v);
            // the shadow along a side, `d` outside it: a dip about 1 mm out, darkest at 210.
            // The bent corner lifts the paper: the shadow along its side widens towards it.
            let right = 1.0 + ((v - 0.6 * h) / (0.4 * h)).clamp(0.0, 1.0).powi(3);
            let side = |d: f32, widen: f32| match d / widen {
                d if d < 4.0 => 241.0,
                d if d < 10.0 => 241.0 - 31.0 * (d - 4.0) / 6.0,
                d => 210.0 + (feeder - 210.0) * (d - 10.0) / 28.0,
            };
            let grey = |g: f32| [g - 2.0, g, g + 2.0];
            let rgb = if paper {
                // strokes in cells of 24 px, each row of cells shifted: upright, across or none
                let fv = v - 0.06 * h;
                let cv = (fv / 24.0).floor();
                let shift = (cv as i32 * 37).rem_euclid(97) as f32;
                let fu = u - 0.3 * w + shift;
                let cu = (fu / 24.0).floor();
                let stroke = (cu as i32 * 7 + cv as i32 * 13).rem_euclid(cells);
                let (iu, iv) = (fu - 24.0 * cu, fv - 24.0 * cv);
                let writing = (2.0 * shift..0.6 * w + shift).contains(&fu)
                    && (0.0..0.36 * h).contains(&fv)
                    && match stroke {
                        0 | 1 => (8.0..14.0).contains(&iu),
                        2 => (8.0..14.0).contains(&iv),
                        _ => false,
                    };
                let crease = (u + 0.7 * v) % 420.0;
                let g = if writing {
                    60.0
                } else if (258.0..262.0).contains(&u) {
                    // the flap's edge
                    226.0
                } else if crease < 5.0 {
                    232.0
                } else if crease < 10.0 {
                    250.0
                } else if u < 258.0 {
                    243.5
                } else {
                    241.5
                };
                // bluish white
                [g - 4.0, g, g + 6.0]
            } else if (0.0..end + 10.0).contains(&v) && (left - 38.0..left).contains(&u) {
                grey(side(left - u, 1.0))
            } else if (0.0..end + 10.0).contains(&v)
                && (right_edge..right_edge + 38.0 * right).contains(&u)
            {
                grey(side(u - right_edge, right))
            } else if (-4.0..w + 4.0).contains(&u) && (end..end + 10.0).contains(&v) {
                grey(70.0)
            } else if (-4.0..w + 4.0).contains(&u) && (end + 10.0..end + 18.0).contains(&v) {
                grey(70.0 + (feeder - 70.0) * (v - end - 10.0) / 8.0)
            } else if (0.0..w).contains(&u) && (-28.0..0.0).contains(&v) {
                grey((255.0 - ((v + 12.0).abs() - 4.0).max(0.0) * 0.8).max(feeder))
            } else if (u + 160.0).hypot(v - 1100.0) < 16.0 {
                grey(60.0)
            } else {
                grey(feeder)
            };
            Rgb(rgb.map(|k| k.round().clamp(0.0, 255.0) as u8))
        });
        ((cx, cy, w, h, deg), encode(&img))
    }

    #[test]
    fn a_white_envelope_with_handwriting_and_a_bent_corner_is_cut() {
        // dense handwriting gives a line across in the envelope, sparse only a band of points;
        // either way the strong shadow under the trailing edge, a little out of square, must
        // not turn the cut away from the sides
        for cells in [5, 9] {
            for deg in [2.2f32, -1.8] {
                let (env, j) = envelope(deg, cells);
                let p = find_paper(&j).unwrap().expect("envelope found");
                assert!((p.angle - deg).abs() < 0.3, "{cells} {deg}: {p:?}");
                let (dw, dh) = holds(&p, env, 2608.0);
                // at most about 3 mm (36 px) larger than the envelope
                assert!(dw <= 36.0 && dh <= 36.0, "{cells} {deg}: {dw} {dh} {p:?}");
                assert!(crop_jpeg(&j).unwrap().is_some(), "{cells} {deg}");
            }
        }
    }

    /// Paper colours of sticky notes as the iX1600 scans them: light cyan (measured: grey about
    /// 212, only 25-30 below the feeder), yellow and pink.
    const NOTES: [[f32; 3]; 3] = [
        [160.0, 232.0, 238.0],
        [250.0, 236.0, 135.0],
        [250.0, 188.0, 208.0],
    ];

    /// A sticky note (76 x 76 mm) as the iX1600 scans it at 300 dpi, turned by `deg`: paper of
    /// colour `rgb` with a fine texture and a slightly lighter band where it curled, on the light
    /// feeder with the bright glow in front of its leading edge, light shadow ramps along its
    /// sides and a dark shadow under its trailing edge (as on the scan of a light cyan note).
    /// With `writing`, a row of handwritten loops in blue ballpoint across its middle.
    fn sticky_note(deg: f32, rgb: [f32; 3], writing: bool) -> ((f32, f32, f32, f32, f32), Vec<u8>) {
        wavy_note(deg, rgb, writing, 0.0)
    }

    /// [`sticky_note`] whose four edges wave by `wave` px to either side.
    fn wavy_note(
        deg: f32,
        rgb: [f32; 3],
        writing: bool,
        wave: f32,
    ) -> ((f32, f32, f32, f32, f32), Vec<u8>) {
        let (cx, cy, w, h) = (1230.0f32, 530.0f32, 898.0f32, 898.0f32);
        let (s, c) = deg.to_radians().sin_cos();
        let img = RgbImage::from_fn(2608, 1072, |x, y| {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            let u = dx * c + dy * s + w / 2.0;
            let v = -dx * s + dy * c + h / 2.0;
            let (u, v) = (
                u + wave * (v / 95.0).sin(),
                v + wave * (u / 80.0 + 1.0).sin(),
            );
            let feeder = 236.0 + 6.0 * x as f32 / 2608.0;
            let along = (0.0..h + 20.0).contains(&v);
            let across = (0.0..w).contains(&u);
            let grey = |g: f32| [g; 3];
            // overlapping loops 2 x 3 mm, written in one stroke of 0.5 mm
            let loops = writing
                && (0..14).any(|k| {
                    let (lx, ly) = (u - (180.0 + 41.0 * k as f32), v - 450.0);
                    (((lx / 24.0).powi(2) + (ly / 35.0).powi(2)).sqrt() - 1.0).abs() < 0.1
                });
            let px = if across && (0.0..h).contains(&v) {
                if loops {
                    [40.0, 55.0, 150.0]
                } else {
                    let texture = 3.0 * (u * 0.9).sin() * (v * 1.3).cos();
                    let curl = if (600.0..700.0).contains(&v) {
                        4.0
                    } else {
                        0.0
                    };
                    rgb.map(|k| k + texture + curl)
                }
            } else if along && (-28.0..0.0).contains(&u) {
                grey(feeder - 36.0 * (28.0 + u) / 28.0)
            } else if along && (w..w + 30.0).contains(&u) {
                grey(205.0 + 36.0 * (u - w) / 30.0)
            } else if across && (h..h + 10.0).contains(&v) {
                grey(100.0)
            } else if across && (h + 10.0..h + 22.0).contains(&v) {
                grey(100.0 + (feeder - 100.0) * (v - h - 10.0) / 12.0)
            } else if across && (-28.0..0.0).contains(&v) {
                grey((255.0 - ((v + 10.0).abs() - 2.0).max(0.0) * 0.8).max(feeder))
            } else {
                grey(feeder)
            };
            Rgb(px.map(|k| k.round().clamp(0.0, 255.0) as u8))
        });
        ((cx, cy, w, h, deg), encode(&img))
    }

    #[test]
    fn coloured_sticky_notes_are_cut() {
        // barely darker than the feeder in grey, but clearly coloured: cut like a card, blank
        // or written on, straight or a little turned
        for rgb in NOTES {
            for (deg, writing) in [(0.0f32, false), (1.2, true), (-0.8, false)] {
                let (note, j) = sticky_note(deg, rgb, writing);
                let p = find_paper(&j).unwrap().expect("note found");
                assert!((p.angle - deg).abs() < 0.3, "{rgb:?} {deg}: {p:?}");
                let (dw, dh) = holds(&p, note, 2608.0);
                // at most about 2 mm (the trailing shadow) larger than the note
                assert!(
                    (0.0..=24.0).contains(&dw) && (0.0..=24.0).contains(&dh),
                    "{rgb:?} {deg}: {dw} {dh} {p:?}"
                );
                let (out, w, h) = crop_jpeg(&j).unwrap().expect("note cut");
                assert!(w < 1000 && h < 1000, "{rgb:?} {deg}: {w} x {h}");
                // the note fills the middle, the feeder shows in the corners
                let i = image::load_from_memory(&out).unwrap().to_rgb8();
                let chroma = |p: Rgb<u8>| p.0.iter().max().unwrap() - p.0.iter().min().unwrap();
                assert!(chroma(*i.get_pixel(w / 2, h / 4)) > 40, "{rgb:?} {deg}");
                for (x, y) in [(1, 1), (w - 2, 1)] {
                    assert!(
                        chroma(*i.get_pixel(x, y)) < 25,
                        "{rgb:?} {deg} {x},{y}: {:?}",
                        i.get_pixel(x, y)
                    );
                }
            }
        }
    }

    #[test]
    fn a_wavy_sticky_note_is_cut_whole() {
        // its edges wave by 0.7 to 1.5 mm to either side: no straight lines. Cut around all of
        // its colour, straight and turned, at most 5 mm larger than the note and its waves
        // (3 mm of margin each side among it)
        for rgb in NOTES {
            for (wave, deg) in [(8.0f32, 0.0f32), (12.0, -2.0), (18.0, 4.0), (12.0, 9.0)] {
                let (at, j) = wavy_note(0.0, rgb, true, wave);
                let (note, img) = turned_scan(at, &decode(&j).unwrap(), deg);
                let img = decode(&encode(&img)).unwrap();
                let what = format!("{rgb:?} {wave} {deg}");
                let p = paper_cut(&img).unwrap_or_else(|| panic!("{what}: not cut"));
                assert!((p.angle - deg).abs() <= 1.0, "{what}: {p:?}");
                let most = 898.0 + 2.0 * wave + 2.0 * MARGIN * 2608.0 + 24.0;
                assert!(p.width <= most && p.height <= most, "{what}: {p:?}");
                assert_eq!(sheet_changed(&img, note), 0, "{what}");
                // and none of its coloured pixels lies outside the cut
                let (s, c) = p.angle.to_radians().sin_cos();
                let lost = img.enumerate_pixels().filter(|(x, y, px)| {
                    let (dx, dy) = (*x as f32 + 0.5 - p.cx, *y as f32 + 0.5 - p.cy);
                    let (u, v) = (dx * c + dy * s, -dx * s + dy * c);
                    let chroma = px.0.iter().max().unwrap() - px.0.iter().min().unwrap();
                    chroma > 40 && (u.abs() > p.width / 2.0 || v.abs() > p.height / 2.0)
                });
                assert_eq!(lost.count(), 0, "{what}");
            }
        }
    }

    #[test]
    fn a_wavy_note_with_anything_beside_it_stays_whole() {
        // a pencil dot beside the note, or no shadow under it (a coloured area on a white
        // page): more than the note is on the scan
        let (_, j) = wavy_note(0.0, NOTES[0], false, 12.0);
        let img = decode(&j).unwrap();
        assert!(paper_cut(&img).is_some());
        let mut dot = img.clone();
        for (x, y) in (0..36).map(|k| (2100 + k % 6, 500 + k / 6)) {
            dot.put_pixel(x, y, Rgb([205; 3]));
        }
        let mut page = img;
        for px in page.pixels_mut() {
            if px.0.iter().max().unwrap() - px.0.iter().min().unwrap() < 30 {
                *px = Rgb([250; 3]);
            }
        }
        for (what, img) in [("dot", dot), ("page", page)] {
            let img = decode(&encode(&img)).unwrap();
            assert_eq!(paper_cut(&img), None, "{what}");
        }
    }

    #[test]
    fn a_plain_sticky_note_is_blank_and_a_written_one_is_not() {
        // cut or not: the plain note is blank paper, its colour is no content; writing is
        for rgb in NOTES {
            for crop in [true, false] {
                let opt = crate::page::Options {
                    dpi: 300,
                    crop,
                    mode: crate::tone::Mode::Color,
                    clean: false,
                    holes: false,
                    sharpen: false,
                    straighten_text: false,
                    quality: Default::default(),
                    enhance_photo: false,
                    photo_cut: false,
                    find_pale: false,
                };
                let plain = crate::page::prepare(&sticky_note(0.8, rgb, false).1, opt).unwrap();
                assert!(plain.blank, "{rgb:?} crop {crop}: {plain:?}");
                let written = crate::page::prepare(&sticky_note(0.8, rgb, true).1, opt).unwrap();
                assert!(!written.blank, "{rgb:?} crop {crop}");
            }
        }
    }

    /// An A4 sheet at 150 dpi turned by 1.5 degrees, as [`a4`] but in colour: paper `paper`
    /// with a shadow line along its border, and `block` (colour, from the left, top, right and
    /// bottom as shares of the sheet) filled in. With `print`, a printed frame and rows of text.
    fn colour_sheet(paper: [f32; 3], block: Option<([f32; 3], [f32; 4])>, print: bool) -> Vec<u8> {
        let (cx, cy, w, h) = (652.0f32, 934.0f32, 1240.0f32, 1754.0f32);
        let (s, c) = 1.5f32.to_radians().sin_cos();
        let img = RgbImage::from_fn(1304, 1868, |x, y| {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            let u = dx * c + dy * s + w / 2.0;
            let v = -dx * s + dy * c + h / 2.0;
            let inside = (0.0..w).contains(&u) && (0.0..h).contains(&v);
            let edge = inside && (u.min(w - u) < 2.0 || v.min(h - v) < 2.0);
            let frame = print && {
                let (fu, fv) = (u.min(w - u) - 40.0, v.min(h - v) - 40.0);
                inside && fu > -1.5 && fv > -1.5 && (fu < 1.5 || fv < 1.5)
            };
            let text = print
                && (200.0..1000.0).contains(&u)
                && (300.0..1500.0).contains(&v)
                && (v / 30.0).fract() < 0.35
                && (u / 13.0).fract() < 0.6;
            let filled = block.filter(|(_, [l, t, r, b])| {
                (l * w..r * w).contains(&u) && (t * h..b * h).contains(&v)
            });
            let px = if edge {
                [185.0; 3]
            } else if frame || text {
                [50.0; 3]
            } else if let Some((rgb, _)) = filled {
                rgb
            } else if inside {
                paper
            } else {
                [236.0 + 7.0 * x as f32 / 1304.0; 3]
            };
            Rgb(px.map(|k| k.round().clamp(0.0, 255.0) as u8))
        });
        encode(&img)
    }

    #[test]
    fn a_coloured_form_is_cut_and_not_blank() {
        // light green paper, about 12 darker than the feeder in grey, with a printed frame and
        // text; plain, the same paper is blank
        let green = [200.0, 235.0, 200.0];
        for print in [true, false] {
            let j = colour_sheet(green, None, print);
            let p = find_paper(&j).unwrap().expect("form found");
            assert!((p.angle - 1.5).abs() < 0.3, "{print}: {p:?}");
            let (dw, dh) = holds(&p, (652.0, 934.0, 1240.0, 1754.0, 1.5), 1304.0);
            assert!(dw <= 12.0 && dh <= 12.0, "{print}: {dw} {dh} {p:?}");
            let opt = crate::page::Options {
                dpi: 150,
                crop: true,
                mode: crate::tone::Mode::Color,
                clean: false,
                holes: false,
                sharpen: false,
                straighten_text: false,
                quality: Default::default(),
                enhance_photo: false,
                photo_cut: false,
                find_pale: false,
            };
            let page = crate::page::prepare(&j, opt).unwrap();
            assert_eq!(page.blank, !print, "{print}: {page:?}");
        }
    }

    #[test]
    fn a_white_sheet_with_a_large_coloured_block_is_cut_as_the_whole_sheet() {
        // a logo or photo block in strong blue or a pale cyan like a sticky note, large or
        // reaching close to the sheet's edge: the sheet's own edges are found, not the block's
        let plain = find_paper(&colour_sheet([250.0; 3], None, false))
            .unwrap()
            .expect("sheet found");
        for rgb in [[47.0, 107.0, 255.0], NOTES[0], [240.0, 150.0, 40.0]] {
            for area in [[0.15, 0.1, 0.85, 0.6], [0.03, 0.02, 0.97, 0.3]] {
                let j = colour_sheet([250.0; 3], Some((rgb, area)), true);
                let p = find_paper(&j).unwrap().expect("sheet with block found");
                assert!(
                    (p.angle - plain.angle).abs() < 0.15
                        && (p.width - plain.width).abs() < 4.0
                        && (p.height - plain.height).abs() < 4.0
                        && (p.cx - plain.cx).abs() < 4.0
                        && (p.cy - plain.cy).abs() < 4.0,
                    "{rgb:?} {area:?}: {p:?} vs {plain:?}"
                );
            }
        }
    }

    #[test]
    fn a_coloured_sheet_sticking_out_is_left_alone() {
        // the light green form turned so far that a corner lies outside the scan, and a white
        // sheet with a pale coloured block in the same place: neither is cut to a guess
        let turned = |j: Vec<u8>| {
            let img = image::load_from_memory(&j).unwrap().to_rgb8();
            // shift the page 30 px to the left: its left edge runs out of the scan
            let out = RgbImage::from_fn(img.width(), img.height(), |x, y| {
                *img.get_pixel((x + 30).min(img.width() - 1), y)
            });
            encode(&out)
        };
        let green = turned(colour_sheet([200.0, 235.0, 200.0], None, true));
        assert_eq!(crop_jpeg(&green).unwrap(), None);
        let block = turned(colour_sheet(
            [250.0; 3],
            Some((NOTES[0], [0.2, 0.2, 0.8, 0.6])),
            true,
        ));
        assert_eq!(crop_jpeg(&block).unwrap(), None);
    }

    #[test]
    fn broken_jpeg_is_an_error() {
        assert!(crop_jpeg(&[0xff, 0xd8, 1, 2, 3]).is_err());
    }
}
