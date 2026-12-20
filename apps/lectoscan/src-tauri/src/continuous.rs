//! Continuous scanning in the desktop app (see `lectoscan_app::feeder`): where a scan's pages go
//! when its profile continues scanning, and when paper put into the feeder may start a scan.

use lectoscan_app::feeder::Collecting;
use lectoscan_app::profiles::Profile;

/// A document being collected with "Continue scanning" and the window that holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collect {
    pub c: Collecting,
    /// The small window holds the pages; else the main window.
    pub quick: bool,
    /// "Finish" saves at once with the profile's name pattern (the Scan button saves right
    /// away); else the small window's own Save does it.
    pub direct: bool,
}

/// What to do with the pages of a scan that just ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// As without continue scanning; a document collected so far is not continued.
    Normal,
    /// The first pages of a document that waits for more paper.
    Start,
    /// More pages for the document being collected.
    Add,
}

/// Where the pages of a scan with `profile` that brought `pages` pages go, while the document of
/// the profile `open` is being collected (if any).
pub fn next(open: Option<&str>, profile: &Profile, pages: usize) -> Next {
    if !profile.continue_scanning {
        Next::Normal
    } else if open == Some(profile.id.as_str()) {
        // also a scan that brought nothing (the feeder was empty): the document still waits
        Next::Add
    } else if pages == 0 {
        Next::Normal
    } else {
        Next::Start
    }
}

/// What the small window holds, as far as paper starting a scan cares.
#[derive(Debug, Clone, Copy)]
pub struct QuickHold<'a> {
    /// The profile its pages were scanned with.
    pub profile: &'a str,
    /// It shows pages that are not saved yet.
    pub unsaved: bool,
    /// They are being saved right now.
    pub saving: bool,
}

/// Why paper put into the feeder must not start a scan with the profile `profile` now (for the
/// log), or `None` when it may. Never while the small window holds unsaved pages of another
/// profile or saves, nor while a document of another profile is collected. The main window's
/// pages are saved with the active profile, which is the one paper scans with: they never stop
/// it.
pub fn paper_blocked(
    profile: &str,
    quick: Option<QuickHold<'_>>,
    collecting: Option<&str>,
) -> Option<&'static str> {
    if quick.is_some_and(|q| q.saving) {
        return Some("the small window is saving");
    }
    if quick.is_some_and(|q| q.unsaved && q.profile != profile) {
        return Some("the small window shows unsaved pages of another profile");
    }
    if collecting.is_some_and(|c| c != profile) {
        return Some("a document of another profile waits for more paper");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(id: &str, continues: bool) -> Profile {
        Profile {
            id: id.into(),
            continue_scanning: continues,
            ..Profile::default()
        }
    }

    #[test]
    fn a_profile_that_continues_collects_its_scans() {
        let p = profile("p1", true);
        assert_eq!(next(None, &p, 2), Next::Start);
        assert_eq!(next(Some("p1"), &p, 2), Next::Add);
        // an empty feeder ends nothing
        assert_eq!(next(Some("p1"), &p, 0), Next::Add);
        // nothing scanned and nothing collected: as before
        assert_eq!(next(None, &p, 0), Next::Normal);
        // another profile's document is not continued
        assert_eq!(next(Some("p2"), &p, 1), Next::Start);
        assert_eq!(next(Some("p2"), &p, 0), Next::Normal);
    }

    #[test]
    fn a_profile_that_does_not_continue_scans_as_before() {
        let p = profile("p1", false);
        assert_eq!(next(None, &p, 2), Next::Normal);
        assert_eq!(next(Some("p1"), &p, 2), Next::Normal);
    }

    #[test]
    fn paper_waits_for_unsaved_pages_of_another_profile() {
        let other = QuickHold {
            profile: "p2",
            unsaved: true,
            saving: false,
        };
        assert!(paper_blocked("p1", Some(other), None).is_some());
        // the same profile's pages, or nothing left to save, do not stop it
        let same = QuickHold {
            profile: "p1",
            ..other
        };
        assert_eq!(paper_blocked("p1", Some(same), None), None);
        let saved = QuickHold {
            unsaved: false,
            ..other
        };
        assert_eq!(paper_blocked("p1", Some(saved), None), None);
        assert_eq!(paper_blocked("p1", None, None), None);
        // saving: never
        let saving = QuickHold {
            saving: true,
            ..same
        };
        assert!(paper_blocked("p1", Some(saving), None).is_some());
    }

    #[test]
    fn paper_waits_while_another_profiles_document_is_collected() {
        assert!(paper_blocked("p1", None, Some("p2")).is_some());
        assert_eq!(paper_blocked("p1", None, Some("p1")), None);
    }
}
