//! From SANE's frames to a JPEG page.

use image::codecs::jpeg::{JpegEncoder, PixelDensity};
use image::imageops::FilterType;
use image::{ExtendedColorType, RgbImage};
use lectoscan_net::Error;

use crate::device::{Device, Failure, Format, Parameters};

/// JPEG quality of a page: high, as profiles compress again later.
const QUALITY: u8 = 95;
/// Bytes read at once.
const CHUNK: usize = 256 << 10;
/// More than any real page has (A3 in colour at 600 dpi: 210 MB).
const MAX_BYTES: usize = 1 << 30;

fn protocol(what: &str) -> Error {
    Error::Protocol(format!("SANE: {what}"))
}

/// Reads one frame to its end; `None` when `go_on` says no after a part of it.
fn frame(
    d: &mut dyn Device,
    p: &Parameters,
    go_on: &mut dyn FnMut() -> bool,
) -> Result<Option<Vec<u8>>, Error> {
    let expected = p.lines.map(|l| l.saturating_mul(p.bytes_per_line));
    if p.bytes_per_line == 0 || expected.is_some_and(|n| n > MAX_BYTES) {
        return Err(protocol("the scanner names an impossible image size"));
    }
    let mut data = Vec::with_capacity(expected.unwrap_or(0));
    let mut buf = vec![0; CHUNK];
    loop {
        match d.read(&mut buf) {
            Ok(n) => data.extend_from_slice(&buf[..n]),
            Err(Failure::Eof) => return Ok(Some(data)),
            Err(e) => return Err(e.into_error()),
        }
        if !go_on() {
            return Ok(None);
        }
        if data.len() > MAX_BYTES {
            return Err(protocol("the image does not end"));
        }
    }
}

/// The samples of a frame's line, 8 bits each.
fn samples(line: &[u8], p: &Parameters, n: usize) -> Result<Vec<u8>, Error> {
    let v: Vec<u8> = match p.depth {
        8 => line.iter().copied().take(n).collect(),
        // two bytes in the computer's own order
        16 => line
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| (u16::from_ne_bytes(*b) >> 8) as u8)
            .take(n)
            .collect(),
        // black is 1, the first pixel in the highest bit
        1 => (0..n)
            .filter_map(|i| line.get(i / 8).map(|b| b >> (7 - i % 8) & 1))
            .map(|bit| if bit == 1 { 0 } else { 255 })
            .collect(),
        _ => return Err(protocol("an unknown number of bits per pixel")),
    };
    if v.len() < n {
        return Err(protocol("a line is shorter than its pixels"));
    }
    Ok(v)
}

/// Reads the page that was just started, all frames of it; `None` when `go_on`, asked after each
/// part, says no.
pub(crate) fn read(
    d: &mut dyn Device,
    go_on: &mut dyn FnMut() -> bool,
) -> Result<Option<RgbImage>, Error> {
    let mut rgb: Vec<u8> = Vec::new();
    let mut size = (0usize, 0usize);
    for nr in 0.. {
        if nr == 3 {
            return Err(protocol("more than three frames for a page"));
        }
        if nr > 0 {
            d.start().map_err(Failure::into_error)?;
        }
        let p = d.parameters().map_err(Failure::into_error)?;
        let Some(data) = frame(d, &p, go_on)? else {
            return Ok(None);
        };
        let width = p.pixels_per_line;
        let mut lines: Vec<&[u8]> = data.chunks(p.bytes_per_line).collect();
        let mut last = Vec::new();
        if let Some(l) = lines.last().copied()
            && l.len() < p.bytes_per_line
        {
            // a last line that is not whole is kept, white after its end
            lines.pop();
            last = l.to_vec();
            last.resize(p.bytes_per_line, if p.depth == 1 { 0 } else { 255 });
        }
        if !last.is_empty() {
            lines.push(&last);
        }
        if nr == 0 {
            size = (width, lines.len());
            if width.saturating_mul(lines.len()) > MAX_BYTES / 3 {
                return Err(protocol("the scanner names an impossible image size"));
            }
            rgb = vec![255; width * lines.len() * 3];
        }
        if width != size.0 || width == 0 {
            return Err(protocol("the frames of a page differ"));
        }
        for (line, out) in lines.iter().zip(rgb.chunks_exact_mut(width * 3)) {
            match p.format {
                Format::Rgb => out.copy_from_slice(&samples(line, &p, width * 3)?),
                Format::Gray => {
                    for (px, v) in out
                        .as_chunks_mut::<3>()
                        .0
                        .iter_mut()
                        .zip(samples(line, &p, width)?)
                    {
                        px.fill(v);
                    }
                }
                Format::Plane(k) => {
                    for (px, v) in out
                        .as_chunks_mut::<3>()
                        .0
                        .iter_mut()
                        .zip(samples(line, &p, width)?)
                    {
                        px[k] = v;
                    }
                }
            }
        }
        if p.last_frame || !matches!(p.format, Format::Plane(_)) {
            break;
        }
    }
    let (w, h) = (size.0 as u32, size.1 as u32);
    if h == 0 {
        return Err(Failure::Eof.into_error());
    }
    let img = RgbImage::from_raw(w, h, rgb).ok_or_else(|| protocol("image size"))?;
    Ok(Some(img))
}

/// The page as a JPEG at `dpi`, made smaller or larger when it was scanned at `real`.
pub(crate) fn jpeg(img: RgbImage, real: f64, dpi: u16) -> Result<(Vec<u8>, u32, u32), Error> {
    let scale = f64::from(dpi) / real;
    let img = if (scale - 1.0).abs() < 0.005 {
        img
    } else {
        let to = |n: u32| ((f64::from(n) * scale).round() as u32).clamp(1, 65_000);
        let (w, h) = (to(img.width()), to(img.height()));
        image::imageops::resize(&img, w, h, FilterType::Triangle)
    };
    let mut out = Vec::new();
    let mut enc = JpegEncoder::new_with_quality(&mut out, QUALITY);
    enc.set_pixel_density(PixelDensity::dpi(dpi));
    enc.encode(&img, img.width(), img.height(), ExtendedColorType::Rgb8)
        .map_err(|e| protocol(&format!("page not encoded: {e}")))?;
    Ok((out, img.width(), img.height()))
}
