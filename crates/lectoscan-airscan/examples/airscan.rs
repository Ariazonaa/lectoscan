//! Looks for AirScan scanners, or scans with one:
//! `airscan` | `airscan <address> <folder> [dpi] [gray] [front]`

use std::time::Duration;

use lectoscan_airscan::{Area, Scanner, find};
use lectoscan_net::ScanSettings;
use lectoscan_proto::scsi::Side;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [address, folder, more @ ..] = &args[..] else {
        for f in tokio::task::spawn_blocking(|| find(Duration::from_secs(5))).await?? {
            println!("{}  {}  {}", f.name, f.address, f.uuid);
        }
        return Ok(());
    };
    let s = Scanner::open(address).await?;
    println!("{:#?}", s.capabilities());
    println!("paper: {:?}", s.paper_loaded().await?);
    let has = |w: &str| more.iter().any(|m| m == w);
    let settings = ScanSettings {
        dpi: more.iter().find_map(|m| m.parse().ok()).unwrap_or(300),
        color: !has("gray"),
        duplex: !has("front"),
        ..ScanSettings::DEFAULT
    };
    let start = std::time::Instant::now();
    let done = s.scan_each(settings, Area::A4, |p| {
        let side = if p.side == Side::Back {
            "back"
        } else {
            "front"
        };
        println!(
            "{:.1} s  sheet {} {side}  {} x {}  {} bytes",
            start.elapsed().as_secs_f32(),
            p.sheet,
            p.width,
            p.height,
            p.jpeg.len()
        );
        let file = format!("{folder}/{:03}-{side}.jpg", p.sheet);
        if let Err(e) = std::fs::write(&file, &p.jpeg) {
            eprintln!("{file}: {e}");
        }
    });
    println!("{:?}", done.await?);
    // the job is taken back in the background
    tokio::time::sleep(Duration::from_millis(500)).await;
    Ok(())
}
