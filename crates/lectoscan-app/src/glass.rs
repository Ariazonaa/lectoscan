//! Whether the scanner's glass needs a wipe: dark streaks at the same place on several sheets (see
//! `lectoscan_doc::streaks`), looked at only when [`Settings::glass_check`] is on. The sheets
//! remembered are only places in millimetres, in memory, for each side of the paper (each has its
//! own glass).
//!
//! [`Settings::glass_check`]: crate::settings::Settings::glass_check

use lectoscan_proto::scsi::Side;
use std::collections::VecDeque;

/// So many sheets are remembered for each side…
const REMEMBERED: usize = 5;
/// …and with a streak at the same place on so many of them the glass is dirty.
const DIRTY: usize = 4;
/// When at most one of so many sheets in a row shows it, the glass is clean again (a printed line
/// can lie there by chance).
const CLEAN: usize = 3;
/// The same place (mm; measured: 0.2 mm between the outermost of 12 sheets).
const SAME_MM: f32 = 0.15;

/// The last sheets' streaks on one side of the paper.
#[derive(Debug, Default)]
struct Glass {
    sheets: VecDeque<Vec<f32>>,
    /// Where the streak lies that says the glass is dirty.
    dirty: Option<f32>,
}

impl Glass {
    fn sheet(&mut self, streaks: Vec<f32>) {
        self.sheets.push_back(streaks);
        if self.sheets.len() > REMEMBERED {
            self.sheets.pop_front();
        }
        let has = |s: &Vec<f32>, at: f32| s.iter().any(|x| (x - at).abs() <= SAME_MM);
        let on = |at: f32| self.sheets.iter().filter(|s| has(s, at)).count();
        if let Some(at) = self
            .sheets
            .iter()
            .flatten()
            .copied()
            .find(|&at| on(at) >= DIRTY)
        {
            self.dirty = Some(at);
        } else if let Some(at) = self.dirty
            && self
                .sheets
                .iter()
                .rev()
                .take(CLEAN)
                .filter(|s| has(s, at))
                .count()
                <= 1
        {
            self.dirty = None;
        }
    }
}

/// The last sheets on both sides.
#[derive(Debug, Default)]
pub struct GlassWatch {
    front: Glass,
    back: Glass,
}

impl GlassWatch {
    /// A scanned side of a sheet and where its dark streaks lie (mm). Returns whether the glass
    /// counts as dirty only since now.
    pub fn sheet(&mut self, side: Side, streaks: Vec<f32>) -> bool {
        let before = self.dirty();
        match side {
            Side::Front => self.front.sheet(streaks),
            Side::Back => self.back.sheet(streaks),
        }
        !before && self.dirty()
    }

    /// Whether the glass needs a wipe.
    pub fn dirty(&self) -> bool {
        self.front.dirty.is_some() || self.back.dirty.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_of_five_sheets_with_a_streak_at_the_same_place_are_dirt() {
        let mut g = GlassWatch::default();
        for at in [58.4, 58.3] {
            assert!(!g.sheet(Side::Front, vec![12.0, at]));
        }
        assert!(!g.sheet(Side::Front, Vec::new()));
        assert!(!g.sheet(Side::Front, vec![58.35]));
        assert!(g.sheet(Side::Front, vec![58.4, 90.0]), "told once");
        assert!(!g.sheet(Side::Front, vec![58.4]), "not again");
        assert!(g.dirty());
        // wiped: sheets without it, one with a printed line elsewhere
        g.sheet(Side::Front, vec![30.0]);
        assert!(g.dirty());
        g.sheet(Side::Front, Vec::new());
        assert!(!g.dirty());
        // a line there by chance does not bring it back
        g.sheet(Side::Front, vec![58.4]);
        assert!(!g.dirty());
    }

    #[test]
    fn lines_that_move_with_the_paper_or_lie_on_different_sides_are_none() {
        let mut g = GlassWatch::default();
        for at in [20.0, 20.4, 19.1, 21.0, 20.7, 19.6, 20.2, 18.8] {
            assert!(!g.sheet(Side::Front, vec![at]));
        }
        for side in [Side::Front, Side::Back, Side::Front, Side::Back, Side::Back] {
            assert!(!g.sheet(side, vec![70.0]));
        }
        assert!(!g.dirty());
    }
}
