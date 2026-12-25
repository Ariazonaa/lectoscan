//! The pages of a PDF this crate wrote (see [`crate::pdf`]) as pictures, for a preview where the
//! system has no PDF renderer (the service on Linux). It reads the page images the writer put in:
//! a JPEG, a black and white image, or the layers of high compression. It is no PDF reader: a
//! file from another program, a changed one or one with a password gives `None`.

use image::{GrayImage, RgbImage, imageops};

use crate::tone::decode_g4;

/// The most pixels a page image may have; a larger one is not decoded.
const MAX_PIXELS: u64 = 250_000_000;

/// One object: its dictionary (or other value) and its stream.
struct Object<'a> {
    dict: &'a str,
    data: &'a [u8],
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// The text up to the end of the line at `at`.
fn line(pdf: &[u8], at: usize) -> Option<&str> {
    let rest = pdf.get(at..)?;
    let end = rest.iter().take(200).position(|b| *b == b'\n')?;
    std::str::from_utf8(&rest[..end]).ok()
}

/// The value behind `key` in a dictionary as the writer writes it: up to the next space.
fn value<'a>(dict: &'a str, key: &str) -> Option<&'a str> {
    let at = dict.find(key)? + key.len();
    dict[at..].split_whitespace().next()
}

fn number(dict: &str, key: &str) -> Option<usize> {
    value(dict, key)?.parse().ok()
}

/// A PDF of this crate, opened for its pages.
pub struct View<'a> {
    pdf: &'a [u8],
    offsets: Vec<usize>,
    pages: Vec<usize>,
}

impl<'a> View<'a> {
    /// Opens `pdf`; `None` if it is not one of ours or has a password.
    pub fn open(pdf: &'a [u8]) -> Option<View<'a>> {
        if !pdf.starts_with(b"%PDF-1.7\n") {
            return None;
        }
        let tail = pdf.len().saturating_sub(400);
        let end = &pdf[tail..];
        if find(end, b"/Encrypt ").is_some() {
            return None;
        }
        let start = tail + find(end, b"startxref\n")? + 10;
        let xref: usize = line(pdf, start)?.parse().ok()?;
        if line(pdf, xref)? != "xref" {
            return None;
        }
        let head = line(pdf, xref + 5)?;
        let count: usize = head.strip_prefix("0 ")?.parse().ok()?;
        // entries of 20 bytes; the first is the free one
        let table = xref + 5 + head.len() + 1;
        let entries = pdf.get(table..table.checked_add(count.checked_mul(20)?)?)?;
        let offsets = entries
            .as_chunks::<20>()
            .0
            .iter()
            .skip(1)
            .map(|e| std::str::from_utf8(&e[..10]).ok()?.parse().ok())
            .collect::<Option<Vec<usize>>>()?;
        let mut view = View {
            pdf,
            offsets,
            pages: Vec::new(),
        };
        let tree = view.object(2)?.dict;
        let kids = tree.split_once("/Kids [")?.1.split_once(']')?.0;
        view.pages = kids
            .split(" 0 R")
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .map(|k| k.parse().ok())
            .collect::<Option<Vec<usize>>>()?;
        Some(view)
    }

    /// How many pages it has.
    pub fn pages(&self) -> usize {
        self.pages.len()
    }

    fn object(&self, no: usize) -> Option<Object<'a>> {
        let at = *self.offsets.get(no.checked_sub(1)?)?;
        let head = line(self.pdf, at)?;
        if head != format!("{no} 0 obj") {
            return None;
        }
        let body = self.pdf.get(at + head.len() + 1..)?;
        // a dictionary ends at its stream or with the object
        let end = find(body, b"\nendobj\n")?;
        let (dict, data) = match find(&body[..end], b"\nstream\n") {
            None => (&body[..end], &body[..0]),
            Some(s) => (&body[..s], &body[s + 8..]),
        };
        let dict = std::str::from_utf8(dict).ok()?;
        if data.is_empty() {
            return Some(Object { dict, data });
        }
        let len = number(dict, "/Length ")?;
        Some(Object {
            dict,
            data: data.get(..len)?,
        })
    }

    /// Page `index` (from 0) as shown, at most `side` pixels long.
    pub fn page(&self, index: usize, side: u32) -> Option<RgbImage> {
        let no = *self.pages.get(index)?;
        let page = self.object(no)?;
        let base = self.object(number(page.dict, &format!("/Im{no} "))?)?;
        let mut img = picture(&base)?;
        if let Some(fg_no) = number(page.dict, &format!("/Fg{no} ")) {
            let fg = self.object(fg_no)?;
            let mask = bilevel(&self.object(number(fg.dict, "/SMask ")?)?)?;
            let (w, h) = fit(mask.dimensions(), side);
            // the share of text in each pixel shown
            let mask = imageops::thumbnail(&mask, w, h);
            let fg = scaled(&picture(&fg)?, w, h);
            img = scaled(&img, w, h);
            for ((p, f), m) in img.pixels_mut().zip(fg.pixels()).zip(mask.pixels()) {
                // the mask is black (0) where there is text
                let paper = u32::from(m.0[0]);
                for c in 0..3 {
                    let v = u32::from(p.0[c]) * paper + u32::from(f.0[c]) * (255 - paper);
                    p.0[c] = (v / 255) as u8;
                }
            }
        } else {
            img = shrink(img, side);
        }
        Some(match value(page.dict, "/Rotate ")? {
            "0" => img,
            "90" => imageops::rotate90(&img),
            "180" => imageops::rotate180(&img),
            "270" => imageops::rotate270(&img),
            _ => return None,
        })
    }
}

/// `size` shrunk so that no side is longer than `side`; never enlarged.
fn fit((w, h): (u32, u32), side: u32) -> (u32, u32) {
    let longest = w.max(h).max(1);
    if longest <= side {
        return (w.max(1), h.max(1));
    }
    let part = |v: u32| (u64::from(v) * u64::from(side) / u64::from(longest)).max(1) as u32;
    (part(w), part(h))
}

/// `img` shrunk so that no side is longer than `side`.
pub fn shrink(img: RgbImage, side: u32) -> RgbImage {
    let (w, h) = fit(img.dimensions(), side);
    if (w, h) == img.dimensions() {
        return img;
    }
    imageops::thumbnail(&img, w, h)
}

fn scaled(img: &RgbImage, w: u32, h: u32) -> RgbImage {
    imageops::resize(img, w, h, imageops::FilterType::Triangle)
}

fn size(o: &Object) -> Option<(u32, u32)> {
    let w = u32::try_from(number(o.dict, "/Width ")?).ok()?;
    let h = u32::try_from(number(o.dict, "/Height ")?).ok()?;
    let pixels = u64::from(w) * u64::from(h);
    (pixels > 0 && pixels <= MAX_PIXELS).then_some((w, h))
}

fn bilevel(o: &Object) -> Option<GrayImage> {
    let (w, h) = size(o)?;
    let bits = decode_g4(o.data, w, h)?;
    Some(GrayImage::from_fn(w, h, |x, y| {
        image::Luma([if bits.black(x, y) { 0 } else { 255 }])
    }))
}

fn picture(o: &Object) -> Option<RgbImage> {
    let (w, h) = size(o)?;
    match value(o.dict, "/Filter ")? {
        "/DCTDecode" => crate::page::decode(o.data).ok(),
        "/CCITTFaxDecode" => {
            let g = bilevel(o)?;
            Some(image::DynamicImage::ImageLuma8(g).to_rgb8())
        }
        "/FlateDecode" => {
            let grey = value(o.dict, "/ColorSpace ")? == "/DeviceGray";
            let len = w as usize * h as usize * if grey { 1 } else { 3 };
            let raw = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(o.data, len).ok()?;
            if grey {
                let g = GrayImage::from_raw(w, h, raw)?;
                Some(image::DynamicImage::ImageLuma8(g).to_rgb8())
            } else {
                RgbImage::from_raw(w, h, raw)
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mrc::{Filter, Layer, Mrc};
    use crate::pdf::{PdfMeta, PdfPage, Protection, write_pdf, write_pdf_with};
    use crate::tone::{Bilevel, ccitt_g4};
    use image::Rgb;

    const RED: [u8; 3] = [200, 30, 30];

    /// White with a red block at the top left.
    fn sheet(w: u32, h: u32) -> RgbImage {
        RgbImage::from_fn(w, h, |x, y| {
            Rgb(if x < w / 2 && y < h / 2 {
                RED
            } else {
                [255; 3]
            })
        })
    }

    fn jpeg(img: &RgbImage) -> Vec<u8> {
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95)
            .encode_image(img)
            .unwrap();
        out
    }

    fn page(jpeg: &[u8], rotate: u16) -> PdfPage<'_> {
        PdfPage {
            jpeg,
            ccitt: None,
            mrc: None,
            width: 200,
            height: 100,
            dpi: 100,
            rotate,
            text: &[],
        }
    }

    fn red(p: &Rgb<u8>) -> bool {
        p.0[0] > 150 && p.0[1] < 90
    }

    #[test]
    fn a_colour_page_comes_back_smaller_and_turned() {
        let j = jpeg(&sheet(200, 100));
        let pdf = write_pdf(&[page(&j, 0), page(&j, 90)]).unwrap();
        let v = View::open(&pdf).unwrap();
        assert_eq!(v.pages(), 2);
        let first = v.page(0, 100).unwrap();
        assert_eq!(first.dimensions(), (100, 50));
        assert!(red(first.get_pixel(10, 10)) && !red(first.get_pixel(90, 40)));
        // turned clockwise: the block is at the top right
        let second = v.page(1, 1000).unwrap();
        assert_eq!(second.dimensions(), (100, 200));
        assert!(red(second.get_pixel(90, 10)) && !red(second.get_pixel(10, 10)));
        assert!(v.page(2, 100).is_none());
    }

    #[test]
    fn black_and_white_and_layers_come_back() {
        let mut bits = Bilevel::new(200, 100);
        for y in 0..50 {
            for x in 0..100 {
                bits.set_black(x, y);
            }
        }
        let g4 = ccitt_g4(&bits);
        let j = jpeg(&sheet(200, 100));
        let layer = |c: [u8; 3]| Layer {
            data: miniz_oxide::deflate::compress_to_vec_zlib(&c.repeat(50), 6),
            width: 10,
            height: 5,
            grey: false,
            filter: Filter::Flate,
        };
        let mrc = Mrc {
            mask: g4.clone(),
            foreground: layer(RED),
            background: layer([250, 250, 210]),
        };
        let pdf = write_pdf(&[
            PdfPage {
                ccitt: Some(&g4),
                ..page(&j, 0)
            },
            PdfPage {
                mrc: Some(&mrc),
                ..page(&j, 0)
            },
        ])
        .unwrap();
        let v = View::open(&pdf).unwrap();
        let bw = v.page(0, 100).unwrap();
        assert_eq!(bw.get_pixel(10, 10).0, [0; 3]);
        assert_eq!(bw.get_pixel(90, 40).0, [255; 3]);
        let layers = v.page(1, 100).unwrap();
        assert!(red(layers.get_pixel(10, 10)));
        assert_eq!(layers.get_pixel(90, 40).0, [250, 250, 210]);
    }

    #[test]
    fn other_files_give_nothing() {
        let j = jpeg(&sheet(200, 100));
        let secret = write_pdf_with(
            &[page(&j, 0)],
            &PdfMeta::default(),
            Protection::Password("made-up"),
        )
        .unwrap();
        assert!(View::open(&secret).is_none());
        for other in [&b""[..], b"%PDF-1.7\n", b"%PDF-1.4\nstartxref\n9\n%%EOF"] {
            assert!(View::open(other).is_none());
        }
        // a file cut off anywhere, or with a byte changed, never panics
        let pdf = write_pdf(&[page(&j, 0)]).unwrap();
        for cut in (0..pdf.len()).step_by(37) {
            if let Some(v) = View::open(&pdf[..cut]) {
                let _ = v.page(0, 50);
            }
            let mut bad = pdf.clone();
            bad[cut] = b'9';
            if let Some(v) = View::open(&bad) {
                let _ = v.page(0, 50);
            }
        }
    }

    #[test]
    fn sizes_shrink_but_never_grow() {
        assert_eq!(fit((200, 100), 100), (100, 50));
        assert_eq!(fit((20, 10), 100), (20, 10));
        assert_eq!(fit((10_000, 1), 100), (100, 1));
    }
}
