//! Prints the ScanSnap Home profiles installed for this user as Lectoscan would take them over.
//! Reads only; nothing is changed. Run with
//! `cargo run -p lectoscan-app --example scansnap_profiles`.

use lectoscan_app::scansnap_profiles::read_installed;

fn main() {
    let list = match read_installed() {
        Ok(list) => list,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };
    println!("{} profiles", list.len());
    for i in &list {
        let p = &i.profile;
        println!();
        println!("name:    {}", p.name);
        println!("folder:  {}", p.folder.display());
        println!("pattern: {}", p.name_pattern);
        println!("dpi:     {}", p.dpi);
        println!("colour:  {:?}", p.color);
        println!("sides:   {}", if p.duplex { "both" } else { "front" });
        println!("format:  {:?}", p.format);
        println!("ocr:     {}", p.ocr);
        for note in &i.notes {
            println!(
                "note:    {}",
                serde_json::to_string(note).unwrap_or_else(|e| e.to_string())
            );
        }
    }
}
