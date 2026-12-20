//! Developer tool: `cargo run -p lectoscan-doc --example orient -- <a.jpg> ...` prints the turn
//! (pages taken as 300 dpi).

fn main() {
    for path in std::env::args().skip(1) {
        let jpeg = std::fs::read(&path).expect("read");
        let t = std::time::Instant::now();
        let r = lectoscan_doc::orient::upright_rotation(&jpeg, 300);
        println!("{path}: {r:?} ({} ms)", t.elapsed().as_millis());
    }
}
