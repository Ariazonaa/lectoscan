//! The scan that waits for a look in the browser before it is saved. It is held here, not in the
//! page: closing the browser, reloading or stopping the service never loses it (see
//! [`Drafts::due`]).

use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lectoscan_app::core::{Core, ScanResult, Shown, save_order};
use lectoscan_app::feeder;
use serde::{Deserialize, Serialize};

use super::lock;

/// A page as the browser shows it, in the document's order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Leaf {
    pub id: u64,
    /// The clockwise turn in degrees.
    pub turn: u16,
    /// Whether it is saved.
    pub keep: bool,
}

/// The waiting scan.
pub struct Draft {
    pub result: ScanResult,
    pub leaves: Vec<Leaf>,
    /// The pages of the last scan added.
    last: Vec<u64>,
    /// When it began, in milliseconds since 1970: what it is called on the disk.
    began: u64,
    /// When a browser last looked at it.
    looked: Instant,
}

impl Draft {
    /// The pages to save, with their turns.
    pub fn order(&self) -> Vec<(u64, u16)> {
        let kept = self.leaves.iter().filter(|l| l.keep);
        kept.map(|l| (l.id, l.turn)).collect()
    }
}

#[derive(Default)]
struct Inner {
    draft: Option<Draft>,
    /// Counts the changes, so every open page notices them.
    version: u64,
}

#[derive(Default)]
pub struct Drafts(Mutex<Inner>);

fn leaves(r: &ScanResult, drop_blank: bool) -> Vec<Leaf> {
    let kept = save_order(&r.pages, drop_blank);
    let leaf = |p: &lectoscan_app::core::PageInfo| Leaf {
        id: p.id,
        turn: p.rotate,
        keep: kept.iter().any(|(id, _)| *id == p.id),
    };
    r.pages.iter().map(leaf).collect()
}

impl Drafts {
    /// Adds a scan: a new draft, or more pages for the one waiting. Blank pages start left out
    /// with `drop_blank`.
    pub fn add(&self, r: ScanResult, drop_blank: bool) {
        let mut i = lock(&self.0);
        i.version += 1;
        let new = leaves(&r, drop_blank);
        let last = new.iter().map(|l| l.id).collect();
        match &mut i.draft {
            Some(d) => {
                d.last = last;
                d.leaves.extend(new);
                feeder::append(&mut d.result, r);
                d.looked = Instant::now();
            }
            None => {
                let began = SystemTime::now().duration_since(UNIX_EPOCH);
                i.draft = Some(Draft {
                    leaves: new,
                    last,
                    began: began.unwrap_or_default().as_millis() as u64,
                    result: r,
                    looked: Instant::now(),
                });
            }
        }
    }

    /// The pages of the scan added last, when all of them are still there: the fronts of a stack
    /// whose backs come next.
    pub fn last(&self) -> Vec<u64> {
        let last = self.with(|d| {
            let there = |id: &u64| d.leaves.iter().any(|l| l.id == *id);
            d.last.iter().all(there).then(|| d.last.clone())
        });
        last.flatten().unwrap_or_default()
    }

    /// Keeps on the disk how the pages are to be saved, for the case that Lectoscan ends before.
    pub fn keep(&self, core: &Core) {
        let shown = |l: &Leaf| Shown {
            id: l.id,
            turn: l.turn,
            keep: l.keep,
        };
        let now = self.with(|d| (d.began, d.leaves.iter().map(shown).collect::<Vec<_>>()));
        if let Some((began, pages)) = now {
            core.keep_edits(began, &pages, &[]);
        }
    }

    /// Puts the pages `order` in this order where the first of them is.
    pub fn sort_in(&self, order: &[u64]) {
        let mut i = lock(&self.0);
        let Some(d) = &mut i.draft else { return };
        let Some(at) = d.leaves.iter().position(|l| order.contains(&l.id)) else {
            return;
        };
        let (moved, mut rest): (Vec<Leaf>, Vec<Leaf>) =
            d.leaves.drain(..).partition(|l| order.contains(&l.id));
        let sorted = order
            .iter()
            .filter_map(|id| moved.iter().find(|l| l.id == *id).cloned());
        rest.splice(at..at, sorted);
        d.leaves = rest;
        // they are whole sheets now
        d.last.clear();
        i.version += 1;
    }

    /// What `f` makes of the draft; `None` without one.
    pub fn with<T>(&self, f: impl FnOnce(&Draft) -> T) -> Option<T> {
        lock(&self.0).draft.as_ref().map(f)
    }

    /// The number of its latest change while a draft waits; a browser looks at it.
    pub fn look(&self) -> Option<u64> {
        let mut i = lock(&self.0);
        let version = i.version;
        let d = i.draft.as_mut()?;
        d.looked = Instant::now();
        Some(version)
    }

    /// Takes the pages as changed in the browser: the same ones in any order. `false` when they
    /// are not (another browser changed or saved the draft).
    pub fn change(&self, new: Vec<Leaf>) -> bool {
        let mut i = lock(&self.0);
        let Some(d) = &mut i.draft else { return false };
        let ids = |l: &[Leaf]| {
            let mut ids: Vec<u64> = l.iter().map(|l| l.id).collect();
            ids.sort_unstable();
            ids
        };
        if ids(&new) != ids(&d.leaves) || new.iter().any(|l| ![0, 90, 180, 270].contains(&l.turn)) {
            return false;
        }
        d.leaves = new;
        d.looked = Instant::now();
        i.version += 1;
        true
    }

    /// Pages that could not be saved wait again, in the order and with the turns chosen.
    pub fn put_back(&self, r: ScanResult) {
        self.add(r, false);
    }

    /// Takes the draft out, to save or drop it; with `seen` only while that is its latest change
    /// (else another browser changed it since).
    pub fn take(&self, seen: Option<u64>) -> Option<Draft> {
        let mut i = lock(&self.0);
        if seen.is_some_and(|v| v != i.version) {
            return None;
        }
        i.version += 1;
        i.draft.take()
    }

    /// Whether no browser has looked at the draft for `wait`.
    pub fn due(&self, wait: Duration) -> bool {
        self.with(|d| d.looked.elapsed() >= wait).unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lectoscan_app::core::PageInfo;

    fn scan(ids: &[u64]) -> ScanResult {
        let page = |id: &u64| PageInfo {
            keep: None,
            id: *id,
            sheet: 1,
            side: "front",
            width: 10,
            height: 10,
            rotate: 90,
            blank: id.is_multiple_of(2),
        };
        ScanResult {
            pages: ids.iter().map(page).collect(),
            error: None,
            profile: "p".into(),
            cancelled: false,
        }
    }

    #[test]
    fn pages_are_turned_left_out_and_reordered_but_never_swapped_for_others() {
        let d = Drafts::default();
        assert_eq!(d.look(), None);
        d.add(scan(&[1, 2]), true);
        assert_eq!(d.with(Draft::order).unwrap(), [(1, 90)], "2 is blank");
        d.add(scan(&[3]), true);
        let mut l = d.with(|d| d.leaves.clone()).unwrap();
        l.reverse();
        l[0].turn = 270;
        l[1].keep = true;
        assert!(d.change(l.clone()));
        assert_eq!(d.with(Draft::order).unwrap(), [(3, 270), (2, 90), (1, 90)]);
        for bad in [
            l[..2].to_vec(),
            vec![l[0].clone(), l[0].clone(), l[1].clone()],
            {
                let mut b = l.clone();
                b[0].turn = 45;
                b
            },
        ] {
            assert!(!d.change(bad));
        }
        assert!(d.due(Duration::ZERO) && !d.due(Duration::from_secs(60)));
        assert!(d.take(Some(1)).is_none(), "changed since");
        assert_eq!(d.take(d.look()).unwrap().leaves, l);
        assert!(d.take(None).is_none() && !d.change(l));
    }
}
