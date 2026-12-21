//! The iX1600 path must not change by a single byte when other models are added: every TCP frame
//! the client sends to the test scanner during open, a PC scan, a button scan, a status poll, the
//! counter read and close is compared with a digest taken before the model profiles existed.

use lectoscan_net::fake::FakeScanner;
use lectoscan_net::{Identity, Session, Trigger};
use lectoscan_proto::ScanSettings;

fn identity() -> Identity {
    Identity {
        host_id: 0x1122334455667788u64.to_be_bytes(),
        host_mac: [2, 0, 0, 0, 0, 1],
        host_port: 55265,
        user_id: "u1".into(),
        prof_id: "p1".into(),
    }
}

fn fnv1a64(bytes: &[u8], mut h: u64) -> u64 {
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Digest of all frames; the local time and time-zone bias in registration bodies (frame bytes
/// 100..108 and 116..120 of command 0x11) are zeroed, as they change with every run.
fn digest(frames: &[(bool, Vec<u8>)]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325;
    for (scan, f) in frames {
        let mut f = f.clone();
        if !scan && f.get(8..12) == Some(&[0, 0, 0, 0x11]) && f.len() >= 120 {
            f[100..108].fill(0);
            f[116..120].fill(0);
        }
        h = fnv1a64(&[u8::from(*scan)], h);
        h = fnv1a64(&(f.len() as u32).to_be_bytes(), h);
        h = fnv1a64(&f, h);
    }
    h
}

#[tokio::test]
async fn the_ix1600_conversation_is_unchanged() {
    let (ep, h) = FakeScanner::start().await;
    h.pages(2);
    let mut s = Session::open(ep, identity()).await.unwrap();
    s.scan(ScanSettings::DEFAULT, Trigger::Pc).await.unwrap();
    h.pages(1);
    let gray600 = ScanSettings {
        color: false,
        dpi: 600,
        duplex: false,
        // the default: the iX1600 bytes stay as captured
        double_feed: true,
    };
    s.scan(gray600, Trigger::Button).await.unwrap();
    s.status().await.unwrap();
    s.read_counters().await.unwrap();
    s.close().await.unwrap();
    let frames = h.frames();
    // 0.2.1: one status poll (C2, 0x20 bytes) after each of the three sheets, as ScanSnap Home
    // does with double feed detection on (the overlap check); everything else as before
    assert_eq!(frames.len(), 59, "frame count");
    assert_eq!(
        format!("{:016x}", digest(&frames)),
        "334ba1782ee9ab12",
        "the iX1600 bytes changed"
    );
}

#[tokio::test]
async fn the_ix1600_pairing_is_unchanged() {
    use lectoscan_net::{PanelProfile, pair, read_users, selected_profile, write_profiles};
    use serde_json::json;
    let (ep, h) = FakeScanner::start().await;
    h.initial_list(
        json!({"conn_user":{"select":{"id":"1122334455667788","kind":1},
        "users":[{"app_ver":1,"host_id":"aaaaaaaaaaaaaaaa","name":"PC-A"}]},
        "profiles":[],"version":3}),
    );
    let id = identity();
    pair(ep, &id, |_| Ok(())).await.unwrap();
    let set = [PanelProfile::new("p1", "Dokument", 300, true, true)];
    write_profiles(ep, &id, &set, |_| Ok(())).await.unwrap();
    selected_profile(ep, &id).await.unwrap();
    read_users(ep, &id).await.unwrap();
    let frames = h.frames();
    assert_eq!(frames.len(), 24, "frame count");
    assert_eq!(
        format!("{:016x}", digest(&frames)),
        // "e7abba0197d168de" until the rename: the same bytes with the name "Onyxscan"
        "6cc8c7c7e846e31f",
        "the iX1600 pairing bytes changed"
    );
}
