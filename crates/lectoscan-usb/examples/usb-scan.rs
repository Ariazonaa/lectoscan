//! Tries a ScanSnap over USB without the app.
//!
//! `usb-scan` lists the scanners and asks the first one what it can do; it moves no paper.
//! `usb-scan FOLDER [DPI] [simplex]` scans the feeder and writes the pages to FOLDER as JPEG.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use lectoscan_net::ScanSettings;
use lectoscan_usb::{UsbScanner, find};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// The first scanner; on Windows one with the scanner driver goes first.
fn connect() -> Result<UsbScanner, Box<dyn std::error::Error>> {
    #[cfg(windows)]
    if let Some(f) = lectoscan_usb::find_with_driver()?.first() {
        println!("found: {} (scanner driver)", f.model.name);
        return Ok(UsbScanner::open_with_driver(f)?);
    }
    let found = find()?;
    for f in &found {
        println!("found: {}", f.model.name);
    }
    let first = found.first().ok_or("no known scanner on USB")?;
    Ok(UsbScanner::open(first)?)
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut scanner = connect()?;
    let device = scanner.device();
    println!(
        "{} {}, firmware {}",
        device.vendor, device.product, device.revision
    );
    println!("{:?}", scanner.capabilities());
    println!("status {:02x?}", scanner.status()?);
    println!("paper in the feeder: {}", scanner.paper_loaded()?);
    let Some(folder) = args.first().map(PathBuf::from) else {
        return Ok(());
    };
    std::fs::create_dir_all(&folder)?;
    let settings = ScanSettings {
        dpi: args.get(1).map_or(Ok(300), |d| d.parse())?,
        duplex: args.get(2).is_none_or(|a| a != "simplex"),
        ..ScanSettings::DEFAULT
    };
    let start = Instant::now();
    let mut failed = None;
    let end = scanner.scan_each(settings, &AtomicBool::new(false), |p| {
        let name = format!("{:03}-{:?}.jpg", p.sheet, p.side).to_lowercase();
        println!(
            "{:6.1} s  {name}  {} x {}",
            start.elapsed().as_secs_f32(),
            p.width,
            p.height
        );
        if let Err(e) = std::fs::write(folder.join(name), &p.jpeg) {
            failed.get_or_insert(e);
        }
    });
    for w in scanner.warnings() {
        println!("refused: {w}");
    }
    println!("{:?}", end?);
    failed.map_or(Ok(()), |e| Err(e.into()))
}
