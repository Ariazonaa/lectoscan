//! Developer tool for punch holes (see `lectoscan_doc::holes`):
//!
//! - `cargo run -p lectoscan-doc --example holes -- [--dpi 300] [--cut] [--out <folder>] <a.jpg>
//!   ...` prints the holes found on each page as it is: their number, place in mm, size, the time
//!   taken and the pixels changed farther than 2 mm from a hole. With `--cut` a scan straight
//!   from the scanner is first cut to its paper; a page that was cut already must not be cut
//!   again (the cut then looks for a sheet inside it). With `--out` the filled pages are written
//!   there as JPEG for a look.
//! - `… -- --prepare [--dpi 300] <scan.jpg> ...` prepares each scan straight from the scanner as
//!   the default document profile does (cut, straightened, cleaned, colour) once with and once
//!   without removing holes, and prints the holes filled and the pixels that differ farther than
//!   2 mm from them.
//!
//! Numbers only.

use std::path::PathBuf;
use std::time::Instant;

use lectoscan_doc::crop::crop_image;
use lectoscan_doc::holes::remove;
use lectoscan_doc::holes::{Hole, find};
use lectoscan_doc::page::{Options, decode, prepare};
use lectoscan_doc::tone::Mode;

/// Pixels that differ between `a` and `b` farther than 2 mm beyond the edge of each hole.
fn changed_elsewhere(a: &image::RgbImage, b: &image::RgbImage, holes: &[Hole], k: f32) -> usize {
    a.enumerate_pixels()
        .filter(|&(x, y, p)| {
            b.get_pixel_checked(x, y) != Some(p)
                && holes.iter().all(|h| {
                    let r = (h.width_mm.max(h.length_mm) / 2.0 + 2.0) * k;
                    (x as f32 - h.x).powi(2) + (y as f32 - h.y).powi(2) > r * r
                })
        })
        .count()
}

/// The default document profile: cut and straightened, cleaned, colour.
fn document(dpi: u16, holes: bool) -> Options {
    Options {
        dpi,
        crop: true,
        straighten_text: true,
        mode: Mode::Color,
        clean: true,
        holes,
        sharpen: false,
        enhance_photo: false,
        photo_cut: false,
        find_pale: false,
        quality: Default::default(),
    }
}

fn main() {
    let mut dpi = 300u16;
    let mut out: Option<PathBuf> = None;
    let mut cut = false;
    let mut whole = false;
    let mut files = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--dpi" => dpi = args.next().and_then(|d| d.parse().ok()).expect("--dpi <n>"),
            "--out" => out = args.next().map(PathBuf::from),
            "--cut" => cut = true,
            "--prepare" => whole = true,
            _ => files.push(a),
        }
    }
    let k = f32::from(dpi) / 25.4;
    for (n, path) in files.iter().enumerate() {
        let jpeg = std::fs::read(path).expect("read");
        if whole {
            let raw = decode(&jpeg).expect("decode");
            let at = find(&crop_image(&raw).unwrap_or(raw), dpi);
            let t = Instant::now();
            let with = prepare(&jpeg, document(dpi, true)).expect("prepare");
            let ms = t.elapsed().as_millis();
            let without = prepare(&jpeg, document(dpi, false)).expect("prepare");
            let img = |p: &lectoscan_doc::page::Prepared| {
                decode(p.jpeg.as_deref().unwrap_or(&jpeg)).expect("decode")
            };
            let (a, b) = (img(&with), img(&without));
            println!(
                "page {}: prepared {} x {} px in {ms} ms, {} holes filled, {} px changed elsewhere",
                n + 1,
                a.width(),
                a.height(),
                with.holes,
                changed_elsewhere(&a, &b, &at, k)
            );
            continue;
        }
        let img = decode(&jpeg).expect("decode");
        let mut img = if cut {
            crop_image(&img).unwrap_or(img)
        } else {
            img
        };
        let before = img.clone();
        let t = Instant::now();
        let holes = remove(&mut img, dpi);
        let ms = t.elapsed().as_millis();
        let elsewhere = changed_elsewhere(&img, &before, &holes, k);
        let list: Vec<String> = holes
            .iter()
            .map(|h| {
                format!(
                    "({:.0}, {:.0}) mm {:.1} x {:.1}",
                    h.x / k,
                    h.y / k,
                    h.width_mm,
                    h.length_mm
                )
            })
            .collect();
        println!(
            "page {}: {} x {} px, {} holes in {ms} ms, {elsewhere} px changed elsewhere {}",
            n + 1,
            img.width(),
            img.height(),
            holes.len(),
            list.join(", ")
        );
        if let Some(dir) = &out {
            let mut buf = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 90)
                .encode_image(&img)
                .expect("encode");
            std::fs::write(dir.join(format!("page{}.jpg", n + 1)), buf).expect("write");
        }
    }
}
