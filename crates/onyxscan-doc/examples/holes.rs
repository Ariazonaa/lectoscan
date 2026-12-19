//! Developer tool: `cargo run -p onyxscan-doc --example holes -- [--dpi 300] [--cut]
//! [--out <folder>] <a.jpg> ...` prints the punch holes found on each page as it is (with `--cut`
//! a scan straight from the scanner is first cut to its paper, as a scan with cutting does; a page
//! that was cut already must not be cut again: the cut then looks for a sheet inside it) (see `onyxscan_doc::holes`): their number, place in mm, size and the time
//! taken. Numbers only; with `--out` the filled pages are written there as JPEG for a look.

use std::path::PathBuf;
use std::time::Instant;

use onyxscan_doc::crop::crop_image;
use onyxscan_doc::holes::remove;
use onyxscan_doc::page::decode;

fn main() {
    let mut dpi = 300u16;
    let mut out: Option<PathBuf> = None;
    let mut cut = false;
    let mut files = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--dpi" => dpi = args.next().and_then(|d| d.parse().ok()).expect("--dpi <n>"),
            "--out" => out = args.next().map(PathBuf::from),
            "--cut" => cut = true,
            _ => files.push(a),
        }
    }
    let k = f32::from(dpi) / 25.4;
    for (n, path) in files.iter().enumerate() {
        let jpeg = std::fs::read(path).expect("read");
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
        // pixels changed farther than 2 mm beyond a hole's edge: a fill where none belongs
        let elsewhere = img
            .enumerate_pixels()
            .filter(|&(x, y, p)| {
                p != before.get_pixel(x, y)
                    && holes.iter().all(|h| {
                        let r = (h.width_mm.max(h.length_mm) / 2.0 + 2.0) * k;
                        (x as f32 - h.x).powi(2) + (y as f32 - h.y).powi(2) > r * r
                    })
            })
            .count();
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
