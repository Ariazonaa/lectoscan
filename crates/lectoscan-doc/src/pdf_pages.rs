//! The pages of a PDF file as pictures, for adding them to a scan. Windows draws them with its
//! own PDF renderer (`Windows.Data.Pdf`, the one the system's PDF previews use), macOS with Core
//! Graphics, other systems with Poppler's programs `pdfinfo` and `pdftoppm` if they are installed.

use image::RgbImage;

use crate::edit::EditError;

/// The most pages taken from one PDF at once.
pub const MAX_PAGES: u32 = 200;
/// The longest side of a page drawn, in pixels (a poster-sized page is drawn smaller).
pub const MAX_SIDE: u32 = 14_000;

/// Whether this system can draw PDF pages.
pub fn supported() -> bool {
    backend::supported()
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
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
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

    use super::{EditError, MAX_PAGES, drawn_width};

    pub fn supported() -> bool {
        true
    }

    fn err(e: windows::core::Error) -> EditError {
        EditError::Pdf(e.message().to_string())
    }

    pub fn render(
        bytes: &[u8],
        dpi: u16,
        mut each: impl FnMut(RgbImage) -> Result<(), EditError>,
    ) -> Result<u32, EditError> {
        crate::com::init();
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

#[cfg(target_os = "macos")]
mod backend {
    use std::ffi::c_void;
    use std::ptr::NonNull;

    use image::RgbImage;
    use objc2::rc::autoreleasepool;
    use objc2_core_foundation::{CFData, CFRetained, CGPoint, CGRect, CGSize};
    use objc2_core_graphics::{
        CGColorSpace, CGContext, CGDataProvider, CGImageAlphaInfo, CGPDFBox, CGPDFDocument,
        CGPDFPage,
    };

    use super::{EditError, MAX_PAGES, drawn_width};

    pub fn supported() -> bool {
        true
    }

    fn err(what: &str) -> EditError {
        EditError::Pdf(what.into())
    }

    pub fn render(
        bytes: &[u8],
        dpi: u16,
        mut each: impl FnMut(RgbImage) -> Result<(), EditError>,
    ) -> Result<u32, EditError> {
        let data = CFData::from_bytes(bytes);
        let provider = CGDataProvider::with_cf_data(Some(&data)).ok_or_else(|| err("no memory"))?;
        let doc = CGPDFDocument::with_provider(Some(&provider)).ok_or_else(|| err("no PDF"))?;
        if !CGPDFDocument::is_unlocked(Some(&doc)) {
            return Err(err("password"));
        }
        let pages = u32::try_from(CGPDFDocument::number_of_pages(Some(&doc))).unwrap_or(u32::MAX);
        match pages {
            0 => return Err(err("no pages")),
            n if n > MAX_PAGES => return Err(EditError::PdfTooLong(n)),
            _ => {}
        }
        for i in 1..=pages {
            let img = autoreleasepool(|_| {
                let page = CGPDFDocument::page(Some(&doc), i as usize);
                page.and_then(|p| draw(&p, dpi))
            });
            each(img.ok_or_else(|| err("page not drawn"))?)?;
        }
        Ok(pages)
    }

    unsafe extern "C-unwind" {
        // not in objc2-core-graphics
        fn CGBitmapContextCreate(
            data: *mut c_void,
            width: usize,
            height: usize,
            bits_per_component: usize,
            bytes_per_row: usize,
            space: Option<&CGColorSpace>,
            bitmap_info: u32,
        ) -> Option<NonNull<CGContext>>;
    }

    /// `page`, as it is shown (cropped and turned), at `dpi` on white.
    fn draw(page: &CGPDFPage, dpi: u16) -> Option<RgbImage> {
        // points, 72 to the inch
        let size = CGPDFPage::box_rect(Some(page), CGPDFBox::CropBox).size;
        let (mut wide, mut high) = (size.width.abs(), size.height.abs());
        if CGPDFPage::rotation_angle(Some(page)).rem_euclid(180) == 90 {
            (wide, high) = (high, wide);
        }
        let sizes = [wide, high];
        if sizes.iter().any(|s| !s.is_finite() || *s <= 0.0) {
            return None;
        }
        let pixels = |points: f64| (points * 96.0 / 72.0) as f32;
        let w = drawn_width(pixels(wide), pixels(high), dpi);
        let scale = f64::from(w) / wide;
        let h = (high * scale).round().max(1.0) as u32;
        let mut buf = vec![255_u8; w as usize * h as usize * 4];
        let space = CGColorSpace::new_device_rgb()?;
        // SAFETY: `buf` holds `h` rows of `w` pixels with four bytes each, the layout asked for
        // (8 bits per colour, the fourth byte unused). It outlives the context, which is dropped
        // before `buf` is read.
        let ctx = unsafe {
            CGBitmapContextCreate(
                buf.as_mut_ptr().cast(),
                w as usize,
                h as usize,
                8,
                w as usize * 4,
                Some(&space),
                CGImageAlphaInfo::NoneSkipLast.0,
            )
        }?;
        // SAFETY: a function with "Create" in its name hands over what it returns.
        let ctx: CFRetained<CGContext> = unsafe { CFRetained::from_raw(ctx) };
        let c = Some(&*ctx);
        CGContext::scale_ctm(c, f64::from(w) / wide, f64::from(h) / high);
        // the page's crop box, turned as the page says, fills this rectangle
        let rect = CGRect {
            origin: CGPoint { x: 0.0, y: 0.0 },
            size: CGSize {
                width: wide,
                height: high,
            },
        };
        let fit = CGPDFPage::drawing_transform(Some(page), CGPDFBox::CropBox, rect, 0, true);
        CGContext::concat_ctm(c, fit);
        CGContext::draw_pdf_page(c, Some(page));
        drop(ctx);
        let rgb = buf.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]);
        RgbImage::from_raw(w, h, rgb.collect())
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod backend {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    use std::path::{Path, PathBuf};
    use std::process::Stdio;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    use image::RgbImage;

    use super::{EditError, MAX_PAGES, MAX_SIDE};
    use crate::ocr::backend::{finish, program};

    /// Longest one page may take.
    const RUN_LIMIT: Duration = Duration::from_secs(120);

    pub fn supported() -> bool {
        ["pdfinfo", "pdftoppm"].iter().all(|name| {
            let mut cmd = program(name);
            cmd.arg("-v").stdin(Stdio::null());
            cmd.stdout(Stdio::null()).stderr(Stdio::null());
            cmd.status().is_ok()
        })
    }

    fn err(e: impl ToString) -> EditError {
        EditError::Pdf(e.to_string())
    }

    /// The PDF where Poppler's programs find it, readable for this user only; gone when dropped.
    struct Kept(PathBuf);

    impl Kept {
        fn new(bytes: &[u8]) -> std::io::Result<Kept> {
            static N: AtomicU32 = AtomicU32::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let time = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let name = format!("lectoscan-{}-{n}-{time}.pdf", std::process::id());
            let path = std::env::temp_dir().join(name);
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)?;
            let kept = Kept(path);
            file.write_all(bytes)?;
            Ok(kept)
        }
    }

    impl Drop for Kept {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// What `name` prints about `file`; an error if it fails.
    fn run(name: &str, args: &[String], file: &Path) -> Result<Vec<u8>, EditError> {
        let child = program(name)
            .env("LC_ALL", "C")
            .args(args)
            .arg(file)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(err)?;
        let (status, out) = finish(child, Vec::new(), RUN_LIMIT).map_err(err)?;
        if status.success() {
            Ok(out)
        } else {
            Err(err(format!("{name}: {status}")))
        }
    }

    pub fn render(
        bytes: &[u8],
        dpi: u16,
        mut each: impl FnMut(RgbImage) -> Result<(), EditError>,
    ) -> Result<u32, EditError> {
        if !supported() {
            return Err(EditError::PdfUnsupported);
        }
        let file = Kept::new(bytes).map_err(err)?;
        let last = MAX_PAGES.to_string();
        let info = run("pdfinfo", &["-l".into(), last], &file.0)?;
        let info = String::from_utf8_lossy(&info);
        let (pages, longest) = read_info(&info).ok_or_else(|| err("no pages"))?;
        if pages > MAX_PAGES {
            return Err(EditError::PdfTooLong(pages));
        }
        for i in 1..=pages {
            let long = longest.get(i as usize - 1).copied().unwrap_or(0.0);
            let i = i.to_string();
            let mut args: Vec<String> = ["-singlefile", "-cropbox", "-f", &i, "-l", &i]
                .map(str::to_owned)
                .to_vec();
            if long * f64::from(dpi) / 72.0 > f64::from(MAX_SIDE) {
                args.extend(["-scale-to".into(), MAX_SIDE.to_string()]);
            } else {
                args.extend(["-r".into(), dpi.max(1).to_string()]);
            }
            let ppm = run("pdftoppm", &args, &file.0)?;
            each(read_ppm(&ppm).ok_or_else(|| err("page not drawn"))?)?;
        }
        Ok(pages)
    }

    /// The number of pages and each page's longer side in points, from what `pdfinfo` prints.
    fn read_info(info: &str) -> Option<(u32, Vec<f64>)> {
        let mut pages = 0;
        let mut longest = Vec::new();
        for l in info.lines() {
            let Some((key, value)) = l.split_once(':') else {
                continue;
            };
            if key == "Pages" {
                pages = value.trim().parse().ok()?;
            } else if key.starts_with("Page") && key.ends_with("size") {
                // "Page    1 size:  595.28 x 841.89 pts (A4)"
                let mut sides = value.split_whitespace().filter_map(|w| w.parse().ok());
                let (a, b): (f64, f64) = (sides.next()?, sides.next()?);
                longest.push(a.max(b));
            }
        }
        (pages > 0).then_some((pages, longest))
    }

    /// The picture in a binary PPM file.
    fn read_ppm(ppm: &[u8]) -> Option<RgbImage> {
        let mut at = 0;
        let mut head = [0; 3];
        let rest = ppm.strip_prefix(b"P6")?;
        for n in &mut head {
            at += rest[at..].iter().position(|b| !b.is_ascii_whitespace())?;
            let len = rest[at..].iter().position(u8::is_ascii_whitespace)?;
            *n = std::str::from_utf8(&rest[at..at + len])
                .ok()?
                .parse()
                .ok()?;
            at += len;
        }
        let [w, h, 255] = head else { return None };
        let size = w as usize * h as usize * 3;
        RgbImage::from_raw(w, h, rest.get(at + 1..at + 1 + size)?.to_vec())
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
