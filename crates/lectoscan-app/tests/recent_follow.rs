//! Renaming or moving a document from "Recently saved": its line in the receipts list and its
//! contact follow, everything else in the list stays byte for byte. All content is made up.

use std::path::{Path, PathBuf};

use lectoscan_app::core::{AppDirs, Core};
use lectoscan_app::history;
use serde_json::{Value, json};

const CARD: &str =
    "BEGIN:VCARD\r\nVERSION:3.0\r\nN:Beispiel;Lena;;;\r\nFN:Lena Beispiel\r\nEND:VCARD\r\n";

struct Place {
    dir: PathBuf,
    out: PathBuf,
    other: PathBuf,
}

impl Place {
    fn new(name: &str) -> Place {
        let dir =
            std::env::temp_dir().join(format!("lectoscan-follow-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (out, other) = (dir.join("out"), dir.join("andere"));
        std::fs::create_dir_all(&out).unwrap();
        Place { dir, out, other }
    }

    /// The app with `entries` in its list (newest first, ids from 1) and a second profile that
    /// saves into `other`; returns that profile's id too.
    fn core(&self, entries: &[Value]) -> (Core, String) {
        let list: Vec<Value> = entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let mut e = e.clone();
                e["id"] = json!(i + 1);
                e
            })
            .collect();
        std::fs::write(
            self.dir.join("history.json"),
            json!({ "version": 1, "entries": list }).to_string(),
        )
        .unwrap();
        let core = Core::new(AppDirs {
            base: self.dir.clone(),
        });
        let mut p = core.settings().active().unwrap().clone();
        p.id = String::new();
        p.name = "Andere".into();
        p.folder = self.other.clone();
        let s = core.save_profile(p).unwrap();
        let id = s.profiles.iter().find(|p| p.name == "Andere").unwrap();
        (core, id.id.clone())
    }

    fn file(&self, name: &str) -> PathBuf {
        let p = self.out.join(name);
        std::fs::write(&p, b"%PDF-").unwrap();
        p
    }

    fn list(&self) -> PathBuf {
        self.out.join("belege.csv")
    }

    fn text(&self) -> String {
        std::fs::read_to_string(self.list()).unwrap()
    }

    /// A document with its line in the list, as this version records it.
    fn receipt(&self, name: &str) -> Value {
        json!({ "files": [self.file(name)], "extras": { "list": self.list(), "row": name } })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// What the window says besides the document's new name.
fn note(v: &history::View) -> Option<String> {
    serde_json::to_value(v).unwrap()["note"]
        .as_str()
        .map(str::to_owned)
}

fn read_only(p: &Path, on: bool) {
    let mut perm = std::fs::metadata(p).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perm.set_readonly(on);
    std::fs::set_permissions(p, perm).unwrap();
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn a_rename_changes_only_the_name_in_its_lines() {
    let p = Place::new("bytes");
    // edited in Excel: an own column, quotes nobody needs, mixed line ends, an empty line, a
    // line break in a cell, no line end at the end; and two lines for one file
    let before = "\u{feff}Datei;Datum;Händler;Notiz\r\n\
        \"Scan 1.pdf\";2026-12-12;\"Müller; Söhne\";\"Zeile\r\nScan 1.pdf;x\"\r\n\
        \r\n\
        Scan 10.pdf;2026-12-13;Laden 5\" breit;Scan 1.pdf\n\
        Scan 1.pdf;;Trinkgeld;\r\n\
        ;;Summe;18,50";
    std::fs::write(p.list(), before).unwrap();
    let (core, _) = p.core(&[p.receipt("Scan 1.pdf")]);
    let v = core.recent_rename(1, "Bäcker; Mai").unwrap();
    assert_eq!(v.name, "Bäcker; Mai.pdf");
    assert_eq!(note(&v), None);
    let after = before
        .replace("\n\"Scan 1.pdf\";2026", "\n\"Bäcker; Mai.pdf\";2026")
        .replace("\nScan 1.pdf;;T", "\n\"Bäcker; Mai.pdf\";;T");
    assert_eq!(p.text(), after);
    // renamed back: the two lines are found again (the quotes the ; needed may stay)
    core.recent_rename(1, "Scan 1").unwrap();
    assert_eq!(
        p.text(),
        before.replace("\nScan 1.pdf;;T", "\n\"Scan 1.pdf\";;T")
    );
    assert_eq!(names(&p.out), ["Scan 1.pdf", "belege.csv"]);
}

#[test]
fn other_separators_columns_and_encodings_stay() {
    let p = Place::new("dialect");
    // saved by Excel with commas and the file column moved
    std::fs::write(
        p.list(),
        "Date,File,Total\n2026-12-12,Scan 1.pdf,\"1,50\"\n",
    )
    .unwrap();
    let (core, _) = p.core(&[p.receipt("Scan 1.pdf")]);
    core.recent_rename(1, "Brot, Mai").unwrap();
    assert_eq!(
        p.text(),
        "Date,File,Total\n2026-12-12,\"Brot, Mai.pdf\",\"1,50\"\n"
    );
    // saved by Excel as plain "CSV": Windows-1252, no byte order mark
    std::fs::write(
        p.list(),
        b"Datei;H\xe4ndler\r\nBrot, Mai.pdf;B\xe4cker \x80\r\n",
    )
    .unwrap();
    core.recent_rename(1, "Käse – 2 €").unwrap();
    assert_eq!(
        std::fs::read(p.list()).unwrap(),
        b"Datei;H\xe4ndler\r\nK\xe4se \x96 2 \x80.pdf;B\xe4cker \x80\r\n"
    );
    // a name that encoding cannot hold: the list stays, and it is said
    let v = core.recent_rename(1, "Łódź").unwrap();
    assert!(note(&v).unwrap().contains("belege.csv"));
    core.recent_rename(1, "Käse").unwrap();
    assert_eq!(
        std::fs::read(p.list()).unwrap(),
        b"Datei;H\xe4ndler\r\nK\xe4se.pdf;B\xe4cker \x80\r\n"
    );
}

#[test]
fn a_moved_document_keeps_its_line_with_its_path() {
    let p = Place::new("move");
    std::fs::write(p.list(), "Datei;Betrag\r\nScan 1.pdf;1,00\r\n").unwrap();
    // the same name in the other folder's list is another document's line
    std::fs::create_dir_all(&p.other).unwrap();
    let theirs = p.other.join("belege.csv");
    std::fs::write(&theirs, "Datei;Betrag\r\nScan 1.pdf;9,00\r\n").unwrap();
    let (core, other) = p.core(&[p.receipt("Scan 1.pdf")]);
    let v = core.recent_move(1, &other).unwrap();
    assert_eq!(note(&v), None);
    let line = |f: &Path| format!("Datei;Betrag\r\n{};1,00\r\n", f.display());
    assert_eq!(p.text(), line(&p.other.join("Scan 1.pdf")));
    // renamed there: still its line in the first list, the other list stays
    core.recent_rename(1, "Brot").unwrap();
    assert_eq!(p.text(), line(&p.other.join("Brot.pdf")));
    assert_eq!(
        std::fs::read_to_string(&theirs).unwrap(),
        "Datei;Betrag\r\nScan 1.pdf;9,00\r\n"
    );
    // moved back: only the name again
    let mut back = core.settings().active().unwrap().clone();
    back.id = String::new();
    back.name = "Zurück".into();
    back.folder.clone_from(&p.out);
    let s = core.save_profile(back).unwrap();
    let id = &s.profiles.iter().find(|p| p.name == "Zurück").unwrap().id;
    core.recent_move(1, id).unwrap();
    assert_eq!(p.text(), "Datei;Betrag\r\nBrot.pdf;1,00\r\n");
}

#[test]
fn the_contact_follows_and_never_overwrites_another() {
    let p = Place::new("card");
    let vcf = p.out.join("Karte 1-2.vcf");
    std::fs::write(&vcf, CARD).unwrap();
    std::fs::write(p.out.join("Lena.vcf"), "another").unwrap();
    // JPEG pages: the contact has the first page's name
    let files = [p.file("Karte 1.jpg"), p.file("Karte 2.jpg")];
    let (core, other) = p.core(&[json!({ "files": files, "extras": { "vcard": vcf } })]);
    let v = core.recent_rename(1, "Beispiel").unwrap();
    assert_eq!(note(&v), None);
    let pages = ["Beispiel_01.jpg", "Beispiel_02.jpg"];
    assert_eq!(
        names(&p.out),
        [pages[0], "Beispiel_01.vcf", pages[1], "Lena.vcf"]
    );
    // the contact lies next to its pages: it moves along; a taken name gets a number
    std::fs::create_dir_all(&p.other).unwrap();
    std::fs::write(p.other.join("Beispiel_01.vcf"), "another").unwrap();
    core.recent_move(1, &other).unwrap();
    assert_eq!(names(&p.out), ["Lena.vcf"]);
    assert_eq!(
        names(&p.other),
        ["Beispiel_01-2.vcf", pages[0], "Beispiel_01.vcf", pages[1]]
    );
    let read = |n: &str| std::fs::read_to_string(p.other.join(n)).unwrap();
    assert_eq!(read("Beispiel_01.vcf"), "another");
    assert_eq!(read("Beispiel_01-2.vcf"), CARD);
    // deleted by the user: nothing is made again, nothing is said
    std::fs::remove_file(p.other.join("Beispiel_01-2.vcf")).unwrap();
    let v = core.recent_rename(1, "Neu").unwrap();
    assert_eq!(note(&v), None);
    assert_eq!(
        names(&p.other),
        ["Beispiel_01.vcf", "Neu_01.jpg", "Neu_02.jpg"]
    );
}

#[test]
fn a_list_that_cannot_be_written_never_stops_the_rename_and_is_caught_up() {
    let p = Place::new("read-only");
    let before = "Datei;Betrag\r\nScan 1.pdf;1,00\r\n";
    std::fs::write(p.list(), before).unwrap();
    let (core, _) = p.core(&[p.receipt("Scan 1.pdf")]);
    read_only(&p.list(), true);
    let v = core.recent_rename(1, "Brot").unwrap();
    assert_eq!(v.name, "Brot.pdf");
    let said = note(&v).unwrap();
    assert!(said.contains("belege.csv"), "{said}");
    assert_eq!(p.text(), before);
    assert_eq!(
        names(&p.out),
        ["Brot.pdf", "belege.csv"],
        "no temporary file"
    );
    read_only(&p.list(), false);
    // the next rename finds the line under the name it still has, after a restart too
    let core = Core::new(AppDirs {
        base: p.dir.clone(),
    });
    let v = core.recent_rename(1, "Brot Mai").unwrap();
    assert_eq!(note(&v), None);
    assert_eq!(p.text(), "Datei;Betrag\r\nBrot Mai.pdf;1,00\r\n");
}

/// Excel lets others read an open CSV file, but not write, replace or delete it.
#[cfg(windows)]
#[test]
fn a_list_open_in_excel_stays_whole() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let p = Place::new("excel");
    let before = "Datei;Betrag\r\nScan 1.pdf;1,00\r\n";
    std::fs::write(p.list(), before).unwrap();
    let vcf = p.out.join("Scan 1.vcf");
    std::fs::write(&vcf, CARD).unwrap();
    let mut e = p.receipt("Scan 1.pdf");
    e["extras"]["vcard"] = json!(vcf);
    let (core, _) = p.core(&[e]);
    let open = |f: &Path| {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(1)
            .open(f)
            .unwrap()
    };
    let held = (open(&p.list()), open(&vcf));
    let v = core.recent_rename(1, "Brot").unwrap();
    let said = note(&v).unwrap();
    assert!(
        said.contains("belege.csv") && said.contains("Scan 1.vcf"),
        "{said}"
    );
    drop(held);
    assert_eq!(p.text(), before);
    assert_eq!(names(&p.out), ["Brot.pdf", "Scan 1.vcf", "belege.csv"]);
    // the same name once more brings both along
    assert_eq!(note(&core.recent_rename(1, "Brot").unwrap()), None);
    assert_eq!(p.text(), "Datei;Betrag\r\nBrot.pdf;1,00\r\n");
    assert_eq!(names(&p.out), ["Brot.pdf", "Brot.vcf", "belege.csv"]);
}

#[test]
fn a_list_on_a_drive_that_is_away_is_said_and_caught_up() {
    let p = Place::new("away");
    std::fs::write(p.list(), "Datei;Betrag\r\nScan 1.pdf;1,00\r\n").unwrap();
    let (core, other) = p.core(&[p.receipt("Scan 1.pdf")]);
    core.recent_move(1, &other).unwrap();
    let away = p.dir.join("getrennt");
    std::fs::rename(&p.out, &away).unwrap();
    let v = core.recent_rename(1, "Brot").unwrap();
    assert!(note(&v).unwrap().contains("belege.csv"));
    assert!(!p.out.exists(), "no folder made in its place");
    std::fs::rename(&away, &p.out).unwrap();
    core.recent_rename(1, "Brot 2").unwrap();
    let moved = p.other.join("Brot 2.pdf");
    assert_eq!(
        p.text(),
        format!("Datei;Betrag\r\n{};1,00\r\n", moved.display())
    );
}

#[test]
fn nothing_is_made_and_other_lines_and_contacts_stay() {
    let p = Place::new("others");
    // recorded without a list or contact: the line and the contact of that name are not its own
    let (core, other) = p.core(&[
        json!({ "files": [p.file("Scan 1.pdf")], "extras": {} }),
        json!({ "files": [p.file("Scan 2.pdf")], "extras": { "list": p.list(), "row": "Scan 2.pdf" } }),
        json!({ "files": [], "paperless_task": "task-1", "destination": "paperless" }),
    ]);
    // no list there: none is made
    core.recent_rename(2, "B").unwrap();
    assert_eq!(names(&p.out), ["B.pdf", "Scan 1.pdf"]);
    let before = "Datei;Betrag\r\nScan 1.pdf;1,00\r\n";
    std::fs::write(p.list(), before).unwrap();
    std::fs::write(p.out.join("Scan 1.vcf"), CARD).unwrap();
    let v = core.recent_rename(1, "A").unwrap();
    assert_eq!(note(&v), None);
    // the user took the line out: it does not come back
    core.recent_rename(2, "C").unwrap();
    assert_eq!(p.text(), before);
    core.recent_move(1, &other).unwrap();
    assert_eq!(p.text(), before);
    assert_eq!(names(&p.other), ["A.pdf"]);
    assert_eq!(names(&p.out), ["C.pdf", "Scan 1.vcf", "belege.csv"]);
    // in Paperless-ngx only: no file to rename, as before
    assert!(core.recent_rename(3, "D").is_err());
}

#[test]
fn a_refused_rename_leaves_list_and_contact() {
    let p = Place::new("refused");
    let before = "Datei;Betrag\r\nScan 1.pdf;1,00\r\n";
    std::fs::write(p.list(), before).unwrap();
    p.file("Brot.pdf");
    let (core, _) = p.core(&[p.receipt("Scan 1.pdf")]);
    assert!(core.recent_rename(1, "Brot").is_err());
    assert_eq!(p.text(), before);
}

#[test]
fn a_document_of_an_older_version_is_matched_by_name() {
    let p = Place::new("older");
    // copies in other folders keep their names, as before
    let copy = p.dir.join("kopie").join("Scan 1.pdf");
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    std::fs::write(&copy, b"%PDF-").unwrap();
    let old = |name: &str| json!({ "files": [p.file(name)], "copies": [copy] });
    let (core, other) = p.core(&[old("Scan 1.pdf"), old("Scan 2.pdf"), old("Scan 3.pdf")]);
    let list = p.out.join("receipts.csv");
    std::fs::write(&list, "File;Total\r\nScan 1.pdf;1.00\r\n").unwrap();
    // written right after the scan, as Lectoscan writes it
    std::fs::write(p.out.join("Scan 1.vcf"), CARD).unwrap();
    // of that name, but not from Lectoscan
    std::fs::write(p.out.join("Scan 2.vcf"), "BEGIN:VCARD\r\nVERSION:4.0\r\n").unwrap();
    // from Lectoscan, but not of this document: written a day later
    let late = p.out.join("Scan 3.vcf");
    std::fs::write(&late, CARD).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&late)
        .unwrap()
        .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(86_400))
        .unwrap();
    for (id, name) in [(1, "A"), (2, "B"), (3, "C")] {
        assert_eq!(note(&core.recent_rename(id, name).unwrap()), None);
    }
    assert_eq!(
        names(&p.out),
        [
            "A.pdf",
            "A.vcf",
            "B.pdf",
            "C.pdf",
            "Scan 2.vcf",
            "Scan 3.vcf",
            "receipts.csv"
        ]
    );
    assert!(copy.is_file());
    // known from now on, also in another folder
    core.recent_move(1, &other).unwrap();
    assert_eq!(names(&p.other), ["A.pdf", "A.vcf"]);
    assert_eq!(
        std::fs::read_to_string(&list).unwrap(),
        format!("File;Total\r\n{};1.00\r\n", p.other.join("A.pdf").display())
    );
}
