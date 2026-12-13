//! Documents from scanned pages.

pub mod blank;
pub mod crop;
pub mod ocr;
pub mod orient;
pub mod page;
pub mod pdf;

pub use ocr::{TextLine, TextWord, read_text};
pub use pdf::{PdfError, PdfPage, write_pdf};
