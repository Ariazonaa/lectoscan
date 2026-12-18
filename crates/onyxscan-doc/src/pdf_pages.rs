//! The pages of a PDF file as pictures, for adding them to a scan. Windows draws them with its
//! own PDF renderer (`Windows.Data.Pdf`, the one the system's PDF previews use); elsewhere there
//! is none, and PDF files cannot be added (JPEG and PNG can).

use image::RgbImage;

use crate::edit::EditError;

/// The most pages taken from one PDF at once.
pub const MAX_PAGES: u32 = 200;
/// The longest side of a page drawn, in pixels (a poster-sized page is drawn smaller).
pub const MAX_SIDE: u32 = 14_000;

/// Whether this system can draw PDF pages.
pub fn supported() -> bool {
    cfg!(windows)
}

/// Draws each page of the PDF `bytes` at `dpi` on white and hands it to `each`, one after the
/// other (only one page is held at a time); returns how many pages there were. A PDF with a
/// password, a broken one or one of more than [`MAX_PAGES`] pages is refused before any page is
/// handed over.
pub fn render(
    bytes: &[u8],
    dpi: u16,
    each: impl FnMut(RgbImage) -> Result<(), EditError>,
) -> Result<u32, EditError> {
    backend::render(bytes, dpi, each)
}

/// The width in pixels a page `points_wide` device independent pixels (1/96 inch) wide gets at
/// `dpi`, and the factor for its height, so that neither side passes [`MAX_SIDE`].
#[cfg_attr(not(windows), allow(dead_code))]
fn drawn_width(wide: f32, high: f32, dpi: u16) -> u32 {
    let f = f32::from(dpi.max(1)) / 96.0;
    let (w, h) = ((wide * f).max(1.0), (high * f).max(1.0));
    let shrink = (MAX_SIDE as f32 / w.max(h)).min(1.0);
    (w * shrink).round().max(1.0) as u32
}

#[cfg(windows)]
mod backend {
    use image::RgbImage;
    use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use windows::Security::Cryptography::CryptographicBuffer;
    use windows::Storage::Streams::{Buffer, InMemoryRandomAccessStream, InputStreamOptions};
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

    use super::{EditError, MAX_PAGES, drawn_width};

    fn err(e: windows::core::Error) -> EditError {
        EditError::Pdf(e.message().to_string())
    }

    pub fn render(
        bytes: &[u8],
        dpi: u16,
        mut each: impl FnMut(RgbImage) -> Result<(), EditError>,
    ) -> Result<u32, EditError> {
        // SAFETY: plain COM initialisation, no pointers handed over.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let input = InMemoryRandomAccessStream::new().map_err(err)?;
        let data = CryptographicBuffer::CreateFromByteArray(bytes).map_err(err)?;
        input.WriteAsync(&data).map_err(err)?.join().map_err(err)?;
        input.Seek(0).map_err(err)?;
        let doc = PdfDocument::LoadFromStreamAsync(&input)
            .map_err(err)?
            .join()
            .map_err(err)?;
        let pages = doc.PageCount().map_err(err)?;
        if pages > MAX_PAGES {
            return Err(EditError::PdfTooLong(pages));
        }
        for i in 0..pages {
            let page = doc.GetPage(i).map_err(err)?;
            let size = page.Size().map_err(err)?;
            let options = PdfPageRenderOptions::new().map_err(err)?;
            options
                .SetDestinationWidth(drawn_width(size.Width, size.Height, dpi))
                .map_err(err)?;
            // PNG, the renderer's default: no second lossy compression
            let out = InMemoryRandomAccessStream::new().map_err(err)?;
            page.RenderWithOptionsToStreamAsync(&out, &options)
                .map_err(err)?
                .join()
                .map_err(err)?;
            let len = u32::try_from(out.Size().map_err(err)?)
                .map_err(|_| EditError::Pdf("page too large".into()))?;
            out.Seek(0).map_err(err)?;
            let buffer = Buffer::Create(len).map_err(err)?;
            let read = out
                .ReadAsync(&buffer, len, InputStreamOptions::None)
                .map_err(err)?
                .join()
                .map_err(err)?;
            let mut png = windows::core::Array::<u8>::new();
            CryptographicBuffer::CopyToByteArray(&read, &mut png).map_err(err)?;
            let picture = crate::edit::read_picture(&png)?;
            each(picture.image)?;
        }
        Ok(pages)
    }
}

#[cfg(not(windows))]
mod backend {
    use image::RgbImage;

    use super::EditError;

    pub fn render(
        _bytes: &[u8],
        _dpi: u16,
        _each: impl FnMut(RgbImage) -> Result<(), EditError>,
    ) -> Result<u32, EditError> {
        Err(EditError::PdfUnsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_drawn_at_the_resolution_within_the_largest_side() {
        // A4 in device independent pixels: 793.7 x 1122.5
        assert_eq!(drawn_width(793.7, 1122.5, 300), 2480);
        assert_eq!(drawn_width(793.7, 1122.5, 96), 794);
        // a poster 2 m long
        let w = drawn_width(3000.0, 7560.0, 300);
        assert!(w < MAX_SIDE / 2, "{w}");
    }
}
