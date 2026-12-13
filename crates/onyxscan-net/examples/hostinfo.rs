//! Developer tool: `cargo run -p onyxscan-net --example hostinfo -- <scanner ip>`.
fn main() {
    let ip: std::net::Ipv4Addr = std::env::args().nth(1).expect("ip").parse().expect("ip");
    let mac = onyxscan_net::host::adapter_mac(ip);
    println!(
        "mac: {:?}",
        mac.map(|m| m.map(|b| format!("{b:02X}")).join("-"))
    );
    println!(
        "targets: {}",
        onyxscan_net::host::discovery_targets(52217).len()
    );
}
