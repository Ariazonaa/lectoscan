//! The main window exists only while it is open. Closed, its webview (WebView2 on Windows, well
//! over 100 MB with its helper processes) is gone and Lectoscan waits in the notification area
//! with a few MB. What the window would have been told meanwhile waits here, and the window's
//! own document (pages, order, turns, name, folder) is kept so that reopening shows it again.

use lectoscan_app::core::ScanResult;
use serde::Serialize;
use serde_json::Value;

/// What a freshly opened main window picks up once it listens.
#[derive(Debug, Default, Serialize, PartialEq)]
pub struct Pending {
    /// Scans that arrived while the window was closed or still loading, oldest first.
    pub pages: Vec<ScanResult>,
    /// "Scannen" was chosen in the tray menu before the window could start the scan.
    pub start_scan: bool,
    /// The list of recently saved documents was asked for (tray menu, small window) before the
    /// window listened.
    pub show_recent: bool,
}

#[derive(Debug, Default)]
pub struct MainState {
    /// The window is open and listens for events.
    ready: bool,
    inbox: Vec<ScanResult>,
    start_scan: bool,
    show_recent: bool,
    /// The window's document as it last reported it.
    doc: Option<Value>,
}

impl MainState {
    /// A scan for the main window: `Some` to send it now, `None` when it waits for the window.
    pub fn deliver(&mut self, result: ScanResult) -> Option<ScanResult> {
        if self.ready {
            Some(result)
        } else {
            self.inbox.push(result);
            None
        }
    }

    /// The tray asks for a scan: `true` to tell the window now, else it starts once it listens.
    pub fn request_scan(&mut self) -> bool {
        if !self.ready {
            self.start_scan = true;
        }
        self.ready
    }

    /// The list of recently saved documents is asked for: `true` to tell the window now, else
    /// it shows the list once it listens.
    pub fn request_recent(&mut self) -> bool {
        if !self.ready {
            self.show_recent = true;
        }
        self.ready
    }

    /// The window keeps its document here on every change.
    pub fn stash(&mut self, doc: Value) {
        self.doc = Some(doc);
    }

    /// The document to show again in a newly opened window.
    pub fn restore(&self) -> Option<Value> {
        self.doc.clone()
    }

    /// The window listens now: hands over what waited for it.
    pub fn ready(&mut self) -> Pending {
        self.ready = true;
        Pending {
            pages: std::mem::take(&mut self.inbox),
            start_scan: std::mem::take(&mut self.start_scan),
            show_recent: std::mem::take(&mut self.show_recent),
        }
    }

    /// Scanned pages wait for the user: in the window's document or not yet handed to it.
    pub fn has_pages(&self) -> bool {
        self.page_count() > 0
    }

    /// How many scanned pages wait for the user, in the window's document and not yet handed
    /// to it.
    pub fn page_count(&self) -> usize {
        let waiting: usize = self.inbox.iter().map(|r| r.pages.len()).sum();
        let shown = self
            .doc
            .as_ref()
            .and_then(|d| d.get("pages"))
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        waiting + shown
    }

    /// The scanned pages that wait for the user: in the window's document or not yet handed to it.
    pub fn page_ids(&self) -> Vec<u64> {
        let waiting = self.inbox.iter().flat_map(|r| r.pages.iter().map(|p| p.id));
        let shown = self.doc.as_ref().and_then(|d| d.get("pages"));
        let shown = shown.and_then(Value::as_array).into_iter().flatten();
        waiting
            .chain(shown.filter_map(|p| p.get("id")?.as_u64()))
            .collect()
    }

    /// The pages `ids` are saved: also when the window was closed meanwhile they do not come back.
    pub fn saved(&mut self, ids: &[u64]) {
        let gone = |v: &Value| v.as_u64().is_some_and(|id| ids.contains(&id));
        let list = |doc: &mut Value, key: &str, f: &dyn Fn(&Value) -> bool| {
            if let Some(l) = doc.get_mut(key).and_then(Value::as_array_mut) {
                l.retain(|v| !f(v));
            }
        };
        if let Some(doc) = &mut self.doc {
            list(doc, "pages", &|p| p.get("id").is_some_and(gone));
            list(doc, "dropped", &gone);
        }
    }

    /// The pages the user took out of the document; the window holds them for "Undo". Pages added
    /// or changed in the window are in its list too, for undoing that: they are not taken out.
    pub fn removed(&self) -> Vec<u64> {
        let list = self.doc.as_ref().and_then(|d| d.get("dropped"));
        let list = list.and_then(Value::as_array).into_iter().flatten();
        let shown = self.page_ids();
        list.filter_map(Value::as_u64)
            .filter(|id| !shown.contains(id))
            .collect()
    }

    /// The window is gone: from now on everything waits again.
    pub fn closed(&mut self) {
        self.ready = false;
    }
}

/// What closing the main window does.
#[derive(Debug, PartialEq, Eq)]
pub enum CloseAction {
    /// Close the window; Lectoscan stays in the notification area.
    Hide,
    /// Quit Lectoscan: no tray icon could open the window again, and nothing is lost.
    Quit,
    /// Ask first: quitting would discard this many scanned pages that are not saved.
    Ask(usize),
    /// Ask first: a scan is running, and quitting would lose its pages.
    AskScanning,
}

/// Decides what closing the main window does. `tray_visible`: a tray icon can open the window
/// again; `unsaved`: scanned pages not saved yet (main window and small window together);
/// `scanning`: a scan is running (its pages are not counted yet).
pub fn close_action(tray_visible: bool, unsaved: usize, scanning: bool) -> CloseAction {
    match (tray_visible, unsaved, scanning) {
        (true, _, _) => CloseAction::Hide,
        (false, _, true) => CloseAction::AskScanning,
        (false, 0, false) => CloseAction::Quit,
        (false, n, false) => CloseAction::Ask(n),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn result(n: usize) -> ScanResult {
        ScanResult {
            pages: Vec::new(),
            error: Some(format!("scan {n}")),
            profile: String::new(),
            cancelled: false,
        }
    }

    #[test]
    fn saved_pages_do_not_come_back_and_new_ones_stay() {
        let mut m = MainState::default();
        m.stash(
            json!({"pages": [{"id": 1, "rot": 0}, {"id": 2}, {"id": 5}], "dropped": [3, 6, 5]}),
        );
        assert_eq!(
            m.removed(),
            [3, 6],
            "page 5 was added here and is still shown"
        );
        assert_eq!(m.page_ids(), [1, 2, 5]);
        // page 5 came while 1 to 3 were being saved
        m.saved(&[1, 2, 3]);
        assert_eq!((m.page_ids(), m.removed()), (vec![5], vec![6]));
        MainState::default().saved(&[1]);
    }

    #[test]
    fn scans_wait_while_the_window_is_closed() {
        let mut m = MainState::default();
        assert_eq!(m.deliver(result(1)), None);
        assert_eq!(m.deliver(result(2)), None);
        let p = m.ready();
        assert_eq!(p.pages, vec![result(1), result(2)]);
        // handed over once
        m.closed();
        assert!(m.ready().pages.is_empty());
    }

    #[test]
    fn an_open_window_gets_scans_at_once() {
        let mut m = MainState::default();
        m.ready();
        assert_eq!(m.deliver(result(1)), Some(result(1)));
        m.closed();
        assert_eq!(m.deliver(result(2)), None);
        assert_eq!(m.ready().pages, vec![result(2)]);
    }

    #[test]
    fn a_scan_asked_for_before_the_window_listens_starts_later() {
        let mut m = MainState::default();
        assert!(!m.request_scan());
        let p = m.ready();
        assert!(p.start_scan);
        assert!(m.request_scan());
        assert!(!m.ready().start_scan);
    }

    #[test]
    fn the_recent_list_asked_for_before_the_window_listens_shows_later() {
        let mut m = MainState::default();
        assert!(!m.request_recent());
        let p = m.ready();
        assert!(p.show_recent);
        assert!(!p.start_scan);
        assert!(m.request_recent(), "an open window is told at once");
        assert!(!m.ready().show_recent);
    }

    #[test]
    fn pages_waiting_anywhere_count() {
        let mut m = MainState::default();
        assert!(!m.has_pages());
        // a scan that brought only an error is nothing to lose
        m.deliver(result(1));
        assert!(!m.has_pages());
        m.ready();
        m.stash(json!({ "pages": [] }));
        assert!(!m.has_pages());
        m.stash(json!({ "pages": [{ "id": 1 }] }));
        assert!(m.has_pages());
        m.stash(json!({ "pages": [] }));
        m.closed();
        let mut with_page = result(2);
        with_page.pages.push(lectoscan_app::core::PageInfo {
            keep: None,
            id: 7,
            sheet: 1,
            side: "front",
            width: 10,
            height: 10,
            rotate: 0,
            blank: false,
        });
        m.deliver(with_page);
        assert!(m.has_pages());
    }

    #[test]
    fn pages_are_counted_in_the_document_and_the_inbox() {
        let mut m = MainState::default();
        assert_eq!(m.page_count(), 0);
        m.stash(json!({ "pages": [{ "id": 1 }, { "id": 2 }] }));
        assert_eq!(m.page_count(), 2);
        let mut with_pages = result(1);
        for id in [8, 9, 10] {
            with_pages.pages.push(lectoscan_app::core::PageInfo {
                keep: None,
                id,
                sheet: 1,
                side: "front",
                width: 10,
                height: 10,
                rotate: 0,
                blank: false,
            });
        }
        m.deliver(with_pages);
        m.deliver(result(2));
        assert_eq!(m.page_count(), 5);
        // a document without a page list holds nothing
        m.stash(json!({ "name": "Brief" }));
        assert_eq!(m.page_count(), 3);
    }

    #[test]
    fn closing_asks_only_when_pages_would_be_lost() {
        // with a tray icon the window can be opened again: nothing is lost
        assert_eq!(close_action(true, 0, false), CloseAction::Hide);
        assert_eq!(close_action(true, 4, true), CloseAction::Hide);
        // without one closing quits, after asking if scanned pages are not saved
        assert_eq!(close_action(false, 0, false), CloseAction::Quit);
        assert_eq!(close_action(false, 1, false), CloseAction::Ask(1));
        assert_eq!(close_action(false, 12, false), CloseAction::Ask(12));
    }

    #[test]
    fn closing_during_a_scan_asks_too() {
        // the pages of a running scan are not counted yet, but quitting would lose them
        assert_eq!(close_action(false, 0, true), CloseAction::AskScanning);
        assert_eq!(close_action(false, 3, true), CloseAction::AskScanning);
        assert_eq!(close_action(true, 0, true), CloseAction::Hide);
    }

    #[test]
    fn the_document_survives_closing_the_window() {
        let mut m = MainState::default();
        assert_eq!(m.restore(), None);
        m.ready();
        let doc = json!({ "pages": [{ "id": 3, "rot": 90 }], "name": "Brief" });
        m.stash(doc.clone());
        m.closed();
        assert_eq!(m.restore(), Some(doc.clone()));
        // reopening does not use it up: closing again before any change still has it
        m.ready();
        m.closed();
        assert_eq!(m.restore(), Some(doc));
    }
}
