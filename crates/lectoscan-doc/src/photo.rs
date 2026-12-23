//! Gentle automatic improvement of scanned photos: white balance and contrast on faded prints,
//! without visible highlight or shadow clipping and without changing documents or single-colour
//! scenes.
//!
//! 1. **Guards**: tiny or flat pictures (such as a blank white page) and pages that look like a
//!    document (mostly light, near-neutral paper with few mid-tones) are left unchanged.
//! 2. **Contrast**: the 1st and 99th percentiles across the channels set the shadow and highlight
//!    window, pulled partway ([`CONTRAST_STRENGTH`]) toward [`BLACK_TARGET`] and [`WHITE_TARGET`].
//!    High-key scenes (snow) keep their light shadows; low-key scenes (night) keep their dark
//!    highlights.
//! 3. **White balance**: each channel's own 1st and 99th percentiles are blended toward the shared
//!    window with limited strength ([`WB_STRENGTH`]). The blend fades to zero when the picture is
//!    very dark or very light, when almost all coloured pixels sit in a single 90-degree hue arc
//!    (sunset, snow, night, single-colour mood), or when the highlight channel ratio is extreme.
//! 4. **No clipping**: each channel maps through a monotonic 256-entry lookup table whose slope is
//!    capped at [`MAX_GAIN`] and whose shadow and highlight tails roll off smoothly to 0 and 255
//!    instead of hard-clipping values outside the 1st–99th percentile band.

use image::RgbImage;

/// Low and high percentiles used to find the photo's tonal window.
const LOW_PERCENTILE: f32 = 0.01;
const HIGH_PERCENTILE: f32 = 0.99;
/// Pictures narrower than this luminance span (0..255) are flat (blank paper, solid colour).
const MIN_SPAN: f32 = 16.0;

/// Light, near-neutral paper pixels used by the document guard.
const PAPER_LUMA: usize = 210;
const PAPER_CHROMA: u8 = 40;
/// Mid-tone luminance band (as in [`crate::tone`]): photos have plenty, print on paper has few.
const MID_LOW: usize = 65;
const MID_HIGH: usize = 210;
/// A page with at least this share of light paper and at most [`DOC_MAX_MIDTONE`] mid-tones is a
/// document or blank page and stays unchanged.
const DOC_PAPER_SHARE: f32 = 0.60;
const DOC_MAX_MIDTONE: f32 = 0.15;

/// Minimum channel spread for a pixel to count in the 12-sector hue histogram.
const HUE_CHROMA: u8 = 12;
/// Share of coloured pixels inside the tightest 90-degree hue arc: below `LOW` white balance
/// runs at full strength, above `HIGH` it fades to zero (single-colour scenes such as sunset).
const HUE_ARC_LOW: f32 = 0.75;
const HUE_ARC_HIGH: f32 = 0.90;

/// Median luminance thresholds that protect low-key (night) and high-key (snow) scenes.
const LOW_KEY_LOW: f32 = 60.0;
const LOW_KEY_HIGH: f32 = 95.0;
const HIGH_KEY_LOW: f32 = 165.0;
const HIGH_KEY_HIGH: f32 = 195.0;
/// Additional guard on the 1st and 99th percentiles so shaded snow shadows are never dragged dark
/// and dim night scenes without lights are never lifted to grey.
const SHADOW_HIGH_LOW: f32 = 95.0;
const SHADOW_HIGH_HIGH: f32 = 130.0;
const HIGHLIGHT_LOW_LO: f32 = 125.0;
const HIGHLIGHT_LOW_HI: f32 = 165.0;

/// Ratio of brightest to darkest channel at the 99th percentile: faded prints stay modest, while
/// saturated coloured scenes (sunsets, stage lighting) reach higher ratios and keep their tint.
const CAST_RATIO_LOW: f32 = 1.65;
const CAST_RATIO_HIGH: f32 = 2.30;

/// Target shadow and highlight levels (with headroom below 255 and above 0 to avoid clipping).
const BLACK_TARGET: f32 = 12.0;
const WHITE_TARGET: f32 = 244.0;
/// Outer headroom limits that the middle segment never crosses unless the input already lies there.
const SHADOW_HEADROOM: f32 = 6.0;
const HIGHLIGHT_HEADROOM: f32 = 249.0;

/// Limited strength of contrast and white-balance adjustments.
const CONTRAST_STRENGTH: f32 = 0.55;
const WB_STRENGTH: f32 = 0.65;
/// Maximum linear slope in the middle band so gentle casts or mist never look harsh.
const MAX_GAIN: f32 = 1.50;
/// Smallest maximum LUT shift (in 0..255 steps) worth re-encoding the image for.
const MIN_CHANGE: u8 = 3;

/// Improves a scanned photo in place with gentle white balance and contrast; see the module
/// description. Returns `true` if any pixel changed, `false` when the picture stays as scanned
/// (already balanced, single-colour where nothing should move, flat, or a white document page).
pub fn enhance(img: &mut RgbImage) -> bool {
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w < 4 || h < 4 {
        return false;
    }
    let stats = Stats::collect(img);
    if stats.samples == 0 {
        return false;
    }

    let l_lo = percentile(&stats.luma, stats.samples, LOW_PERCENTILE);
    let l_med = percentile(&stats.luma, stats.samples, 0.5);
    let l_hi = percentile(&stats.luma, stats.samples, HIGH_PERCENTILE);
    if l_hi - l_lo < MIN_SPAN {
        return false;
    }

    let paper_share = stats.light_neutral as f32 / stats.samples as f32;
    let mid_share = stats.midtone as f32 / stats.samples as f32;
    if paper_share >= DOC_PAPER_SHARE && mid_share <= DOC_MAX_MIDTONE {
        return false;
    }

    let c_lo: [f32; 3] =
        std::array::from_fn(|c| percentile(&stats.hist[c], stats.samples, LOW_PERCENTILE));
    let c_hi: [f32; 3] =
        std::array::from_fn(|c| percentile(&stats.hist[c], stats.samples, HIGH_PERCENTILE));
    let min_lo = c_lo[0].min(c_lo[1]).min(c_lo[2]);
    let max_hi = c_hi[0].max(c_hi[1]).max(c_hi[2]);
    let min_hi = c_hi[0].min(c_hi[1]).min(c_hi[2]);

    let dark_allow = (1.0 - smoothstep(HIGH_KEY_LOW, HIGH_KEY_HIGH, l_med))
        * (1.0 - smoothstep(SHADOW_HIGH_LOW, SHADOW_HIGH_HIGH, min_lo));
    let bright_allow = smoothstep(LOW_KEY_LOW, LOW_KEY_HIGH, l_med)
        * smoothstep(HIGHLIGHT_LOW_LO, HIGHLIGHT_LOW_HI, max_hi);
    let out_lo = min_lo - (min_lo - BLACK_TARGET).max(0.0) * CONTRAST_STRENGTH * dark_allow;
    let out_hi = max_hi + (WHITE_TARGET - max_hi).max(0.0) * CONTRAST_STRENGTH * bright_allow;

    let key_trust = smoothstep(LOW_KEY_LOW, LOW_KEY_HIGH, l_med)
        * (1.0 - smoothstep(HIGH_KEY_LOW, HIGH_KEY_HIGH, l_med));
    let hue_trust = hue_diversity_trust(&stats);
    let cast_ratio = max_hi / min_hi.max(1.0);
    let cast_trust = 1.0 - smoothstep(CAST_RATIO_LOW, CAST_RATIO_HIGH, cast_ratio);
    let wb = WB_STRENGTH * key_trust * hue_trust * cast_trust;

    let luts: [[u8; 256]; 3] = std::array::from_fn(|c| {
        let in_lo = min_lo + wb * (c_lo[c] - min_lo);
        let in_hi = max_hi + wb * (c_hi[c] - max_hi);
        channel_lut(in_lo, in_hi, out_lo, out_hi)
    });

    let max_diff = luts
        .iter()
        .flat_map(|t| t.iter().enumerate())
        .map(|(v, &mapped)| (v as u8).abs_diff(mapped))
        .max()
        .unwrap_or(0);
    if max_diff <= MIN_CHANGE {
        return false;
    }

    let mut changed = false;
    for p in img.pixels_mut() {
        for (v, table) in p.0.iter_mut().zip(&luts) {
            let next = table[usize::from(*v)];
            if *v != next {
                *v = next;
                changed = true;
            }
        }
    }
    changed
}

/// Colour and luminance statistics collected in one pass over the image.
struct Stats {
    hist: [[u64; 256]; 3],
    luma: [u64; 256],
    hue_bins: [u64; 12],
    samples: u64,
    coloured: u64,
    light_neutral: u64,
    midtone: u64,
}

impl Stats {
    fn collect(img: &RgbImage) -> Self {
        let (w, h) = (img.width() as usize, img.height() as usize);
        let stride = if w * h > 1_000_000 { 2 } else { 1 };
        let mut s = Stats {
            hist: [[0; 256]; 3],
            luma: [0; 256],
            hue_bins: [0; 12],
            samples: 0,
            coloured: 0,
            light_neutral: 0,
            midtone: 0,
        };
        for row in img.as_raw().chunks_exact(w * 3).step_by(stride) {
            for p in row.as_chunks::<3>().0.iter().step_by(stride) {
                let (r, g, b) = (p[0], p[1], p[2]);
                s.hist[0][usize::from(r)] += 1;
                s.hist[1][usize::from(g)] += 1;
                s.hist[2][usize::from(b)] += 1;
                let l = ((77 * u32::from(r) + 150 * u32::from(g) + 29 * u32::from(b) + 128) >> 8)
                    as usize;
                s.luma[l] += 1;
                let max_c = r.max(g).max(b);
                let min_c = r.min(g).min(b);
                let chroma = max_c - min_c;
                if l >= PAPER_LUMA && chroma <= PAPER_CHROMA {
                    s.light_neutral += 1;
                }
                if (MID_LOW..=MID_HIGH).contains(&l) {
                    s.midtone += 1;
                }
                if chroma >= HUE_CHROMA {
                    s.coloured += 1;
                    s.hue_bins[hue_bin(r, g, b, max_c, chroma)] += 1;
                }
                s.samples += 1;
            }
        }
        s
    }
}

/// Maps a coloured pixel (`chroma > 0`) into one of 12 hue sectors of 30 degrees each.
fn hue_bin(r: u8, g: u8, b: u8, max_c: u8, chroma: u8) -> usize {
    let c = f32::from(chroma);
    let h = if max_c == r {
        ((f32::from(g) - f32::from(b)) / c).rem_euclid(6.0)
    } else if max_c == g {
        (f32::from(b) - f32::from(r)) / c + 2.0
    } else {
        (f32::from(r) - f32::from(g)) / c + 4.0
    };
    ((h * 2.0) as usize).min(11)
}

/// Trust in white balance from hue spread: 1 when colours span multiple hues, 0 when nearly all
/// coloured pixels sit in one 90-degree arc (sunset, snow, night, single-colour photo).
fn hue_diversity_trust(stats: &Stats) -> f32 {
    if stats.coloured * 20 < stats.samples {
        return 1.0;
    }
    let mut best_arc = 0u64;
    for start in 0..12 {
        let arc = stats.hue_bins[start]
            + stats.hue_bins[(start + 1) % 12]
            + stats.hue_bins[(start + 2) % 12];
        best_arc = best_arc.max(arc);
    }
    let share = best_arc as f32 / stats.coloured as f32;
    1.0 - smoothstep(HUE_ARC_LOW, HUE_ARC_HIGH, share)
}

/// Value `0..=255` at `fraction` (`0.0..=1.0`) of `hist` (sum `total`).
fn percentile(hist: &[u64; 256], total: u64, fraction: f32) -> f32 {
    let target = (total as f64 * f64::from(fraction)).max(1.0);
    let mut acc = 0u64;
    for (v, &count) in hist.iter().enumerate() {
        acc += count;
        if acc as f64 >= target {
            return v as f32;
        }
    }
    255.0
}

/// Smooth 0-to-1 ramp between `edge0` and `edge1`.
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Monotonic per-channel lookup table mapping `[in_lo, in_hi]` toward `[out_lo, out_hi]` with
/// capped slope and smooth toe/shoulder roll-off to 0 and 255.
fn channel_lut(in_lo: f32, in_hi: f32, mut out_lo: f32, mut out_hi: f32) -> [u8; 256] {
    let in_span = in_hi - in_lo;
    if in_span < MIN_SPAN {
        return std::array::from_fn(|v| v as u8);
    }
    let max_span = in_span * MAX_GAIN;
    if out_hi - out_lo > max_span {
        let mid = 0.5 * (out_lo + out_hi);
        out_lo = mid - 0.5 * max_span;
        out_hi = mid + 0.5 * max_span;
    }
    let lo_floor = in_lo.min(SHADOW_HEADROOM);
    let hi_ceil = in_hi.max(HIGHLIGHT_HEADROOM);
    out_lo = out_lo.clamp(lo_floor, in_lo);
    out_hi = out_hi.clamp(in_hi, hi_ceil);
    let out_span = out_hi - out_lo;
    std::array::from_fn(|v| {
        let x = v as f32;
        let y = if x <= in_lo {
            if in_lo > 0.0 {
                x * (out_lo / in_lo)
            } else {
                0.0
            }
        } else if x >= in_hi {
            if in_hi < 255.0 {
                out_hi + (x - in_hi) * (255.0 - out_hi) / (255.0 - in_hi)
            } else {
                255.0
            }
        } else {
            out_lo + (x - in_lo) * out_span / in_span
        };
        y.round().clamp(0.0, 255.0) as u8
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    /// A well-exposed, colourful outdoor scene: blue sky, neutral white clouds, terracotta wall
    /// with a dark doorway, neutral grey stone wall, green trees with shade, sunlit grass and
    /// light gravel path.
    fn good_scene() -> RgbImage {
        let (w, h) = (240u32, 180u32);
        RgbImage::from_fn(w, h, |x, y| {
            let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
            let rgb = if y < 70 {
                let c1 = (fx - 0.30).hypot((fy - 0.16) * 1.5);
                let c2 = (fx - 0.72).hypot((fy - 0.20) * 1.5);
                let d = c1.min(c2);
                if d < 0.14 {
                    let v = 238.0 + 9.0 * (1.0 - d / 0.14);
                    [v, v, (v + 1.0).min(248.0)]
                } else {
                    [75.0 + 45.0 * fy, 140.0 + 40.0 * fy, 215.0 + 25.0 * fy]
                }
            } else if y < 115 {
                if x < 84 {
                    if (34..54).contains(&x) && y >= 88 {
                        [14.0, 15.0, 16.0]
                    } else {
                        [195.0 + 20.0 * fx, 68.0 + 15.0 * fy, 58.0 + 10.0 * fy]
                    }
                } else if x < 156 {
                    let g = 128.0 + (x - 84) as f32 / 4.0;
                    [g, g, g]
                } else if y >= 105 {
                    [12.0, 16.0, 14.0]
                } else {
                    [
                        32.0 + 25.0 * (fx - 0.65),
                        85.0 + 35.0 * (fy - 0.4),
                        36.0 + 15.0 * (fx - 0.65),
                    ]
                }
            } else if (100..140).contains(&x) {
                [185.0, 184.0, 181.0]
            } else {
                [
                    58.0 + 30.0 * fx,
                    128.0 + 35.0 * (fy - 0.64),
                    48.0 + 20.0 * fx,
                ]
            };
            Rgb(rgb.map(|v| v.round().clamp(0.0, 255.0) as u8))
        })
    }

    /// Simulates a faded, yellowed print of `src`: lifted blacks, compressed highlights and a
    /// yellow cast from faded blue dye.
    fn fade_and_yellow(src: &RgbImage) -> RgbImage {
        RgbImage::from_fn(src.width(), src.height(), |x, y| {
            let p = src.get_pixel(x, y).0;
            Rgb([
                (48.0 + 0.68 * f32::from(p[0])).round().clamp(0.0, 255.0) as u8,
                (44.0 + 0.65 * f32::from(p[1])).round().clamp(0.0, 255.0) as u8,
                (28.0 + 0.50 * f32::from(p[2])).round().clamp(0.0, 255.0) as u8,
            ])
        })
    }

    fn mean_abs_diff(a: &RgbImage, b: &RgbImage) -> f32 {
        let sum: u64 = a
            .as_raw()
            .iter()
            .zip(b.as_raw())
            .map(|(&x, &y)| u64::from(x.abs_diff(y)))
            .sum();
        sum as f32 / a.as_raw().len() as f32
    }

    fn luma_stats(img: &RgbImage) -> (f32, f32) {
        let n = (img.width() * img.height()) as f64;
        let (mut sum, mut sum2) = (0.0f64, 0.0f64);
        for p in img.pixels() {
            let l = 0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2]);
            sum += l;
            sum2 += l * l;
        }
        let mean = sum / n;
        let std = (sum2 / n - mean * mean).max(0.0).sqrt();
        (mean as f32, std as f32)
    }

    fn region_mean(img: &RgbImage, x0: u32, y0: u32, x1: u32, y1: u32) -> [f32; 3] {
        let mut sum = [0.0f64; 3];
        let mut n = 0u64;
        for y in y0..y1 {
            for x in x0..x1 {
                let p = img.get_pixel(x, y).0;
                for (s, v) in sum.iter_mut().zip(p) {
                    *s += f64::from(v);
                }
                n += 1;
            }
        }
        sum.map(|s| (s / n as f64) as f32)
    }

    fn paint_patch(img: &mut RgbImage, x0: u32, y0: u32, size: u32, rgb: [u8; 3]) {
        for y in y0..y0 + size {
            for x in x0..x0 + size {
                img.put_pixel(x, y, Rgb(rgb));
            }
        }
    }

    #[test]
    fn a_faded_yellowed_photo_improves_without_clipping() {
        let orig = good_scene();
        let faded = fade_and_yellow(&orig);
        let mut with_probes = faded.clone();
        // tiny highlight and shadow probes outside the 1st..99th percentile band
        paint_patch(&mut with_probes, 4, 4, 4, [230, 224, 185]);
        paint_patch(&mut with_probes, 10, 4, 4, [248, 244, 215]);
        paint_patch(&mut with_probes, 4, 170, 4, [28, 26, 18]);
        paint_patch(&mut with_probes, 10, 170, 4, [12, 11, 8]);

        let before_err = mean_abs_diff(&faded, &orig);
        let (_, before_contrast) = luma_stats(&faded);
        let wall_before = region_mean(&faded, 90, 80, 150, 110);
        let cast_before = (wall_before[0] - wall_before[2]).abs();

        let mut enhanced = with_probes.clone();
        assert!(enhance(&mut enhanced));

        // error against the un-faded original drops clearly, contrast rises, neutral grey cast
        // drops markedly
        let after_err = mean_abs_diff(&enhanced, &orig);
        let (_, after_contrast) = luma_stats(&enhanced);
        let wall_after = region_mean(&enhanced, 90, 80, 150, 110);
        let cast_after = (wall_after[0] - wall_after[2]).abs();

        assert!(
            after_err < before_err * 0.65,
            "MAE {before_err:.1} -> {after_err:.1}"
        );
        assert!(
            after_contrast > before_contrast * 1.15,
            "contrast {before_contrast:.1} -> {after_contrast:.1}"
        );
        assert!(
            cast_after < cast_before * 0.65,
            "grey cast {cast_before:.1} -> {cast_after:.1}"
        );

        // highlight and shadow probes stay unclipped and keep their distinction
        let hi_a = enhanced.get_pixel(5, 5).0;
        let hi_b = enhanced.get_pixel(11, 5).0;
        assert!(hi_b.iter().all(|&v| v < 255), "highlight clipped: {hi_b:?}");
        assert!(
            hi_a.iter().zip(hi_b).all(|(&a, b)| b > a),
            "highlights merged: {hi_a:?} vs {hi_b:?}"
        );

        let lo_a = enhanced.get_pixel(5, 171).0;
        let lo_b = enhanced.get_pixel(11, 171).0;
        assert!(lo_b.iter().all(|&v| v > 0), "shadow clipped: {lo_b:?}");
        assert!(
            lo_a.iter().zip(lo_b).all(|(&a, b)| b < a),
            "shadows merged: {lo_a:?} vs {lo_b:?}"
        );
    }

    #[test]
    fn a_good_photo_stays_nearly_unchanged() {
        let good = good_scene();
        let mut out = good.clone();
        let changed = enhance(&mut out);
        let diff = mean_abs_diff(&good, &out);
        assert!(!changed || diff < 2.0, "good photo changed by {diff:.2}");

        // a slightly softer but still well-balanced photo also barely moves
        let soft = RgbImage::from_fn(good.width(), good.height(), |x, y| {
            let p = good.get_pixel(x, y).0;
            Rgb(p.map(|v| (8.0 + 0.94 * f32::from(v)).round().clamp(0.0, 255.0) as u8))
        });
        let mut soft_out = soft.clone();
        enhance(&mut soft_out);
        let soft_diff = mean_abs_diff(&soft, &soft_out);
        assert!(soft_diff < 5.0, "soft good photo changed by {soft_diff:.2}");
    }

    #[test]
    fn sunset_snow_and_night_keep_their_colour() {
        // 1. Sunset: warm orange/red sky and dark warm silhouette
        let sunset = RgbImage::from_fn(240, 180, |x, y| {
            let (fx, fy) = (x as f32 / 240.0, y as f32 / 126.0);
            let rgb = if y < 126 {
                if (fx - 0.5).hypot(fy - 0.82) < 0.08 {
                    [252.0, 200.0, 95.0]
                } else {
                    [165.0 + 83.0 * fy, 62.0 + 103.0 * fy, 38.0 + 24.0 * fy]
                }
            } else if (84..156).contains(&x) {
                [175.0, 82.0, 34.0]
            } else {
                [36.0, 22.0, 18.0]
            };
            Rgb(rgb.map(|v| v.round().clamp(0.0, 255.0) as u8))
        });
        let mut out = sunset.clone();
        enhance(&mut out);
        let sky_before = region_mean(&sunset, 0, 10, 240, 110);
        let sky_after = region_mean(&out, 0, 10, 240, 110);
        assert!(
            sky_after[0] - sky_after[2] >= (sky_before[0] - sky_before[2]) * 0.90,
            "sunset lost warmth: {sky_before:?} -> {sky_after:?}"
        );
        assert!(
            mean_abs_diff(&sunset, &out) < 5.0,
            "sunset shifted too much"
        );

        // 2. Bright snow: cool blue-white snowfield with pale winter sky and small dark rocks
        let snow = RgbImage::from_fn(240, 180, |x, y| {
            let (fx, fy) = (x as f32 / 240.0, y as f32 / 180.0);
            if y < 54 {
                Rgb([178, 198, 232])
            } else if x < 40 && y >= 145 {
                Rgb([65, 74, 86])
            } else if (fx * 12.0 + fy * 6.0).sin() > 0.25 {
                Rgb([158, 178, 212])
            } else {
                Rgb([218, 228, 245])
            }
        });
        let mut out = snow.clone();
        enhance(&mut out);
        let snow_before = region_mean(&snow, 50, 60, 230, 170);
        let snow_after = region_mean(&out, 50, 60, 230, 170);
        let (snow_luma, _) = luma_stats(&out);
        assert!(snow_luma > 190.0, "snow darkened to {snow_luma:.1}");
        assert!(
            snow_after[2] - snow_after[0] >= (snow_before[2] - snow_before[0]) * 0.90,
            "snow lost cool tint: {snow_before:?} -> {snow_after:?}"
        );

        // 2b. Overcast shaded snow (no dark objects): shadows must not be dragged down to grey
        let overcast = RgbImage::from_fn(240, 180, |x, y| {
            let (fx, fy) = (x as f32 / 240.0, y as f32 / 180.0);
            if (fx * 10.0 + fy * 5.0).sin() > 0.0 {
                Rgb([182, 196, 222])
            } else {
                Rgb([146, 162, 194])
            }
        });
        let mut out = overcast.clone();
        enhance(&mut out);
        let oc_before = region_mean(&overcast, 0, 0, 240, 180);
        let oc_after = region_mean(&out, 0, 0, 240, 180);
        let (oc_luma, _) = luma_stats(&out);
        assert!(oc_luma > 170.0, "overcast snow darkened to {oc_luma:.1}");
        assert!(
            oc_after[2] - oc_after[0] >= (oc_before[2] - oc_before[0]) * 0.90,
            "overcast snow turned grey: {oc_before:?} -> {oc_after:?}"
        );

        // 3. Night: dark blue sky, dark skyline, a few warm lit windows
        let night = RgbImage::from_fn(240, 180, |x, y| {
            if y < 108 {
                let fy = y as f32 / 108.0;
                Rgb([
                    (14.0 + 12.0 * fy) as u8,
                    (20.0 + 16.0 * fy) as u8,
                    (42.0 + 24.0 * fy) as u8,
                ])
            } else if (130..136).contains(&y) && (10..15).contains(&(x % 32)) {
                Rgb([235, 190, 105])
            } else {
                Rgb([18, 22, 34])
            }
        });
        let mut out = night.clone();
        enhance(&mut out);
        let (night_luma, _) = luma_stats(&out);
        let sky_before = region_mean(&night, 0, 0, 240, 100);
        let sky_after = region_mean(&out, 0, 0, 240, 100);
        assert!(night_luma < 40.0, "night brightened to {night_luma:.1}");
        assert!(
            sky_after[2] - sky_after[0] >= (sky_before[2] - sky_before[0]) * 0.90,
            "night sky turned grey: {sky_before:?} -> {sky_after:?}"
        );
    }

    #[test]
    fn white_pages_and_documents_stay_unchanged() {
        // blank white page with light scanner noise
        let white = RgbImage::from_fn(240, 180, |x, y| {
            let n = ((x * 37 + y * 91) % 7) as i16 - 3;
            Rgb([
                (248 + n).clamp(0, 255) as u8,
                (248 + n).clamp(0, 255) as u8,
                (246 + n).clamp(0, 255) as u8,
            ])
        });
        let mut out = white.clone();
        assert!(!enhance(&mut out));
        assert_eq!(out, white);

        // cream paper with dark text-like strokes: a document, not a photo
        let doc = RgbImage::from_fn(240, 180, |x, y| {
            let in_body = (24..216).contains(&x) && (20..160).contains(&y);
            let ink = in_body && y % 14 < 3 && x % 7 < 4;
            if ink {
                Rgb([28, 30, 36])
            } else {
                Rgb([242, 235, 213])
            }
        });
        let mut out = doc.clone();
        assert!(!enhance(&mut out));
        assert_eq!(out, doc);
    }

    #[test]
    fn tiny_and_flat_images_stay_unchanged() {
        let mut tiny = RgbImage::from_pixel(3, 3, Rgb([120, 110, 90]));
        assert!(!enhance(&mut tiny));
        let flat = RgbImage::from_pixel(80, 60, Rgb([160, 145, 110]));
        let mut out = flat.clone();
        assert!(!enhance(&mut out));
        assert_eq!(out, flat);
    }
}
