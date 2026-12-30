//! Changing held pages by hand in the main window: a frame of the user's own instead of the
//! automatic cut, two pages joined into one, pages added from files, a page moved to another
//! document of a split scan (see `lectoscan_doc::edit`).
//!
//! Every change makes a new page and leaves the old one held: undoing a change is the window's
//! matter (it shows the old page again), and saving or discarding frees both. The work that
//! decodes images blocks for a moment: call it off the async threads.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use lectoscan_doc::edit::EditError;
pub use lectoscan_doc::edit::Frame;
use lectoscan_doc::page::{Options, PageError};
use serde::Serialize;

use super::{Core, PageInfo, Raw, StoredPage, now_local};
use crate::i18n::{t, tf};
use crate::profiles::{AUTOMATIC_DPI, Profile};

/// The largest file taken as pages, in MB.
pub const MAX_FILE_MB: u64 = 200;

/// What the window's frame editor needs for a page: the size of the page as scanned and the
/// frame on it (see [`lectoscan_doc::edit::Frame`]).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FrameView {
    /// The page as scanned, in pixels.
    pub width: u32,
    pub height: u32,
    /// Degrees the scan is turned by (clockwise on screen) around its middle.
    pub angle: f32,
    /// The frame's corners in the turned scan: top left, top right, bottom right, bottom left.
    pub quad: [[f32; 2]; 4],
    /// The frame is the automatic cut's, not one the user drew.
    pub automatic: bool,
}

/// The user's message for a page that could not be prepared.
fn page_error(e: &PageError) -> String {
    match e {
        PageError::Frame(_) => t("edit.frame_invalid"),
        other => tf("edit.failed", &[("error", &other.to_string())]),
    }
}

/// The user's message for the file `name` that gave no pages.
fn file_error(name: &str, e: &EditError) -> String {
    match e {
        EditError::Format => tf("edit.file_kind", &[("file", name)]),
        EditError::PdfUnsupported => tf("edit.pdf_unsupported", &[("file", name)]),
        EditError::PdfTooLong(n) => tf(
            "edit.pdf_too_long",
            &[
                ("file", name),
                ("n", &n.to_string()),
                ("max", &lectoscan_doc::pdf_pages::MAX_PAGES.to_string()),
            ],
        ),
        EditError::Pdf(_) => tf("edit.pdf_unreadable", &[("file", name)]),
        _ => tf("edit.file_broken", &[("file", name)]),
    }
}

/// The file name of `path` for messages, without its folder.
fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// A page made by hand, before it is held: its images and how it was prepared.
struct Made {
    jpeg: Vec<u8>,
    ccitt: Option<Vec<u8>>,
    width: u32,
    height: u32,
    blank: bool,
    raw: Raw,
}

/// `img` prepared by hand with `opt`, kept as scanned in `raw` (a JPEG of `img` when `None`)
/// with the whole picture as its frame, so it can be prepared again or cut later.
fn made_from(img: image::RgbImage, opt: Options, raw: Option<Arc<[u8]>>) -> Result<Made, String> {
    let raw = match raw {
        Some(r) => r,
        None => lectoscan_doc::edit::encode_jpeg(&img)
            .map_err(|e| tf("edit.failed", &[("error", &e.to_string())]))?
            .into(),
    };
    let frame = Frame::whole(img.width(), img.height());
    let done = lectoscan_doc::page::prepare_image(img, opt).map_err(|e| page_error(&e))?;
    Ok(Made {
        jpeg: done.jpeg.unwrap_or_else(|| raw.to_vec()),
        ccitt: done.ccitt,
        width: done.width,
        height: done.height,
        blank: done.blank,
        raw: Raw {
            jpeg: raw,
            made_with: lectoscan_doc::page::by_hand(opt),
            frame: Some(frame),
        },
    })
}

impl Core {
    /// The page `id` as the scanner sent it, for the frame editor; `None` when it is gone or was
    /// not kept.
    pub fn page_raw_jpeg(&self, id: u64) -> Option<Vec<u8>> {
        let map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
        map.get(&id)
            .and_then(|p| p.raw.as_ref())
            .map(|r| r.jpeg.to_vec())
    }

    /// The frame of the page `id` on the page as scanned: the one the user drew last, else the
    /// automatic cut's (the whole page when it was not cut). Decodes the page.
    pub fn page_frame(&self, id: u64) -> Result<FrameView, String> {
        let raw = self.raw_of(id)?.1;
        if let Some(f) = raw.frame {
            let (width, height) = lectoscan_doc::edit::read_picture(&raw.jpeg)
                .map(|p| p.image.dimensions())
                .map_err(|e| tf("edit.failed", &[("error", &e.to_string())]))?;
            return Ok(FrameView {
                width,
                height,
                angle: f.angle,
                quad: f.quad,
                automatic: false,
            });
        }
        let img = lectoscan_doc::page::decode(&raw.jpeg).map_err(|e| page_error(&e))?;
        let f = if raw.made_with.crop && raw.made_with.photo_cut {
            lectoscan_doc::edit::auto_photo_frame(&img)
        } else if raw.made_with.crop {
            lectoscan_doc::edit::auto_frame(&img)
        } else {
            Frame::whole(img.width(), img.height())
        };
        Ok(FrameView {
            width: img.width(),
            height: img.height(),
            angle: f.angle,
            quad: f.quad,
            automatic: true,
        })
    }

    /// The held page `id` and what it was made from.
    fn raw_of(&self, id: u64) -> Result<(StoredPage, Raw), String> {
        let p = {
            let map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
            map.get(&id).cloned().ok_or_else(|| t("error.page_gone"))?
        };
        let raw = p.raw.clone().ok_or_else(|| t("edit.no_raw"))?;
        Ok((p, raw))
    }

    /// Holds `p` as a new page and tells the window about it.
    fn hold(&self, p: StoredPage, blank: bool) -> PageInfo {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let info = PageInfo {
            keep: None,
            id,
            sheet: p.sheet.1,
            side: p.side,
            width: p.width,
            height: p.height,
            rotate: 0,
            blank,
        };
        self.pages
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(id, p);
        info
    }

    /// The page `id` cut again from the page as scanned with the user's `frame` (on the page
    /// as scanned, see [`page_frame`](Self::page_frame)), then cleaned and converted as it was
    /// when scanned, without straightening by its text lines. A new page; `id` stays held.
    pub fn recrop(&self, id: u64, frame: Frame) -> Result<PageInfo, String> {
        let (p, raw) = self.raw_of(id)?;
        let opt = lectoscan_doc::page::by_hand(Options {
            dpi: p.dpi,
            ..raw.made_with
        });
        let done = lectoscan_doc::page::prepare_framed(&raw.jpeg, &frame, opt)
            .map_err(|e| page_error(&e))?;
        self.log.info(format!(
            "page cut by hand: {} x {} px, turned {:.1} degrees",
            done.width, done.height, frame.angle
        ));
        let jpeg: Arc<[u8]> = match done.jpeg {
            Some(j) => j.into(),
            None => raw.jpeg.clone(),
        };
        let page = StoredPage {
            jpeg,
            ccitt: done.ccitt.map(Into::into),
            width: done.width,
            height: done.height,
            raw: Some(Raw {
                jpeg: raw.jpeg.clone(),
                made_with: opt,
                frame: Some(frame),
            }),
            // the hints were about the automatic cut
            review: p.review.without_marks(),
            ..p
        };
        Ok(self.hold(page, done.blank))
    }

    /// The pages `first` and `second` (id, clockwise turn as shown) as one page, each turned as
    /// shown: `first` left of `second` (`side_by_side`) or above it. The second takes the first's
    /// resolution; black and white when both are, grey when both are grey or black and white,
    /// else colour. The new page has no turn and belongs where the first did; both stay held.
    pub fn join_pages(
        &self,
        first: (u64, u16),
        second: (u64, u16),
        side_by_side: bool,
    ) -> Result<PageInfo, String> {
        let (a, b) = {
            let map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
            let get = |id: u64| map.get(&id).cloned().ok_or_else(|| t("error.page_gone"));
            (get(first.0)?, get(second.0)?)
        };
        if first.0 == second.0 {
            return Err(t("edit.join_same"));
        }
        let decode = |p: &StoredPage, turn: u16| {
            lectoscan_doc::page::decode(&p.jpeg)
                .map(|img| lectoscan_doc::edit::turned(img, turn))
                .map_err(|e| page_error(&e))
        };
        let one = decode(&a, first.1)?;
        let two = lectoscan_doc::edit::rescaled(decode(&b, second.1)?, b.dpi, a.dpi);
        let joined = lectoscan_doc::edit::join(&one, &two, side_by_side);
        let grey = |p: &StoredPage| lectoscan_doc::page::jpeg_components(&p.jpeg) == Some(1);
        let mode = if a.ccitt.is_some() && b.ccitt.is_some() {
            lectoscan_doc::tone::Mode::BlackWhite
        } else if grey(&a) && grey(&b) {
            lectoscan_doc::tone::Mode::Gray
        } else {
            lectoscan_doc::tone::Mode::Color
        };
        // both pages are prepared already: only their tone is decided again
        let base = a.raw.as_ref().map_or(
            Options {
                dpi: a.dpi,
                crop: false,
                straighten_text: false,
                mode,
                clean: false,
                holes: false,
                sharpen: false,
                enhance_photo: false,
                photo_cut: false,
                find_pale: false,
                quality: Default::default(),
            },
            |r| r.made_with,
        );
        let opt = Options {
            dpi: a.dpi,
            mode,
            clean: false,
            holes: false,
            sharpen: false,
            enhance_photo: false,
            photo_cut: false,
            find_pale: false,
            ..base
        };
        let made = made_from(joined, opt, None)?;
        self.log.info(format!(
            "two pages joined {}: {} x {} px",
            if side_by_side {
                "side by side"
            } else {
                "one above the other"
            },
            made.width,
            made.height
        ));
        let page = StoredPage {
            jpeg: made.jpeg.into(),
            ccitt: made.ccitt.map(Into::into),
            width: made.width,
            height: made.height,
            raw: Some(made.raw),
            review: a.review.without_marks(),
            joint: Some(Arc::new(crate::rescue::Joint {
                first: (a.piece(), first.1),
                second: (b.piece(), second.1),
                side_by_side,
            })),
            on_disk: a.on_disk && b.on_disk,
            kept: [a.kept, b.kept].concat(),
            own: [a.own, b.own].concat(),
            ..a
        };
        Ok(self.hold(page, made.blank))
    }

    /// The page `id` as part of the document the page `like` belongs to (its document between
    /// separator sheets and its sheet, which is what splitting goes by). A new page; `id` stays
    /// held.
    pub fn move_to_document(&self, id: u64, like: u64) -> Result<PageInfo, String> {
        let (p, l) = {
            let map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
            let get = |id: u64| map.get(&id).cloned().ok_or_else(|| t("error.page_gone"));
            (get(id)?, get(like)?)
        };
        let page = StoredPage {
            sheet: l.sheet,
            part: l.part,
            part_name: l.part_name,
            ..p
        };
        // whether it is blank is the window's to keep: it knows the page already
        Ok(self.hold(page, false))
    }

    /// The pages of `files` (JPEG and PNG: one page each; PDF: each of its pages, drawn at the
    /// active profile's resolution; Windows only) as held pages, prepared with the active
    /// profile's colour mode and cleaning but not cut or straightened: they belong to the
    /// document of the page `like` (where they are put; the next scan's when `None`). All files
    /// or none: the message names the file that could not be read.
    pub fn add_files(&self, files: &[PathBuf], like: Option<u64>) -> Result<Vec<PageInfo>, String> {
        let s = self.settings();
        let automatic = s.active().is_some_and(|p| p.automatic);
        let base = Options {
            dpi: if automatic { AUTOMATIC_DPI } else { s.dpi },
            crop: false,
            straighten_text: false,
            mode: s.color_mode().doc_mode(),
            clean: s.active().is_none_or(Profile::cleans_background),
            holes: s.active().is_none_or(Profile::removes_holes),
            sharpen: s.active().is_some_and(|p| p.sharpen_text),
            enhance_photo: s.active().is_some_and(Profile::enhances_photos),
            photo_cut: false,
            find_pale: s.drop_blank,
            quality: s
                .active()
                .map_or_else(Default::default, |p| p.file_size.quality()),
        };
        let mut made: Vec<Made> = Vec::new();
        for path in files {
            let name = file_name(path);
            let size = std::fs::metadata(path)
                .map_err(|e| {
                    tf(
                        "edit.file_unreadable",
                        &[("file", &name), ("error", &e.to_string())],
                    )
                })?
                .len();
            if size > MAX_FILE_MB * 1_000_000 {
                return Err(tf(
                    "edit.file_too_big",
                    &[("file", &name), ("max", &MAX_FILE_MB.to_string())],
                ));
            }
            let bytes = std::fs::read(path).map_err(|e| {
                tf(
                    "edit.file_unreadable",
                    &[("file", &name), ("error", &e.to_string())],
                )
            })?;
            if lectoscan_doc::edit::is_pdf(&bytes) {
                let mut failed = None;
                lectoscan_doc::pdf_pages::render(&bytes, base.dpi, |img| {
                    match made_from(img, base, None) {
                        Ok(m) => made.push(m),
                        Err(e) => failed = Some(e),
                    }
                    Ok(())
                })
                .map_err(|e| file_error(&name, &e))?;
                if let Some(e) = failed {
                    return Err(e);
                }
            } else {
                let picture =
                    lectoscan_doc::edit::read_picture(&bytes).map_err(|e| file_error(&name, &e))?;
                let dpi = picture.dpi.unwrap_or_else(|| {
                    lectoscan_doc::edit::guess_dpi(picture.image.width(), picture.image.height())
                });
                made.push(made_from(picture.image, Options { dpi, ..base }, None)?);
            }
        }
        let place = like.and_then(|id| {
            let map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
            map.get(&id).map(|p| (p.sheet, p.part, p.part_name.clone()))
        });
        let (sheet, part, part_name) = place.unwrap_or_else(|| {
            let scan = self.scans.fetch_add(1, Ordering::SeqCst) + 1;
            let part = self.parts.lock().unwrap_or_else(|p| p.into_inner()).0;
            ((scan, 1), part, None)
        });
        let scanned = now_local();
        self.log.info(format!(
            "{} pages added from {} files",
            made.len(),
            files.len()
        ));
        Ok(made
            .into_iter()
            .map(|m| {
                let dpi = m.raw.made_with.dpi;
                let own = self.keep_added(&m.raw.jpeg, dpi, &s.profile);
                let page = StoredPage {
                    jpeg: m.jpeg.into(),
                    ccitt: m.ccitt.map(Into::into),
                    width: m.width,
                    height: m.height,
                    dpi,
                    doc: None,
                    sheet,
                    side: "front",
                    part,
                    part_name: part_name.clone(),
                    kind: None,
                    raw: Some(m.raw),
                    scanned,
                    scanner: None,
                    review: Default::default(),
                    on_disk: own.is_some(),
                    kept: own.clone().into_iter().collect(),
                    own: own.into_iter().collect(),
                    joint: None,
                };
                self.hold(page, m.blank)
            })
            .collect())
    }

    /// The bytes the held pages take: their JPEGs, black and white images and the pages as
    /// scanned (counted once when several pages share it), for diagnostics.
    pub fn held_bytes(&self) -> usize {
        let map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
        let mut raws: Vec<*const u8> = Vec::new();
        let mut total = 0;
        for p in map.values() {
            total += p.jpeg.len() + p.ccitt.as_ref().map_or(0, |c| c.len());
            if let Some(r) = &p.raw {
                let at = r.jpeg.as_ptr();
                if !raws.contains(&at) {
                    raws.push(at);
                    total += r.jpeg.len();
                }
            }
        }
        total
    }
}
