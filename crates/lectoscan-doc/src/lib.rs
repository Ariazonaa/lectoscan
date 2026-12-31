//! Documents from scanned pages.

mod backing;
pub mod blank;
pub mod card;
pub mod carrier;
pub mod clean;
#[cfg(windows)]
mod com;
pub mod crop;
pub mod deskew;
pub mod edit;
#[cfg(feature = "faces")]
pub mod faces;
pub mod fields;
mod glyphless;
pub mod holes;
pub mod kind;
mod language;
pub mod mrc;
pub mod ocr;
pub mod orient;
#[cfg(feature = "paddle")]
pub mod paddle;
pub mod page;
pub mod page_no;
pub mod patch;
pub mod pdf;
mod pdf_crypt;
mod pdf_file;
pub mod pdf_ocr;
pub mod pdf_pages;
pub mod pdf_view;
pub mod photo;
mod photo_edges;
pub mod qr;
pub mod quality;
pub mod receipt;
pub mod streaks;
mod textrows;
pub mod tone;

pub use ocr::{TextLine, TextWord, read_text};
pub use pdf::{PdfDate, PdfError, PdfMeta, PdfPage, Protection, write_pdf, write_pdf_with};
