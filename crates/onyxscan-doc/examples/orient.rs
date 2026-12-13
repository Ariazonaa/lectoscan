//! Developer tool: `cargo run -p onyxscan-doc --example orient -- <a.jpg> ...` prints the turn.

fn main() {
    for path in std::env::args().skip(1) {
        let jpeg = std::fs::read(&path).expect("read");
        let t = std::time::Instant::now();
        let r = onyxscan_doc::orient::upright_rotation(&jpeg);
        println!("{path}: {r:?} ({} ms)", t.elapsed().as_millis());
    }
}
