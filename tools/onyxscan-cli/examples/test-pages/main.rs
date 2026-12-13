//! Test pages for the built-in test scanner (`ONYXSCAN_FAKE_IMAGES`), written as 150 dpi JPEGs.
//!
//! ```text
//! cargo run -p onyxscan-cli --example test-pages -- simple <folder>   p1.jpg .. p6.jpg
//! cargo run -p onyxscan-cli --example test-pages -- scans <folder>    p01.jpg .. p08.jpg
//! ```
//!
//! `simple`: six numbered pages (three sheets, front and back) for the app tests. `scans`: eight
//! made-up scans (invoice, receipt, business card, slightly askew on the grey feeder) for the
//! README screenshots. Fonts are bundled, nothing else is needed.

mod draw;
mod scans;
mod simple;

use image::RgbImage;
use image::codecs::jpeg::{JpegEncoder, PixelDensity};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "usage: test-pages <simple|scans> <folder>";

/// Writes the pages of `kind` into `dir` (created if missing); returns the files written.
fn generate(kind: &str, dir: &Path) -> Result<Vec<PathBuf>, String> {
    let fonts = draw::Fonts::load();
    let (pages, quality) = match kind {
        "simple" => (simple::pages(&fonts), 85),
        "scans" => (scans::pages(&fonts), 88),
        _ => return Err(USAGE.to_string()),
    };
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    pages
        .iter()
        .map(|(name, img)| {
            let path = dir.join(name);
            save_jpeg(&path, img, quality).map_err(|e| format!("{}: {e}", path.display()))?;
            Ok(path)
        })
        .collect()
}

fn save_jpeg(path: &Path, img: &RgbImage, quality: u8) -> image::ImageResult<()> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut enc = JpegEncoder::new_with_quality(file, quality);
    enc.set_pixel_density(PixelDensity::dpi(150));
    enc.encode_image(img)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [kind, dir] = args.as_slice() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match generate(kind, Path::new(dir)) {
        Ok(files) => {
            println!("{} pages in {dir}", files.len());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("onyxscan-test-pages-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// Size from decoding, density from the JFIF APP0 segment right after SOI.
    fn check_jpeg(path: &Path) -> (u32, u32) {
        let bytes = std::fs::read(path).unwrap();
        assert_eq!(
            &bytes[..4],
            &[0xff, 0xd8, 0xff, 0xe0],
            "{}: JFIF segment first",
            path.display()
        );
        assert_eq!(&bytes[6..11], b"JFIF\0");
        assert_eq!(bytes[13], 1, "density unit: dots per inch");
        assert_eq!(u16::from_be_bytes([bytes[14], bytes[15]]), 150);
        assert_eq!(u16::from_be_bytes([bytes[16], bytes[17]]), 150);
        let img = image::load_from_memory(&bytes).unwrap();
        (img.width(), img.height())
    }

    fn names(files: &[PathBuf]) -> Vec<String> {
        files
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn simple_writes_six_a4_pages_at_150_dpi() {
        let dir = temp_dir("simple");
        let files = generate("simple", &dir).unwrap();
        assert_eq!(
            names(&files),
            ["p1.jpg", "p2.jpg", "p3.jpg", "p4.jpg", "p5.jpg", "p6.jpg"]
        );
        for f in &files {
            assert_eq!(check_jpeg(f), (simple::WIDTH, simple::HEIGHT));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn scans_write_eight_feeder_wide_pages_at_150_dpi() {
        let dir = temp_dir("scans");
        let files = generate("scans", &dir).unwrap();
        let expected: Vec<String> = (1..=8).map(|i| format!("p{i:02}.jpg")).collect();
        assert_eq!(names(&files), expected);
        let receipt = (scans::mm(178.0) + scans::mm(16.0)) as u32;
        let card = scans::mm(73.0) as u32;
        let heights = [1868, 1868, 1868, 1868, receipt, receipt, card, card];
        for (f, h) in files.iter().zip(heights) {
            assert_eq!(check_jpeg(f), (scans::FEED_W, h), "{}", f.display());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unknown_kind_is_refused() {
        assert_eq!(
            generate("other", &temp_dir("other")),
            Err(USAGE.to_string())
        );
    }
}
