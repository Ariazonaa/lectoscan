//! Text for finished PDFs from the app: the original stays, the new file goes beside it. Files
//! without a picture, so no text recognition is needed.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use lectoscan_app::i18n::{t, tf};
use lectoscan_app::pdf_text::{MAX_PDF, PdfText, saved_beside};
use lectoscan_doc::pdf_ocr::Searchable;

const PAGE: &str = "%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n2 0 obj\n<< /Type \
    /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n3 0 obj\n<< /Type /Page /Parent 2 0 R \
    /MediaBox [0 0 100 100] >>\nendobj\nxref\n0 4\n0000000000 65535 f \n0000000009 \
    00000 n \n0000000058 00000 n \n0000000115 00000 n \ntrailer\n<< /Size 4 /Root 1 0 \
    R >>\nstartxref\n186\n%%EOF\n";

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lectoscan-pdftext-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    v.sort();
    v
}

#[tokio::test]
async fn a_file_that_gets_no_text_makes_no_second_one() {
    let dir = temp("same");
    let file = dir.join("letter.pdf");
    std::fs::write(&file, PAGE).unwrap();
    let done = PdfText::default().file(&file).await.unwrap();
    assert_eq!(done.path, None);
    assert_eq!(done.text, tf("pdf_text.none", &[("name", "letter.pdf")]));
    assert_eq!(names(&dir), ["letter.pdf"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_searchable_file_goes_beside_the_original_and_replaces_nothing() {
    let dir = temp("beside");
    let file = dir.join("letter.pdf");
    std::fs::write(&file, "old").unwrap();
    let new = Searchable {
        pdf: b"new".to_vec(),
        pages: 3,
        read: 2,
        had_text: 1,
        added: 2,
    };
    let done = saved_beside(&file, &new).unwrap();
    let suffix = t("pdf_text.suffix");
    let first = dir.join(format!("letter{suffix}.pdf"));
    assert_eq!(done.path.as_deref(), Some(first.as_path()));
    assert_eq!(std::fs::read(&first).unwrap(), b"new");
    let again = saved_beside(&file, &new).unwrap();
    assert_ne!(again.path, done.path);
    assert_eq!(std::fs::read(&file).unwrap(), b"old");
    assert_eq!(names(&dir).len(), 3);
    assert!(
        done.text.contains('2') && done.text.contains('3'),
        "{}",
        done.text
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn what_cannot_be_read_says_why() {
    let dir = temp("why");
    let texts = PdfText::default();
    let file = dir.join("no.pdf");
    std::fs::write(&file, "no pdf").unwrap();
    let e = texts.file(&file).await.unwrap_err();
    assert!(
        e.contains(&t("pdf_text.error.no_pdf")) && e.contains("no.pdf"),
        "{e}"
    );

    let big = std::fs::File::create(dir.join("big.pdf")).unwrap();
    big.set_len(MAX_PDF as u64 + 1).unwrap();
    drop(big);
    let e = texts.file(&dir.join("big.pdf")).await.unwrap_err();
    assert!(e.contains(&t("pdf_text.error.too_large")), "{e}");

    assert!(texts.file(&dir.join("gone.pdf")).await.is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn one_file_is_read_at_a_time_and_few_wait() {
    let texts = Arc::new(PdfText::default());
    let first = texts.turn().await.unwrap();
    let mut waiting = Vec::new();
    for _ in 0..3 {
        let texts = texts.clone();
        waiting.push(tokio::spawn(async move { texts.turn().await.is_some() }));
    }
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }
    assert!(waiting.iter().all(|w| !w.is_finished()));
    assert!(texts.turn().await.is_none(), "too many wait already");
    drop(first);
    for w in waiting {
        assert!(w.await.unwrap());
    }
}

#[tokio::test]
async fn a_stopped_file_is_not_read() {
    let texts = PdfText::default();
    let stop = Arc::new(AtomicBool::new(true));
    let r = texts.turn().await.unwrap();
    let r = r.read_until(PAGE.as_bytes().to_vec(), None, stop).await;
    assert!(r.is_err());
}
