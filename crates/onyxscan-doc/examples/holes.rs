//! Developer tool: `cargo run -p onyxscan-doc --example holes -- [--dpi 300] [--out <folder>]
//! <a.jpg> ...` cuts each scan to its paper (as a scan with cutting does) and prints the punch
//! holes found on it (see `onyxscan_doc::holes`): their number, place in mm, size and the time
//! taken. Numbers only; with `--out` the filled pages are written there as JPEG for a look.

use std::path::PathBuf;
use std::time::Instant;

use onyxscan_doc::crop::crop_image;
use onyxscan_doc::holes::remove;
use onyxscan_doc::page::decode;

fn main() {
    let mut dpi = 300u16;
    let mut out: Option<PathBuf> = None;
    let mut files = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--dpi" => dpi = args.next().and_then(|d| d.parse().ok()).expect("--dpi <n>"),
            "--out" => out = args.next().map(PathBuf::from),
            _ => files.push(a),
        }
    }
    let k = f32::from(dpi) / 25.4;
    for (n, path) in files.iter().enumerate() {
        let jpeg = std::fs::read(path).expect("read");
        let img = decode(&jpeg).expect("decode");
        let mut img = crop_image(&img).unwrap_or(img);
        let t = Instant::now();
        let holes = remove(&mut img, dpi);
        let ms = t.elapsed().as_millis();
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
            "page {}: {} x {} px, {} holes in {ms} ms {}",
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
