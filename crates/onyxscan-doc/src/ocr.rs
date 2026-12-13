//! Text recognition: the words on a page and where they stand.
//!
//! Used for the PDF's invisible text layer ([`read_text`]) and, words only, for finding which way
//! up a page is ([`crate::orient`]). Windows uses its built-in OCR (the user's profile
//! languages). Other systems use the `tesseract` program if it is installed; without it there is
//! no text recognition and callers carry on without text.

use image::{GrayImage, imageops};

/// Why a page could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OcrError {
    /// The JPEG could not be read.
    #[error("Bild nicht lesbar: {0}")]
    Decode(String),
    /// The text recognition failed.
    #[error("Texterkennung fehlgeschlagen: {0}")]
    Ocr(String),
}

/// A recognised word and its box, in pixels from the top left corner of the page as shown.
#[derive(Debug, Clone, PartialEq)]
pub struct TextWord {
    /// The word as read (no spaces).
    pub text: String,
    /// Left edge.
    pub left: f32,
    /// Top edge.
    pub top: f32,
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
}

/// One line of text, its words from left to right.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextLine {
    /// The words.
    pub words: Vec<TextWord>,
}

/// The text of a page as it is shown: the JPEG turned clockwise by `rotate` (0, 90, 180, 270;
/// other values count as 0), so that the text stands upright for the recognition. The boxes are
/// in pixels of that turned page. `None` when this system has no text recognition.
pub fn read_text(jpeg: &[u8], rotate: u16) -> Result<Option<Vec<TextLine>>, OcrError> {
    let img = decode(jpeg)?;
    backend::lines(&turned(&img, rotate))
}

/// The JPEG as grey image.
pub(crate) fn decode(jpeg: &[u8]) -> Result<GrayImage, OcrError> {
    Ok(
        image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
            .map_err(|e| OcrError::Decode(e.to_string()))?
            .to_luma8(),
    )
}

/// `img` turned clockwise by `turn` degrees.
pub(crate) fn turned(img: &GrayImage, turn: u16) -> GrayImage {
    match turn {
        90 => imageops::rotate90(img),
        180 => imageops::rotate180(img),
        270 => imageops::rotate270(img),
        _ => img.clone(),
    }
}

/// `img` scaled down so that its longer side is at most `max_side`.
pub(crate) fn shrink(img: GrayImage, max_side: u32) -> GrayImage {
    let (w, h) = img.dimensions();
    let long = w.max(h);
    if long <= max_side {
        return img;
    }
    let (nw, nh) = (w * max_side / long, h * max_side / long);
    imageops::resize(&img, nw.max(1), nh.max(1), imageops::FilterType::Triangle)
}

/// A word box drawn upright although the text runs sideways or is a smudge: taller than wide
/// for two or more characters. Such boxes would give a huge, squeezed text layer.
fn implausible(text: &str, width: f32, height: f32) -> bool {
    !(width > 0.0 && height > 0.0 && width.is_finite() && height.is_finite())
        || (text.chars().count() >= 2 && height > width)
}

#[cfg(windows)]
pub(crate) mod backend {
    //! Windows' built-in OCR (`Windows.Media.Ocr`).

    use image::GrayImage;
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::{OcrEngine, OcrResult};
    use windows::Security::Cryptography::CryptographicBuffer;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

    use super::{OcrError, TextLine, TextWord};

    /// Windows OCR has no orientation detection of its own: always the four readings.
    pub fn orientation(_img: &GrayImage) -> Result<Option<u16>, OcrError> {
        Ok(None)
    }

    /// The words in each view, one view after the other; `None` if no OCR language is installed.
    pub fn words_in(views: &[GrayImage]) -> Result<Option<Vec<Vec<String>>>, OcrError> {
        let Some(engine) = engine() else {
            return Ok(None);
        };
        let mut out = Vec::with_capacity(views.len());
        for view in views {
            let result = recognize(&engine, view)?;
            let mut words = Vec::new();
            for line in result.Lines().map_err(err)? {
                for word in line.Words().map_err(err)? {
                    words.push(word.Text().map_err(err)?.to_string());
                }
            }
            out.push(words);
        }
        Ok(Some(out))
    }

    /// The lines in `img` with their word boxes; `None` if no OCR language is installed.
    pub fn lines(img: &GrayImage) -> Result<Option<Vec<TextLine>>, OcrError> {
        let Some(engine) = engine() else {
            return Ok(None);
        };
        // Larger images are refused; scale down and the boxes back up.
        let max = OcrEngine::MaxImageDimension().unwrap_or(4096);
        let long = img.width().max(img.height());
        let (result, scale) = if long > max {
            let small = super::shrink(img.clone(), max);
            (
                recognize(&engine, &small)?,
                long as f32 / small.width().max(small.height()) as f32,
            )
        } else {
            (recognize(&engine, img)?, 1.0)
        };
        let mut out = Vec::new();
        for line in result.Lines().map_err(err)? {
            let mut words = Vec::new();
            for word in line.Words().map_err(err)? {
                let text = word.Text().map_err(err)?.to_string();
                let r = word.BoundingRect().map_err(err)?;
                if text.trim().is_empty() || super::implausible(&text, r.Width, r.Height) {
                    continue;
                }
                words.push(TextWord {
                    text,
                    left: r.X * scale,
                    top: r.Y * scale,
                    width: r.Width * scale,
                    height: r.Height * scale,
                });
            }
            if !words.is_empty() {
                out.push(TextLine { words });
            }
        }
        Ok(Some(out))
    }

    fn err(e: windows::core::Error) -> OcrError {
        OcrError::Ocr(e.message().to_string())
    }

    /// An engine for the user's profile languages; `None` if no OCR language is installed.
    fn engine() -> Option<OcrEngine> {
        // WinRT needs COM on this thread; a second call on the same thread is harmless.
        // SAFETY: plain COM initialisation, no pointers handed over.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        OcrEngine::TryCreateFromUserProfileLanguages().ok()
    }

    fn recognize(engine: &OcrEngine, img: &GrayImage) -> Result<OcrResult, OcrError> {
        let (w, h) = img.dimensions();
        let mut bgra = Vec::with_capacity(img.len() * 4);
        for p in img.pixels() {
            bgra.extend_from_slice(&[p[0], p[0], p[0], 255]);
        }
        let buffer = CryptographicBuffer::CreateFromByteArray(&bgra).map_err(err)?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
            &buffer,
            BitmapPixelFormat::Bgra8,
            w as i32,
            h as i32,
        )
        .map_err(err)?;
        engine
            .RecognizeAsync(&bitmap)
            .map_err(err)?
            .join()
            .map_err(err)
    }
}

#[cfg(not(windows))]
pub(crate) mod backend {
    //! Tesseract, called as a program: no library to link, and a missing Tesseract only means
    //! that pages are not turned and PDFs get no text layer.

    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::sync::OnceLock;

    use image::GrayImage;

    use super::{OcrError, TextLine, TextWord};

    /// Tesseract's own orientation detection is trusted from this confidence on (its own scale;
    /// measured: cards 3.7–6, letters 9–25; small print shrunk too far came out wrong at up to
    /// 4.4, hence `OSD_MAX_SIDE`).
    const MIN_ORIENT_CONF: f32 = 3.0;
    /// Longest side handed to the orientation detection: A4 at 300 dpi.
    const OSD_MAX_SIDE: u32 = 3600;
    /// For the orientation, words read with less confidence (0–100) are left out: text read
    /// upside down comes out as letters, but with low confidence.
    const MIN_WORD_CONF: f32 = 60.0;
    /// For the text layer only clear misreadings are left out: a doubtful word still helps
    /// searching, and it cannot be seen.
    const MIN_TEXT_CONF: f32 = 30.0;

    /// What the installed Tesseract can do.
    struct Tesseract {
        /// Languages for reading words (`deu+eng`), `None` if none is installed.
        langs: Option<String>,
        /// Orientation data (`osd`) is installed.
        osd: bool,
    }

    /// The installed Tesseract, asked once per run; `None` if it is not installed.
    fn tesseract() -> Option<&'static Tesseract> {
        static TESSERACT: OnceLock<Option<Tesseract>> = OnceLock::new();
        TESSERACT
            .get_or_init(|| {
                let out = command()
                    .arg("--list-langs")
                    .stdin(Stdio::null())
                    .output()
                    .ok()?;
                if !out.status.success() {
                    return None;
                }
                // The list follows a heading line; old versions wrote it to stderr.
                let text = format!(
                    "{}\n{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                );
                Some(from_list(&text))
            })
            .as_ref()
    }

    /// German and English if installed, otherwise the first installed language.
    fn from_list(list: &str) -> Tesseract {
        let installed: Vec<&str> = list
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.contains(char::is_whitespace))
            .collect();
        let wanted: Vec<&str> = ["deu", "eng"]
            .into_iter()
            .filter(|l| installed.contains(l))
            .collect();
        let langs = if wanted.is_empty() {
            installed
                .iter()
                .find(|l| **l != "osd" && !l.contains('/'))
                .map(|l| l.to_string())
        } else {
            Some(wanted.join("+"))
        };
        Tesseract {
            langs,
            osd: installed.contains(&"osd"),
        }
    }

    /// The `tesseract` command. One thread per run: with OpenMP's default Tesseract is several
    /// times slower on small machines. Started from an AppImage, the bundled libraries are left
    /// out of the library path, so the system's Tesseract loads its own.
    fn command() -> Command {
        let mut cmd = Command::new("tesseract");
        cmd.env("OMP_THREAD_LIMIT", "1");
        if let (Some(appdir), Some(paths)) = (
            std::env::var_os("APPDIR"),
            std::env::var_os("LD_LIBRARY_PATH"),
        ) {
            let own: Vec<_> = std::env::split_paths(&paths)
                .filter(|p| !p.starts_with(&appdir))
                .collect();
            match std::env::join_paths(own) {
                Ok(p) if !p.is_empty() => cmd.env("LD_LIBRARY_PATH", p),
                _ => cmd.env_remove("LD_LIBRARY_PATH"),
            };
        }
        cmd
    }

    /// Runs Tesseract on `img` (handed over as PGM on stdin) and returns what it printed;
    /// `None` if it ended with an error.
    fn run(img: &GrayImage, args: &[&str]) -> Result<Option<String>, OcrError> {
        let (w, h) = img.dimensions();
        let mut pgm = format!("P5\n{w} {h}\n255\n").into_bytes();
        pgm.extend_from_slice(img.as_raw());
        let mut child = command()
            .args(["-", "stdout"])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| OcrError::Ocr(e.to_string()))?;
        let mut stdin = child.stdin.take().expect("stdin is piped");
        let out = std::thread::scope(|s| {
            // Tesseract may stop reading early (bad image): the write error then does not matter.
            s.spawn(move || stdin.write_all(&pgm));
            child.wait_with_output()
        })
        .map_err(|e| OcrError::Ocr(e.to_string()))?;
        Ok(out
            .status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned()))
    }

    /// The clockwise turn Tesseract's orientation detection asks for, if it is sure.
    pub fn orientation(img: &GrayImage) -> Result<Option<u16>, OcrError> {
        if !tesseract().is_some_and(|t| t.osd) {
            return Ok(None);
        }
        let smaller;
        let img = if img.width().max(img.height()) > OSD_MAX_SIDE {
            smaller = super::shrink(img.clone(), OSD_MAX_SIDE);
            &smaller
        } else {
            img
        };
        // Fails ("Too few characters") on pages with little or no text.
        let Some(out) = run(img, &["--psm", "0"])? else {
            return Ok(None);
        };
        Ok(parse_osd(&out))
    }

    fn parse_osd(out: &str) -> Option<u16> {
        let field = |name: &str| {
            out.lines()
                .find_map(|l| l.strip_prefix(name))
                .and_then(|v| v.trim().parse::<f32>().ok())
        };
        let turn = field("Rotate:")?;
        let conf = field("Orientation confidence:")?;
        let turn = turn as u16;
        (conf >= MIN_ORIENT_CONF && matches!(turn, 0 | 90 | 180 | 270)).then_some(turn)
    }

    /// The words in each view, read side by side (one Tesseract per processor core); `None` if
    /// Tesseract or a language for it is not installed.
    pub fn words_in(views: &[GrayImage]) -> Result<Option<Vec<Vec<String>>>, OcrError> {
        let Some(langs) = tesseract().and_then(|t| t.langs.as_deref()) else {
            return Ok(None);
        };
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let mut out = Vec::with_capacity(views.len());
        for batch in views.chunks(cores) {
            let read: Vec<Result<Vec<String>, OcrError>> = std::thread::scope(|s| {
                let jobs: Vec<_> = batch
                    .iter()
                    .map(|view| s.spawn(move || words(view, langs)))
                    .collect();
                jobs.into_iter()
                    .map(|job| {
                        job.join()
                            .unwrap_or_else(|_| Err(OcrError::Ocr("Absturz beim Lesen".into())))
                    })
                    .collect()
            });
            for words in read {
                out.push(words?);
            }
        }
        Ok(Some(out))
    }

    /// The words Tesseract reads in `img` as one block of lines.
    fn words(img: &GrayImage, langs: &str) -> Result<Vec<String>, OcrError> {
        // `--psm 6`: the automatic layout would also read sideways text by turning it.
        let out = run(img, &["-l", langs, "--psm", "6", "tsv"])?
            .ok_or_else(|| OcrError::Ocr("Tesseract hat abgebrochen".into()))?;
        Ok(parse_tsv(&out, MIN_WORD_CONF)
            .into_iter()
            .flat_map(|l| l.words)
            .map(|w| w.text)
            .collect())
    }

    /// The lines in `img` with their word boxes (automatic layout: columns and blocks are kept
    /// apart); `None` if Tesseract or a language for it is not installed.
    pub fn lines(img: &GrayImage) -> Result<Option<Vec<TextLine>>, OcrError> {
        let Some(langs) = tesseract().and_then(|t| t.langs.as_deref()) else {
            return Ok(None);
        };
        let out = run(img, &["-l", langs, "--psm", "3", "tsv"])?
            .ok_or_else(|| OcrError::Ocr("Tesseract hat abgebrochen".into()))?;
        Ok(Some(text_lines(&out)))
    }

    /// The lines for the text layer: doubtful words and sideways boxes left out.
    fn text_lines(out: &str) -> Vec<TextLine> {
        let mut lines = parse_tsv(out, MIN_TEXT_CONF);
        for line in &mut lines {
            line.words
                .retain(|w| !super::implausible(&w.text, w.width, w.height));
        }
        lines.retain(|l| !l.words.is_empty());
        lines
    }

    /// Lines from Tesseract's TSV output: level 5 rows (words) grouped by block, paragraph and
    /// line; words read with less than `min_conf` left out.
    fn parse_tsv(out: &str, min_conf: f32) -> Vec<TextLine> {
        let mut lines: Vec<TextLine> = Vec::new();
        let mut current: Option<(&str, &str, &str)> = None;
        for l in out.lines() {
            let f: Vec<&str> = l.split('\t').collect();
            if f.len() < 12 || f[0] != "5" {
                continue;
            }
            let num = |i: usize| f[i].trim().parse::<f32>().ok();
            let (Some(left), Some(top), Some(width), Some(height), Some(conf)) =
                (num(6), num(7), num(8), num(9), num(10))
            else {
                continue;
            };
            let text = f[11].trim();
            if conf < min_conf || text.is_empty() {
                continue;
            }
            let key = (f[2], f[3], f[4]);
            if current != Some(key) || lines.is_empty() {
                lines.push(TextLine::default());
                current = Some(key);
            }
            if let Some(line) = lines.last_mut() {
                line.words.push(TextWord {
                    text: text.to_owned(),
                    left,
                    top,
                    width,
                    height,
                });
            }
        }
        lines
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn languages_german_and_english_first() {
            let list = "List of available languages in \"/usr/share/tessdata/\" (4):\n\
                        deu\neng\nfra\nosd\n";
            let t = from_list(list);
            assert_eq!(t.langs.as_deref(), Some("deu+eng"));
            assert!(t.osd);
            let t = from_list("List of available languages (2):\nfra\nosd\n");
            assert_eq!(t.langs.as_deref(), Some("fra"));
            let t = from_list("List of available languages (1):\nosd\n");
            assert_eq!(t.langs, None);
            assert!(t.osd);
            let t = from_list("List of available languages (1):\neng\n");
            assert_eq!(t.langs.as_deref(), Some("eng"));
            assert!(!t.osd);
        }

        #[test]
        fn orientation_only_when_sure() {
            let sure = "Page number: 0\nOrientation in degrees: 90\nRotate: 270\n\
                        Orientation confidence: 4.80\nScript: Latin\nScript confidence: 2.1\n";
            assert_eq!(parse_osd(sure), Some(270));
            let unsure = sure.replace("4.80", "0.9");
            assert_eq!(parse_osd(&unsure), None);
            assert_eq!(parse_osd(""), None);
        }

        const TSV: &str = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
                   1\t1\t0\t0\t0\t0\t0\t0\t1004\t650\t-1\t\n\
                   5\t1\t1\t1\t1\t1\t61\t66\t207\t52\t96.5\tBeispiel\n\
                   5\t1\t1\t1\t1\t2\t290\t66\t170\t52\t45.2\tFirma\n\
                   5\t1\t1\t1\t1\t3\t470\t66\t170\t52\t15.2\tjaidsieg\n\
                   5\t1\t1\t1\t1\t4\t290\t66\t170\t52\t95\t \n\
                   5\t1\t1\t1\t2\t1\t61\t140\t120\t40\t91\tStraße\n\
                   5\t1\t2\t1\t1\t1\t700\t66\t20\t300\t91\tSeitlich\n";

        #[test]
        fn uncertain_words_are_dropped_for_orientation() {
            let words: Vec<String> = parse_tsv(TSV, MIN_WORD_CONF)
                .into_iter()
                .flat_map(|l| l.words)
                .map(|w| w.text)
                .collect();
            // the sideways box stays: only the text layer leaves such boxes out
            assert_eq!(words, ["Beispiel", "Straße", "Seitlich"]);
        }

        #[test]
        fn text_layer_keeps_lines_and_boxes() {
            let lines = text_lines(TSV);
            assert_eq!(lines.len(), 2, "{lines:?}");
            let texts: Vec<&str> = lines[0].words.iter().map(|w| w.text.as_str()).collect();
            assert_eq!(texts, ["Beispiel", "Firma"]);
            let w = &lines[1].words[0];
            assert_eq!(
                (w.text.as_str(), w.left, w.top, w.width, w.height),
                ("Straße", 61.0, 140.0, 120.0, 40.0)
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sideways_or_empty_boxes_are_implausible() {
        assert!(!implausible("Wort", 100.0, 30.0));
        assert!(!implausible("I", 8.0, 30.0));
        assert!(implausible("Wort", 30.0, 100.0));
        assert!(implausible("Wort", 0.0, 30.0));
        assert!(implausible("Wort", f32::NAN, 30.0));
    }
}
