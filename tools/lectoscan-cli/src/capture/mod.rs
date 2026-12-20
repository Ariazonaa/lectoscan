//! `lectoscan capture`: analyse and redact packet captures of ScanSnap Home and a scanner.

pub mod analyse;
pub mod net;
pub mod pcap;
pub mod redact;

use std::net::Ipv4Addr;
use std::path::Path;

fn read(path: &Path) -> Result<pcap::Capture, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    pcap::parse(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

fn octets(ips: &[Ipv4Addr]) -> Vec<[u8; 4]> {
    ips.iter().map(Ipv4Addr::octets).collect()
}

/// `lectoscan capture analyse`: prints the report; saves images and identifiers only when asked.
pub fn run_analyse(
    file: &Path,
    scanners: &[Ipv4Addr],
    images: Option<&Path>,
    ids: Option<&Path>,
) -> Result<(), String> {
    let cap = read(file)?;
    let found = net::scanners(&cap.packets, &octets(scanners))?;
    let a = analyse::analyse(&cap.packets, &found);
    for line in a.report.lines() {
        println!("{line}");
    }
    if let Some(dir) = images {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for (name, jpeg) in &a.images {
            let path = dir.join(name);
            std::fs::write(&path, jpeg).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        println!("{} images saved in {}", a.images.len(), dir.display());
    }
    if let Some(path) = ids {
        let text = serde_json::to_string_pretty(&serde_json::Value::Object(a.ids))
            .map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        println!(
            "Identifiers saved in {} (keep this file private)",
            path.display()
        );
    }
    Ok(())
}

/// `lectoscan capture redact`: writes the redacted copy and prints what was replaced.
pub fn run_redact(input: &Path, output: &Path, scanners: &[Ipv4Addr]) -> Result<(), String> {
    let same = match (input.canonicalize(), output.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    if same {
        return Err("the redacted copy needs a file name of its own".into());
    }
    let mut cap = read(input)?;
    let (bytes, s) = redact::redact(&mut cap, &octets(scanners))?;
    std::fs::write(output, bytes).map_err(|e| format!("{}: {e}", output.display()))?;
    println!("Redacted copy written: {}", output.display());
    println!(
        "  packets kept: {}, left out (not traffic with the scanner): {}",
        s.packets_kept, s.packets_dropped
    );
    println!(
        "  MAC addresses replaced: {} (in {} places)",
        s.macs, s.mac_places
    );
    println!(
        "  IPv4 addresses replaced: {} (in {} places)",
        s.ips, s.ip_places
    );
    println!(
        "  host, user and profile IDs replaced: {} (in {} places)",
        s.ids, s.id_places
    );
    println!(
        "  names, serial numbers and other texts replaced: {} (in {} places)",
        s.texts, s.text_places
    );
    println!("  images blanked: {} ({} bytes)", s.images, s.image_bytes);
    println!("  password fields cleared: {}", s.password_fields);
    println!("  other payloads blanked: {}", s.blanked_payloads);
    println!(
        "  checksums recomputed: {}, zeroed (cut-off packets): {}",
        s.checksums_fixed, s.checksums_zeroed
    );
    println!(
        "  file metadata left out (comments, interface names, ...): {}",
        s.metadata_removed
    );
    println!(
        "Before posting: open the copy in Wireshark and search (Edit > Find Packet, String, Packet bytes) \
         for your scanner's serial number, your computer's and your Wi-Fi's name and your user name; \
         none of them should be found."
    );
    Ok(())
}

#[cfg(test)]
mod redact_tests;
#[cfg(test)]
pub(crate) mod testcap;
