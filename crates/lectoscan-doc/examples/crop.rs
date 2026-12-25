//! Developer tool: `cargo run -p lectoscan-doc --example crop -- <a.jpg> ...` writes `<a>-crop.jpg`
//! and, cut as a photo, `<a>-photo.png`.

fn main() {
    for path in std::env::args().skip(1) {
        let jpeg = std::fs::read(&path).expect("read");
        let img = lectoscan_doc::page::decode(&jpeg).expect("decode");
        if let lectoscan_doc::crop::Cropped::Cut(p) = lectoscan_doc::crop::crop_photo(&img) {
            p.save(path.replace(".jpg", "-photo.png")).expect("write");
            println!("{path}: as a photo {} x {} px", p.width(), p.height());
        }
        let t = std::time::Instant::now();
        match lectoscan_doc::crop::crop_jpeg(&jpeg) {
            Ok(Some((out, w, h))) => {
                let p = lectoscan_doc::crop::find_paper(&jpeg).ok().flatten();
                let target = path.replace(".jpg", "-crop.jpg");
                std::fs::write(&target, out).expect("write");
                println!(
                    "{path}: {w} x {h} px, {:?}, {} ms",
                    p,
                    t.elapsed().as_millis()
                );
            }
            Ok(None) => println!("{path}: bleibt wie es ist ({} ms)", t.elapsed().as_millis()),
            Err(e) => println!("{path}: {e}"),
        }
    }
}
