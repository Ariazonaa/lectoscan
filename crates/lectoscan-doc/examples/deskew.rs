//! Developer tool: `cargo run -p lectoscan-doc --example deskew -- [--dpi 300] <a.jpg> ...`
//! prints for each scan the angle of its paper edges, the angle of its text lines on the page
//! as cut, and whether `prepare` would straighten it by its text. Writes nothing.

use lectoscan_doc::deskew::find_skew;

fn main() {
    let mut dpi = 300u16;
    let mut files = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--dpi" => dpi = args.next().and_then(|d| d.parse().ok()).expect("--dpi <n>"),
            _ => files.push(a),
        }
    }
    for path in files {
        let jpeg = std::fs::read(&path).expect("read");
        let img = lectoscan_doc::page::decode(&jpeg).expect("decode");
        let paper = lectoscan_doc::crop::find_paper(&jpeg).ok().flatten();
        let cut = lectoscan_doc::crop::crop_image(&img);
        let page = cut.as_ref().unwrap_or(&img);
        let t = std::time::Instant::now();
        let skew = find_skew(page, dpi);
        let ms = t.elapsed().as_millis();
        let turns = skew.is_some_and(|s| s.turns(cut.is_some()));
        println!(
            "{path}: edges {}, text {}, {} ({ms} ms)",
            paper.map_or("none".into(), |p| format!("{:+.2}°", p.angle)),
            skew.map_or("not text".into(), |s| format!(
                "{:+.2}° ({} lines, confidence {:.1}, {:.0} mm wide)",
                s.angle, s.lines, s.confidence, s.width_mm
            )),
            if turns { "TURNED" } else { "unchanged" }
        );
    }
}
