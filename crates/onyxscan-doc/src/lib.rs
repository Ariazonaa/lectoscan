//! Documents from scanned pages.

pub mod blank;
pub mod card;
pub mod clean;
pub mod crop;
pub mod deskew;
pub mod fields;
mod glyphless;
pub mod kind;
pub mod mrc;
pub mod ocr;
pub mod orient;
pub mod page;
pub mod pdf;
mod pdf_crypt;
pub mod qr;
pub mod receipt;
mod textrows;
pub mod tone;

pub use ocr::{TextLine, TextWord, read_text};
pub use pdf::{PdfDate, PdfError, PdfMeta, PdfPage, Protection, write_pdf, write_pdf_with};
