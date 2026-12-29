//! Developer tool: `cargo run -p lectoscan-doc --example page -- [--crop] [--clean] [--dpi 300]
//! [--out <folder>] <a.jpg> ...` prints for each 300 dpi scan whether it is blank (with the measured ink) and how
//! large it gets as grey JPEG, with and without cutting or cleaning the background. `--out
//! <folder>` also writes the pages as they became, `<a>.jpg` in colour and `<a>-gray.jpg`.

use lectoscan_doc::page::{Options, decode, prepare};
use lectoscan_doc::tone::Mode;

fn main() {
    let mut crop = false;
    let mut clean = false;
    let mut dpi = 300u16;
    let mut out: Option<std::path::PathBuf> = None;
    let mut files = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--crop" => crop = true,
            "--clean" => clean = true,
            "--dpi" => dpi = args.next().and_then(|d| d.parse().ok()).expect("--dpi <n>"),
            "--out" => out = Some(args.next().expect("--out <folder>").into()),
            _ => files.push(a),
        }
    }
    for path in files {
        let jpeg = std::fs::read(&path).expect("read");
        let t = std::time::Instant::now();
        let colour = prepare(
            &jpeg,
            Options {
                dpi,
                crop,
                straighten_text: crop,
                quality: Default::default(),
                mode: Mode::Color,
                clean,
                holes: false,
                sharpen: false,
                enhance_photo: false,
                photo_cut: false,
                find_pale: false,
            },
        );
        let ms = t.elapsed().as_millis();
        let (colour, img) = match colour {
            Ok(p) => {
                let img = match &p.jpeg {
                    Some(j) => decode(j).expect("decode"),
                    None => decode(&jpeg).expect("decode"),
                };
                (p, img)
            }
            Err(e) => {
                println!("{path}: {e}");
                continue;
            }
        };
        let ink = lectoscan_doc::blank::ink(&img, dpi);
        let t = std::time::Instant::now();
        let gray = prepare(
            &jpeg,
            Options {
                dpi,
                crop,
                straighten_text: crop,
                quality: Default::default(),
                mode: Mode::Gray,
                clean,
                holes: false,
                sharpen: false,
                enhance_photo: false,
                photo_cut: false,
                find_pale: false,
            },
        )
        .expect("grey");
        let gms = t.elapsed().as_millis();
        let colour_len = colour.jpeg.as_ref().map_or(jpeg.len(), Vec::len);
        let gray_len = gray.jpeg.as_ref().map_or(0, Vec::len);
        if let Some(dir) = &out {
            std::fs::create_dir_all(dir).expect("folder");
            let stem = std::path::Path::new(&path).file_stem().expect("file name");
            let stem = stem.to_string_lossy();
            for (name, page) in [
                (format!("{stem}.jpg"), &colour),
                (format!("{stem}-gray.jpg"), &gray),
            ] {
                std::fs::write(dir.join(name), page.jpeg.as_ref().unwrap_or(&jpeg)).expect("write");
            }
        }
        println!(
            "{path}: {} x {} px, {} (Inhalt {:.1} mm², Linien {:.1}, schwach {:.1}, dunkel {:.1}, Rand {:.1}); \
             Farbe {} KB, Grau {} KB ({:.0} %); {ms} / {gms} ms",
            colour.width,
            colour.height,
            if colour.blank { "LEER" } else { "Inhalt" },
            ink.content,
            ink.lines,
            ink.faint,
            ink.dark,
            ink.edge,
            colour_len / 1000,
            gray_len / 1000,
            gray_len as f64 * 100.0 / colour_len as f64,
        );
    }
}
