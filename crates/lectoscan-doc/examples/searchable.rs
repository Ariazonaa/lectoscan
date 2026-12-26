//! Makes a scanned PDF searchable: `cargo run -p lectoscan-doc --example searchable -- in.pdf
//! out.pdf [language,…]`.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [from, to, rest @ ..] = args.as_slice() else {
        eprintln!("searchable <in.pdf> <out.pdf> [language,...]");
        std::process::exit(2);
    };
    let langs: Option<Vec<String>> = rest
        .first()
        .map(|l| l.split(',').map(str::to_owned).collect());
    let pdf = std::fs::read(from).expect("the PDF is read");
    match lectoscan_doc::pdf_ocr::make_searchable(&pdf, langs.as_deref(), &false.into()) {
        Ok(d) => {
            std::fs::write(to, &d.pdf).expect("the PDF is written");
            println!(
                "{} pages, {} read, {} had text",
                d.pages, d.read, d.had_text
            );
        }
        Err(e) => {
            eprintln!("{from}: {e}");
            std::process::exit(1);
        }
    }
}
