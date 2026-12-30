//! What a scanner can do.

use std::borrow::Cow;

use lectoscan_net::Model;

/// What is seen around the paper in a scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Background {
    /// A ScanSnap's light grey: the paper can be cut out.
    ScanSnap,
    /// Not known: a cut could take part of the page.
    Unknown,
}

/// What a scanner can do, as it says itself or as is known of its model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Abilities {
    /// It has a glass to lay a page on.
    pub glass: bool,
    /// It has a feeder.
    pub feeder: bool,
    /// Its feeder reads both sides in one pass.
    pub both_sides: bool,
    /// The resolutions it takes, in dpi.
    pub dpis: Cow<'static, [u16]>,
    /// Lectoscan hears of its Scan button.
    pub button: bool,
    /// It tells whether paper is in the feeder without scanning.
    pub tells_paper: bool,
    /// It counts its pages.
    pub counters: bool,
    pub background: Background,
}

impl Abilities {
    /// A ScanSnap's.
    pub(crate) fn of(model: &Model) -> Abilities {
        Abilities {
            glass: false,
            feeder: true,
            both_sides: model.duplex,
            dpis: Cow::Borrowed(model.dpis),
            button: true,
            tells_paper: true,
            counters: model.counters,
            background: Background::ScanSnap,
        }
    }

    /// The resolution it takes that is closest to `dpi`, the finer of two as close.
    pub fn nearest_dpi(&self, dpi: u16) -> u16 {
        let near = self.dpis.iter().copied();
        near.min_by_key(|d| (d.abs_diff(dpi), u16::MAX - d))
            .unwrap_or(dpi)
    }

    /// Whether looking at the scanner while nobody scans tells anything.
    pub fn worth_asking(&self) -> bool {
        self.button || self.tells_paper
    }
}

#[cfg(test)]
mod tests {
    use lectoscan_proto::model::KNOWN;

    use super::*;

    #[test]
    fn every_scansnap_feeds_and_has_a_button() {
        for m in KNOWN {
            let a = Abilities::of(m);
            assert!(a.feeder && !a.glass && a.worth_asking(), "{}", m.name);
            assert_eq!(a.both_sides, m.duplex, "{}", m.name);
            assert_eq!(a.background, Background::ScanSnap);
            assert!(!a.dpis.is_empty());
            for dpi in [75, 150, 200, 250, 300, 400, 600, 1200] {
                assert_eq!(a.nearest_dpi(dpi), m.nearest_dpi(dpi), "{} {dpi}", m.name);
            }
        }
    }
}
