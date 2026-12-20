//! Developer tool: `cargo run -p lectoscan-doc --example jpg2pdf -- [--ocr] <dpi> <out.pdf> <a.jpg>[:rot] ...`
//! Width and height are read from the JPEG frame header. With `--ocr` each page gets the
//! invisible text layer; the time for reading each page is printed.

use lectoscan_doc::{PdfPage, TextLine, read_text, write_pdf};

fn size(jpeg: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2;
    while i + 9 < jpeg.len() {
        let (m, len) = (
            jpeg[i + 1],
            usize::from(u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]])),
        );
        if (0xc0..=0xc3).contains(&m) {
            let h = u16::from_be_bytes([jpeg[i + 5], jpeg[i + 6]]);
            let w = u16::from_be_bytes([jpeg[i + 7], jpeg[i + 8]]);
            return Some((w.into(), h.into()));
        }
        i += 2 + len;
    }
    None
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let ocr = args.first().is_some_and(|a| a == "--ocr");
    if ocr {
        args.remove(0);
    }
    let dpi: u16 = args[0].parse().expect("dpi");
    let files: Vec<(Vec<u8>, u16)> = args[2..]
        .iter()
        .map(|a| {
            let (path, rot) = a
                .rsplit_once(':')
                .filter(|(_, r)| r.len() <= 3)
                .map_or((a.as_str(), 0), |(p, r)| (p, r.parse().unwrap()));
            (std::fs::read(path).expect("read"), rot)
        })
        .collect();
    let texts: Vec<Vec<TextLine>> = files
        .iter()
        .zip(&args[2..])
        .map(|((j, rot), name)| {
            if !ocr {
                return Vec::new();
            }
            let t = std::time::Instant::now();
            let lines = read_text(j, *rot, dpi).expect("ocr").unwrap_or_default();
            let words: usize = lines.iter().map(|l| l.words.len()).sum();
            println!("{name}: {words} Wörter, {} ms", t.elapsed().as_millis());
            lines
        })
        .collect();
    let pages: Vec<PdfPage> = files
        .iter()
        .zip(&texts)
        .map(|((j, rot), text)| {
            let (width, height) = size(j).expect("jpeg size");
            PdfPage {
                jpeg: j,
                ccitt: None,
                mrc: None,
                width,
                height,
                dpi,
                rotate: *rot,
                text,
            }
        })
        .collect();
    std::fs::write(&args[1], write_pdf(&pages).expect("pdf")).expect("write");
}
