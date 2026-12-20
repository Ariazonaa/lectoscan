//! Text recognition: the words on a page and where they stand.
//!
//! Used for the PDF's invisible text layer ([`read_text`]), for the file name from the first page
//! ([`crate::fields`]) and for finding which way up a page is ([`crate::orient`]). Windows uses
//! its built-in OCR, other systems the `tesseract` program if it is installed; without it there
//! is no text recognition and callers carry on without text. The languages are automatic
//! (Windows: the user's profile languages; Tesseract: German and English) or chosen in the
//! settings (see [`set_languages`]).

use std::sync::RwLock;

use image::{GrayImage, imageops};

/// The languages chosen in the settings (see [`set_languages`]); empty: automatic.
static LANGUAGES: RwLock<Vec<String>> = RwLock::new(Vec::new());

/// Reads text in `langs` from now on, the first one the main language: Windows language tags
/// (`de-DE`) or Tesseract codes (`deu`), as [`installed_languages`] lists them. Empty:
/// automatic (Windows: the user's profile languages; Tesseract: German and English if
/// installed, else the first installed language). Languages that are not installed are
/// skipped; when none is left, the choice is automatic.
pub fn set_languages(langs: &[String]) {
    let mut now = LANGUAGES.write().unwrap_or_else(|p| p.into_inner());
    if now.as_slice() != langs {
        *now = langs.to_vec();
        drop(now);
        // a language just chosen may have been installed since the last look
        backend::forget();
    }
}

thread_local! {
    /// Languages for the readings on this thread only (see [`with_languages`]).
    static THREAD_LANGUAGES: std::cell::RefCell<Option<Vec<String>>> =
        const { std::cell::RefCell::new(None) };
}

/// The languages chosen with [`set_languages`], or those [`with_languages`] set for this
/// thread; empty: automatic.
pub fn languages() -> Vec<String> {
    if let Some(langs) = THREAD_LANGUAGES.with(|l| l.borrow().clone()) {
        return langs;
    }
    LANGUAGES.read().unwrap_or_else(|p| p.into_inner()).clone()
}

/// Runs `f` with the readings on this thread in `langs` (as [`set_languages`] takes them) in
/// place of the languages chosen in the settings: one document read in another language. `None`
/// or an empty list changes nothing. Threads started inside `f` read as the settings say.
pub fn with_languages<R>(langs: Option<&[String]>, f: impl FnOnce() -> R) -> R {
    let Some(langs) = langs.filter(|l| !l.is_empty()) else {
        return f();
    };
    /// Puts the thread's languages back also when `f` panics.
    struct Restore(Option<Vec<String>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0.take();
            THREAD_LANGUAGES.with(|l| *l.borrow_mut() = before);
        }
    }
    let before = THREAD_LANGUAGES.with(|l| l.borrow_mut().replace(langs.to_vec()));
    let _restore = Restore(before);
    f()
}

/// A language the system's text recognition can read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrLanguage {
    /// Windows language tag (`de-DE`) or Tesseract code (`deu`), as [`set_languages`] takes it.
    pub tag: String,
    /// Its name in the system's display language (Tesseract: the code).
    pub name: String,
}

/// What reads the text on this system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcrSystem {
    /// Windows' built-in OCR.
    Windows,
    /// The `tesseract` program.
    Tesseract,
    /// Nothing: Tesseract is not installed.
    Missing,
}

/// What reads the text here, and the languages it can read (asked anew each time: a language
/// may have been installed meanwhile).
pub fn installed_languages() -> (OcrSystem, Vec<OcrLanguage>) {
    backend::installed()
}

/// Whether text can be read now: Windows has a recogniser for the chosen languages (or the
/// profile's), or Tesseract is installed with a language for them. A missing Tesseract is looked
/// for again after [`MISSING_RECHECK`], so installing it takes effect without a restart.
pub fn available() -> bool {
    backend::available()
}

/// How long a missing Tesseract (or one without a language) counts as missing before it is
/// looked for again: one `tesseract --list-langs` run at most this often while it is missing.
pub const MISSING_RECHECK: std::time::Duration = std::time::Duration::from_secs(30);

/// Whether a look for Tesseract taken `age` ago is to be taken again: one that can read is kept
/// (until the languages change), a missing one is looked for again after [`MISSING_RECHECK`].
#[cfg_attr(windows, allow(dead_code))]
fn look_again(usable: bool, age: std::time::Duration) -> bool {
    !usable && age >= MISSING_RECHECK
}

/// The chosen languages (`chosen`) that are in `installed`, in the chosen order, each as the
/// installed one spells it: the same tag (case does not matter), else the same language in
/// another region (`de-AT` for a chosen `de-DE`). Each installed language at most once.
fn chosen_installed(chosen: &[String], installed: &[String]) -> Vec<String> {
    let primary = |tag: &str| tag.split('-').next().unwrap_or(tag).to_ascii_lowercase();
    let mut out: Vec<String> = Vec::new();
    for c in chosen {
        let hit = installed
            .iter()
            .find(|i| i.eq_ignore_ascii_case(c))
            .or_else(|| installed.iter().find(|i| primary(i) == primary(c)));
        if let Some(i) = hit
            && !out.contains(i)
        {
            out.push(i.clone());
        }
    }
    out
}

/// Whether `tag` can be a language setting: 1 to 32 letters, digits, `-`, `_` or `/`
/// (`de-DE`, `chi_sim`, `script/Latin`), not starting with `-`.
pub fn valid_language_tag(tag: &str) -> bool {
    (1..=32).contains(&tag.len())
        && !tag.starts_with('-')
        && tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '/'))
}

/// How a reading came out: the characters in words that look like words (two or more letters
/// or digits, punctuation only at their ends), and all characters. A recogniser for the wrong
/// language or script reads fewer such words.
#[cfg_attr(not(windows), allow(dead_code))]
fn score(lines: &[TextLine]) -> (usize, usize) {
    let mut good = 0;
    let mut all = 0;
    for w in lines.iter().flat_map(|l| &l.words) {
        let n = w.text.chars().count();
        all += n;
        let core = w.text.trim_matches(|c: char| !c.is_alphanumeric());
        let plain = core
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '.' | ',' | '/'));
        if core.chars().count() >= 2 && plain {
            good += n;
        }
    }
    (good, all)
}

/// A reading good enough that no other language is tried: nine of ten characters in plain
/// words, or no text at all (a blank page reads blank in every language).
#[cfg_attr(not(windows), allow(dead_code))]
fn good_enough((good, all): (usize, usize)) -> bool {
    all == 0 || good * 10 >= all * 9
}

/// Why a page could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OcrError {
    /// The JPEG could not be read.
    #[error("image unreadable: {0}")]
    Decode(String),
    /// The text recognition failed.
    #[error("text recognition failed: {0}")]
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
/// other values count as 0), so that the text stands upright for the recognition. `dpi` is the
/// page's resolution (0: unknown); Tesseract sizes its search by it. The boxes are in pixels of
/// that turned page. `None` when this system has no text recognition.
pub fn read_text(jpeg: &[u8], rotate: u16, dpi: u16) -> Result<Option<Vec<TextLine>>, OcrError> {
    let img = decode(jpeg)?;
    backend::lines(&turned(&img, rotate), dpi)
}

/// Like [`read_text`] on the page scaled down to at most `max_side` pixels on its longer side:
/// quicker, and enough for print of normal size. The boxes are in pixels of that smaller page.
pub fn read_text_scaled(
    jpeg: &[u8],
    rotate: u16,
    dpi: u16,
    max_side: u32,
) -> Result<Option<Vec<TextLine>>, OcrError> {
    lines_scaled(decode(jpeg)?, rotate, dpi, max_side)
}

/// The lines of `img` turned by `rotate`, read at most `max_side` pixels large.
pub(crate) fn lines_scaled(
    img: GrayImage,
    rotate: u16,
    dpi: u16,
    max_side: u32,
) -> Result<Option<Vec<TextLine>>, OcrError> {
    let long = img.width().max(img.height());
    let small = shrink(img, max_side);
    backend::lines(&turned(&small, rotate), scaled_dpi(dpi, long, max_side))
}

/// The resolution of a page of `dpi` scaled from `from` to `to` pixels on its longer side
/// (0 stays 0: unknown).
pub(crate) fn scaled_dpi(dpi: u16, from: u32, to: u32) -> u16 {
    if from == 0 || to >= from {
        return dpi;
    }
    u16::try_from(u64::from(dpi) * u64::from(to) / u64::from(from)).unwrap_or(dpi)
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

/// A language the user works in for which the system has no text recognition installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingLanguage {
    /// Language tag, such as `de-DE`.
    pub tag: String,
    /// The language's name in the system's display language.
    pub name: String,
}

/// The languages wanted for which no text recognition is installed: the chosen ones (see
/// [`set_languages`]), or automatically the user's languages (on Windows: the profile
/// languages, which its OCR reads in; other systems: none). Empty when all are there.
pub fn missing_languages() -> Vec<MissingLanguage> {
    let chosen = languages();
    if chosen.is_empty() {
        return backend::missing_languages();
    }
    let installed: Vec<String> = installed_languages().1.into_iter().map(|l| l.tag).collect();
    chosen
        .iter()
        .filter(|c| chosen_installed(std::slice::from_ref(*c), &installed).is_empty())
        .map(|c| MissingLanguage {
            tag: c.clone(),
            name: backend::display_name(c),
        })
        .collect()
}

/// The tags in `wanted` that none of `installed` covers; a recogniser counts for every region of
/// its language (`de-DE` also reads `de-AT`).
#[cfg_attr(not(windows), allow(dead_code))]
fn not_covered<'a>(wanted: &'a [String], installed: &[String]) -> Vec<&'a str> {
    let primary = |tag: &str| tag.split('-').next().unwrap_or(tag).to_ascii_lowercase();
    wanted
        .iter()
        .filter(|w| !installed.iter().any(|i| primary(i) == primary(w)))
        .map(String::as_str)
        .collect()
}

#[cfg(windows)]
pub(crate) mod backend {
    //! Windows' built-in OCR (`Windows.Media.Ocr`).

    use image::GrayImage;
    use windows::Globalization::Language;
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::{OcrEngine, OcrResult};
    use windows::Security::Cryptography::CryptographicBuffer;
    use windows::System::UserProfile::GlobalizationPreferences;
    use windows::core::HSTRING;

    use super::{MissingLanguage, OcrError, OcrLanguage, OcrSystem, TextLine, TextWord};

    /// The profile languages without an installed OCR recogniser.
    pub fn missing_languages() -> Vec<MissingLanguage> {
        init_com();
        let Ok(wanted) = GlobalizationPreferences::Languages() else {
            return Vec::new();
        };
        let wanted: Vec<String> = wanted.into_iter().map(|t| t.to_string()).collect();
        super::not_covered(&wanted, &installed_tags())
            .into_iter()
            .map(|tag| MissingLanguage {
                tag: tag.to_owned(),
                name: display_name(tag),
            })
            .collect()
    }

    /// The name of the language `tag` in the system's display language (the tag if unknown).
    pub fn display_name(tag: &str) -> String {
        init_com();
        Language::CreateLanguage(&HSTRING::from(tag))
            .and_then(|l| l.DisplayName())
            .map_or_else(|_| tag.to_owned(), |n| n.to_string())
    }

    /// The tags of the installed OCR languages.
    fn installed_tags() -> Vec<String> {
        init_com();
        OcrEngine::AvailableRecognizerLanguages()
            .map(|list| {
                list.into_iter()
                    .filter_map(|l| l.LanguageTag().ok())
                    .map(|t| t.to_string())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The installed OCR languages with their names.
    pub fn installed() -> (OcrSystem, Vec<OcrLanguage>) {
        init_com();
        let list = OcrEngine::AvailableRecognizerLanguages()
            .map(|list| {
                list.into_iter()
                    .filter_map(|l| {
                        let tag = l.LanguageTag().ok()?.to_string();
                        let name = l
                            .DisplayName()
                            .map_or_else(|_| tag.clone(), |n| n.to_string());
                        Some(OcrLanguage { tag, name })
                    })
                    .collect()
            })
            .unwrap_or_default();
        (OcrSystem::Windows, list)
    }

    /// Nothing is kept between readings on Windows.
    pub fn forget() {}

    /// A recogniser for the chosen languages (or the profile's) is installed.
    pub fn available() -> bool {
        !engines().is_empty()
    }

    /// WinRT needs COM on this thread (see [`crate::com::init`]).
    fn init_com() {
        crate::com::init();
    }

    /// Windows OCR has no orientation detection of its own: always the four readings.
    pub fn orientation(_img: &GrayImage, _dpi: u16) -> Result<Option<u16>, OcrError> {
        Ok(None)
    }

    /// The lines in each view with every word and its box, one view after the other; `None` if
    /// no OCR language is installed. Windows OCR takes no resolution.
    pub fn words_in(
        views: &[GrayImage],
        _dpi: u16,
    ) -> Result<Option<Vec<Vec<TextLine>>>, OcrError> {
        // the main language only: four readings per page are enough work
        let Some(engine) = engines().into_iter().next() else {
            return Ok(None);
        };
        let mut out = Vec::with_capacity(views.len());
        for view in views {
            let result = recognize(&engine, view)?;
            let mut lines = Vec::new();
            for line in result.Lines().map_err(err)? {
                let mut words = Vec::new();
                for word in line.Words().map_err(err)? {
                    let r = word.BoundingRect().map_err(err)?;
                    words.push(TextWord {
                        text: word.Text().map_err(err)?.to_string(),
                        left: r.X,
                        top: r.Y,
                        width: r.Width,
                        height: r.Height,
                    });
                }
                lines.push(TextLine { words });
            }
            out.push(lines);
        }
        Ok(Some(out))
    }

    /// The lines in `img` with their word boxes; `None` if no OCR language is installed. With
    /// several chosen languages the main one reads first; only when its reading is not clearly
    /// good (see [`super::good_enough`]) do the others read too, and the best reading wins.
    pub fn lines(img: &GrayImage, _dpi: u16) -> Result<Option<Vec<TextLine>>, OcrError> {
        let engines = engines();
        if engines.is_empty() {
            return Ok(None);
        }
        // Larger images are refused; scale down and the boxes back up.
        let max = OcrEngine::MaxImageDimension().unwrap_or(4096);
        let long = img.width().max(img.height());
        let smaller;
        let (img, scale) = if long > max {
            smaller = super::shrink(img.clone(), max);
            (
                &smaller,
                long as f32 / smaller.width().max(smaller.height()) as f32,
            )
        } else {
            (img, 1.0)
        };
        let mut best: Option<(usize, Vec<TextLine>)> = None;
        for engine in &engines {
            let read = read_lines(&recognize(engine, img)?, scale)?;
            let score = super::score(&read);
            let done = engines.len() == 1 || super::good_enough(score);
            if best.as_ref().is_none_or(|(good, _)| score.0 > *good) {
                best = Some((score.0, read));
            }
            if done {
                break;
            }
        }
        Ok(best.map(|(_, lines)| lines))
    }

    /// The lines of an OCR result with their word boxes scaled by `scale`; empty words and
    /// implausible boxes left out.
    fn read_lines(result: &OcrResult, scale: f32) -> Result<Vec<TextLine>, OcrError> {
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
        Ok(out)
    }

    fn err(e: windows::core::Error) -> OcrError {
        OcrError::Ocr(e.message().to_string())
    }

    /// One engine per chosen language that is installed, the main language first; without a
    /// choice (or none of it installed) one for the user's profile languages. Empty if no OCR
    /// language is installed.
    fn engines() -> Vec<OcrEngine> {
        init_com();
        let chosen = super::languages();
        if !chosen.is_empty() {
            let list: Vec<OcrEngine> = super::chosen_installed(&chosen, &installed_tags())
                .iter()
                .filter_map(|tag| {
                    let lang = Language::CreateLanguage(&HSTRING::from(tag.as_str())).ok()?;
                    OcrEngine::TryCreateFromLanguage(&lang).ok()
                })
                .collect();
            if !list.is_empty() {
                return list;
            }
        }
        OcrEngine::TryCreateFromUserProfileLanguages()
            .ok()
            .into_iter()
            .collect()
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

    use std::io::{Read, Write};
    use std::process::{Child, Command, ExitStatus, Stdio};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use image::GrayImage;

    use super::{MissingLanguage, OcrError, OcrLanguage, OcrSystem, TextLine, TextWord};

    /// Tesseract's languages are not checked against the user's: always empty.
    pub fn missing_languages() -> Vec<MissingLanguage> {
        Vec::new()
    }

    /// Longest a single Tesseract run may take (as OCRmyPDF's page timeout); then it is ended
    /// and the page goes without text (or without turn).
    const RUN_LIMIT: Duration = Duration::from_secs(180);
    /// Resolutions Tesseract takes as credible (its own limits); others are not passed on.
    const DPI_RANGE: std::ops::RangeInclusive<u16> = 70..=2400;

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
    #[derive(Debug)]
    struct Tesseract {
        /// Languages for reading words, as `--list-langs` gives them (without `osd`).
        installed: Vec<String>,
        /// Orientation data (`osd`) is installed.
        osd: bool,
    }

    impl Tesseract {
        /// The languages for `-l`: the `chosen` ones that are installed, joined by `+` in the
        /// chosen order; without such a choice German and English if installed, otherwise the
        /// first installed language (no script model). `None` if no language is installed.
        fn langs(&self, chosen: &[String]) -> Option<String> {
            let picked = super::chosen_installed(chosen, &self.installed);
            if !picked.is_empty() {
                return Some(picked.join("+"));
            }
            let wanted: Vec<&str> = ["deu", "eng"]
                .into_iter()
                .filter(|l| self.installed.iter().any(|i| i == l))
                .collect();
            if wanted.is_empty() {
                self.installed.iter().find(|l| !l.contains('/')).cloned()
            } else {
                Some(wanted.join("+"))
            }
        }
    }

    /// The installed Tesseract as last asked and when; `None` inside: not installed. Asked
    /// again after [`forget`], and while it cannot read after [`super::MISSING_RECHECK`].
    static TESSERACT: Mutex<Option<(Instant, Option<Arc<Tesseract>>)>> = Mutex::new(None);

    /// The installed Tesseract, asked once (until [`forget`]; while it is missing or has no
    /// language, again every [`super::MISSING_RECHECK`]); `None` if it is not installed.
    fn tesseract() -> Option<Arc<Tesseract>> {
        let mut cached = TESSERACT.lock().unwrap_or_else(|p| p.into_inner());
        let stale = cached.as_ref().is_none_or(|(at, t)| {
            let usable = t.as_ref().is_some_and(|t| !t.installed.is_empty());
            super::look_again(usable, at.elapsed())
        });
        if stale {
            *cached = Some((Instant::now(), probe().map(Arc::new)));
        }
        cached.as_ref().and_then(|(_, t)| t.clone())
    }

    /// Tesseract is installed with a language to read in.
    pub fn available() -> bool {
        langs().is_some()
    }

    /// Asks Tesseract again next time (a language may have been installed).
    pub fn forget() {
        *TESSERACT.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }

    /// Runs `tesseract --list-langs`; `None` if it is not installed.
    fn probe() -> Option<Tesseract> {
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
    }

    /// The installed languages from `--list-langs` output (the heading line has spaces, the
    /// codes have none).
    fn from_list(list: &str) -> Tesseract {
        let mut installed: Vec<String> = Vec::new();
        let mut osd = false;
        for l in list.lines().map(str::trim) {
            if l.is_empty() || l.contains(char::is_whitespace) {
                continue;
            }
            if l == "osd" {
                osd = true;
            } else if !installed.iter().any(|i| i == l) {
                installed.push(l.to_owned());
            }
        }
        Tesseract { installed, osd }
    }

    /// Tesseract and its installed languages (asked anew), named by their codes.
    pub fn installed() -> (OcrSystem, Vec<OcrLanguage>) {
        forget();
        match tesseract() {
            None => (OcrSystem::Missing, Vec::new()),
            Some(t) => (
                OcrSystem::Tesseract,
                t.installed
                    .iter()
                    .map(|c| OcrLanguage {
                        tag: c.clone(),
                        name: c.clone(),
                    })
                    .collect(),
            ),
        }
    }

    /// Tesseract's languages are named by their codes.
    pub fn display_name(tag: &str) -> String {
        tag.to_owned()
    }

    /// The languages to read in now; `None` if Tesseract or a language for it is missing.
    fn langs() -> Option<String> {
        tesseract().and_then(|t| t.langs(&super::languages()))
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

    /// `--dpi <dpi>` for a resolution Tesseract takes, else nothing (it then guesses).
    fn dpi_args(dpi: u16) -> Vec<String> {
        if DPI_RANGE.contains(&dpi) {
            vec!["--dpi".into(), dpi.to_string()]
        } else {
            Vec::new()
        }
    }

    /// Runs Tesseract on `img` (handed over as PGM on stdin, of resolution `dpi`) and returns
    /// what it printed; `None` if it ended with an error. A run past [`RUN_LIMIT`] is ended
    /// and is an error.
    fn run(img: &GrayImage, dpi: u16, args: &[&str]) -> Result<Option<String>, OcrError> {
        let (w, h) = img.dimensions();
        let mut pgm = format!("P5\n{w} {h}\n255\n").into_bytes();
        pgm.extend_from_slice(img.as_raw());
        let child = command()
            .args(["-", "stdout"])
            .args(dpi_args(dpi))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| OcrError::Ocr(e.to_string()))?;
        let (status, out) = finish(child, pgm, RUN_LIMIT)?;
        Ok(status
            .success()
            .then(|| String::from_utf8_lossy(&out).into_owned()))
    }

    /// Hands `input` to the child's stdin and collects its stdout until it ends; ends it (kill)
    /// once `limit` has passed, which is an error. The pipes are served by threads of their
    /// own that are not waited for after a kill: a program the child started (a wrapper
    /// script's Tesseract) may hold them open longer.
    fn finish(
        mut child: Child,
        input: Vec<u8>,
        limit: Duration,
    ) -> Result<(ExitStatus, Vec<u8>), OcrError> {
        let mut stdin = child.stdin.take().expect("stdin is piped");
        let mut stdout = child.stdout.take().expect("stdout is piped");
        // Tesseract may stop reading early (bad image, or ended): the write error then does not
        // matter.
        std::thread::spawn(move || stdin.write_all(&input));
        let reader = std::thread::spawn(move || {
            let mut out = Vec::new();
            let _ = stdout.read_to_end(&mut out);
            out
        });
        let start = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let out = reader.join().unwrap_or_default();
                    return Ok((status, out));
                }
                Ok(None) if start.elapsed() >= limit => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(OcrError::Ocr(format!(
                        "no result within {} s",
                        limit.as_secs_f32()
                    )));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(OcrError::Ocr(e.to_string()));
                }
            }
        }
    }

    /// The clockwise turn Tesseract's orientation detection asks for, if it is sure.
    pub fn orientation(img: &GrayImage, dpi: u16) -> Result<Option<u16>, OcrError> {
        if !tesseract().is_some_and(|t| t.osd) {
            return Ok(None);
        }
        let smaller;
        let long = img.width().max(img.height());
        let (img, dpi) = if long > OSD_MAX_SIDE {
            smaller = super::shrink(img.clone(), OSD_MAX_SIDE);
            (&smaller, super::scaled_dpi(dpi, long, OSD_MAX_SIDE))
        } else {
            (img, dpi)
        };
        // Fails ("Too few characters") on pages with little or no text.
        let Some(out) = run(img, dpi, &["--psm", "0"])? else {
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

    /// The lines in each view with their words and boxes, read side by side (one Tesseract per
    /// processor core); `None` if Tesseract or a language for it is not installed.
    pub fn words_in(views: &[GrayImage], dpi: u16) -> Result<Option<Vec<Vec<TextLine>>>, OcrError> {
        let Some(langs) = langs() else {
            return Ok(None);
        };
        let langs = langs.as_str();
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let mut out = Vec::with_capacity(views.len());
        for batch in views.chunks(cores) {
            let read: Vec<Result<Vec<TextLine>, OcrError>> = std::thread::scope(|s| {
                let jobs: Vec<_> = batch
                    .iter()
                    .map(|view| s.spawn(move || words(view, dpi, langs)))
                    .collect();
                jobs.into_iter()
                    .map(|job| {
                        job.join()
                            .unwrap_or_else(|_| Err(OcrError::Ocr("crashed while reading".into())))
                    })
                    .collect()
            });
            for words in read {
                out.push(words?);
            }
        }
        Ok(Some(out))
    }

    /// The lines Tesseract reads in `img` as one block of lines (columns side by side end up in
    /// one line).
    fn words(img: &GrayImage, dpi: u16, langs: &str) -> Result<Vec<TextLine>, OcrError> {
        // `--psm 6`: the automatic layout would also read sideways text by turning it.
        let out = run(img, dpi, &["-l", langs, "--psm", "6", "tsv"])?
            .ok_or_else(|| OcrError::Ocr("Tesseract stopped".into()))?;
        Ok(parse_tsv(&out, MIN_WORD_CONF))
    }

    /// The lines in `img` with their word boxes (automatic layout: columns and blocks are kept
    /// apart); `None` if Tesseract or a language for it is not installed.
    pub fn lines(img: &GrayImage, dpi: u16) -> Result<Option<Vec<TextLine>>, OcrError> {
        let Some(langs) = langs() else {
            return Ok(None);
        };
        let out = run(img, dpi, &["-l", &langs, "--psm", "3", "tsv"])?
            .ok_or_else(|| OcrError::Ocr("Tesseract stopped".into()))?;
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
            assert_eq!(t.installed, ["deu", "eng", "fra"], "osd is no language");
            assert_eq!(t.langs(&[]).as_deref(), Some("deu+eng"));
            assert!(t.osd);
            let t = from_list("List of available languages (2):\nfra\nosd\n");
            assert_eq!(t.langs(&[]).as_deref(), Some("fra"));
            let t = from_list("List of available languages (1):\nosd\n");
            assert_eq!(t.langs(&[]), None);
            assert!(t.osd);
            let t = from_list("List of available languages (1):\neng\n");
            assert_eq!(t.langs(&[]).as_deref(), Some("eng"));
            assert!(!t.osd);
            // a script model is listed, but not taken on its own
            let t = from_list("List of available languages (1):\nscript/Latin\n");
            assert_eq!(t.installed, ["script/Latin"]);
            assert_eq!(t.langs(&[]), None);
        }

        #[test]
        fn chosen_languages_are_read_in_the_chosen_order() {
            // old versions wrote the list to stderr: both streams are read, codes only once
            let t = from_list(
                "List of available languages in \"/usr/share/tesseract-ocr/5/tessdata/\" (6):\n\
                 chi_sim\ndeu\neng\nfra\nosd\nscript/Latin\n\n\
                 List of available languages (1):\nfra\n",
            );
            assert_eq!(
                t.installed,
                ["chi_sim", "deu", "eng", "fra", "script/Latin"]
            );
            let chosen = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            assert_eq!(
                t.langs(&chosen(&["fra", "deu"])).as_deref(),
                Some("fra+deu")
            );
            assert_eq!(
                t.langs(&chosen(&["chi_sim", "script/Latin"])).as_deref(),
                Some("chi_sim+script/Latin")
            );
            // a language no longer installed is skipped; none left: automatic
            assert_eq!(t.langs(&chosen(&["ita", "fra"])).as_deref(), Some("fra"));
            assert_eq!(t.langs(&chosen(&["ita"])).as_deref(), Some("deu+eng"));
        }

        #[test]
        fn the_resolution_is_passed_when_tesseract_takes_it() {
            assert_eq!(dpi_args(300), ["--dpi", "300"]);
            assert_eq!(dpi_args(600), ["--dpi", "600"]);
            assert!(dpi_args(0).is_empty(), "unknown");
            assert!(dpi_args(50).is_empty(), "below Tesseract's range");
        }

        /// A child with piped stdin and stdout.
        fn child(script: &str) -> Child {
            Command::new("sh")
                .args(["-c", script])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap()
        }

        #[test]
        fn a_run_past_the_limit_is_ended() {
            let start = Instant::now();
            let r = finish(
                child("exec sleep 30"),
                Vec::new(),
                Duration::from_millis(300),
            );
            assert!(r.is_err(), "{r:?}");
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "{:?}",
                start.elapsed()
            );
            // a child that neither reads nor ends: the input does not block either
            let r = finish(
                child("exec sleep 30"),
                vec![0; 1 << 20],
                Duration::from_millis(300),
            );
            assert!(r.is_err());
            assert!(start.elapsed() < Duration::from_secs(10));
            // a wrapper script whose program keeps the pipes open after the script is ended
            let r = finish(
                child("sleep 30; true"),
                vec![0; 1 << 20],
                Duration::from_millis(300),
            );
            assert!(r.is_err());
            assert!(start.elapsed() < Duration::from_secs(15));
        }

        #[test]
        fn a_run_within_the_limit_hands_over_everything() {
            // more than a pipe holds, both ways
            let input = vec![b'x'; 300_000];
            let (status, out) = finish(
                child("cat; head -c 300000 /dev/zero"),
                input,
                Duration::from_secs(30),
            )
            .unwrap();
            assert!(status.success());
            assert_eq!(out.len(), 600_000);
            assert!(out[..300_000].iter().all(|b| *b == b'x'));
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
    fn a_missing_tesseract_is_looked_for_again_after_a_while() {
        use std::time::Duration;
        // installed with a language: kept, however old the look
        assert!(!look_again(true, Duration::ZERO));
        assert!(!look_again(true, Duration::from_secs(86_400)));
        // missing (or without a language): kept for a moment, then asked again
        assert!(!look_again(false, Duration::ZERO));
        assert!(!look_again(
            false,
            MISSING_RECHECK - Duration::from_millis(1)
        ));
        assert!(look_again(false, MISSING_RECHECK));
    }

    #[test]
    fn languages_without_a_recogniser_of_their_language_are_missing() {
        let tags = |t: &[&str]| t.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let wanted = tags(&["de-DE", "en-US", "fr-CH"]);
        assert_eq!(
            not_covered(&wanted, &tags(&["en-GB", "DE-AT"])),
            ["fr-CH"],
            "any region of the language reads it"
        );
        assert_eq!(not_covered(&wanted, &[]), ["de-DE", "en-US", "fr-CH"]);
        assert!(not_covered(&[], &tags(&["de-DE"])).is_empty());
    }

    #[test]
    fn chosen_languages_match_installed_windows_tags() {
        let tags = |t: &[&str]| t.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let installed = tags(&["de-DE", "en-US", "fr-FR", "zh-Hans-CN"]);
        assert_eq!(
            chosen_installed(&tags(&["en-us", "de-DE"]), &installed),
            ["en-US", "de-DE"],
            "chosen order, spelled as installed"
        );
        assert_eq!(
            chosen_installed(&tags(&["de-AT", "en-GB", "it-IT"]), &installed),
            ["de-DE", "en-US"],
            "another region of the language reads it; Italian is not installed"
        );
        assert_eq!(
            chosen_installed(&tags(&["de-DE", "de-CH"]), &installed),
            ["de-DE"],
            "each recogniser once"
        );
        assert_eq!(
            chosen_installed(&tags(&["zh-Hans-CN"]), &installed),
            ["zh-Hans-CN"]
        );
        assert!(chosen_installed(&[], &installed).is_empty());
    }

    #[test]
    fn language_settings_are_plain_tags() {
        for ok in ["de-DE", "deu", "chi_sim", "script/Latin", "zh-Hans-CN"] {
            assert!(valid_language_tag(ok), "{ok}");
        }
        for bad in ["", "-l", "de DE", "deu+eng", "a\"b", &"x".repeat(33)] {
            assert!(!valid_language_tag(bad), "{bad}");
        }
    }

    fn line(words: &[&str]) -> TextLine {
        TextLine {
            words: words
                .iter()
                .map(|w| TextWord {
                    text: (*w).to_owned(),
                    left: 0.0,
                    top: 0.0,
                    width: 10.0,
                    height: 10.0,
                })
                .collect(),
        }
    }

    #[test]
    fn a_clean_reading_scores_better_than_garbage() {
        let clean = [line(&["Sehr", "geehrte", "Damen,"]), line(&["12,50", "€"])];
        let (good, all) = score(&clean);
        assert_eq!(all, 23);
        assert_eq!(good, 22, "only the lone euro sign is no word");
        assert!(good_enough((good, all)));
        // a recogniser of the wrong script: splinters and symbols
        let garbage = [line(&["l|", "~", "/)a", "Seh-"])];
        let g = score(&garbage);
        assert!(g.0 < good);
        assert!(!good_enough(g), "{g:?}");
        assert!(good_enough((0, 0)), "a blank page is not read again");
    }

    #[test]
    fn the_language_choice_is_kept_and_listed() {
        // whatever this machine has installed: every language has a tag and a name
        let (system, list) = installed_languages();
        for l in &list {
            assert!(valid_language_tag(&l.tag), "{l:?}");
            assert!(!l.name.is_empty(), "{l:?}");
        }
        if cfg!(windows) {
            assert_eq!(system, OcrSystem::Windows);
        } else {
            assert_ne!(system, OcrSystem::Windows);
        }
    }

    #[test]
    fn the_check_for_missing_languages_runs() {
        // whatever this machine has installed: names are filled in
        for l in missing_languages() {
            assert!(!l.tag.is_empty() && !l.name.is_empty(), "{l:?}");
        }
    }

    #[test]
    fn the_resolution_shrinks_with_the_image() {
        assert_eq!(scaled_dpi(600, 7016, 3600), 307);
        assert_eq!(scaled_dpi(300, 1800, 3600), 300, "not shrunk");
        assert_eq!(scaled_dpi(0, 7016, 1800), 0, "unknown stays unknown");
        assert_eq!(scaled_dpi(300, 0, 1800), 300);
    }

    #[test]
    fn sideways_or_empty_boxes_are_implausible() {
        assert!(!implausible("Wort", 100.0, 30.0));
        assert!(!implausible("I", 8.0, 30.0));
        assert!(implausible("Wort", 30.0, 100.0));
        assert!(implausible("Wort", 0.0, 30.0));
        assert!(implausible("Wort", f32::NAN, 30.0));
    }

    #[test]
    fn one_thread_can_read_in_other_languages_for_a_while() {
        // a tag no other test chooses: the settings' languages may change meanwhile
        let other = vec!["xx-TEST".to_owned()];
        let inside = with_languages(Some(&other), || {
            // another thread keeps the settings' languages
            let elsewhere = std::thread::spawn(languages).join().unwrap();
            (languages(), elsewhere)
        });
        assert_eq!(inside.0, other);
        assert_ne!(inside.1, other);
        assert_ne!(languages(), other, "back afterwards");
        assert_ne!(
            with_languages(Some(&[]), languages),
            other,
            "empty: no change"
        );
        // also after a panic inside
        let _ = std::panic::catch_unwind(|| with_languages(Some(&other), || panic!("test")));
        assert_ne!(languages(), other);
    }

    /// Reads the sample card on `threads` fresh threads at once, `rounds` times, as the app
    /// does with the pages of a document: each thread in its own languages, while another
    /// thread changes the settings' languages and lists the installed ones. Windows only: there
    /// all readings share the system's recogniser in this process.
    #[cfg(windows)]
    fn read_side_by_side(rounds: usize, threads: usize) {
        use std::sync::atomic::{AtomicBool, Ordering};
        let jpeg: &[u8] = include_bytes!("../tests/fixtures/visitenkarte.jpg");
        let tags: Vec<String> = installed_languages().1.into_iter().map(|l| l.tag).collect();
        let choices: Vec<Vec<String>> = vec![
            Vec::new(),
            tags.iter().take(1).cloned().collect(),
            tags.iter().rev().cloned().collect(),
            tags.clone(),
        ];
        let done = AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                let mut i = 0;
                while !done.load(Ordering::Relaxed) {
                    set_languages(&choices[i % choices.len()]);
                    let _ = installed_languages();
                    let _ = missing_languages();
                    i += 1;
                }
                set_languages(&[]);
            });
            for round in 0..rounds {
                std::thread::scope(|s| {
                    for t in 0..threads {
                        let langs = &choices[(round + t) % choices.len()];
                        s.spawn(move || {
                            with_languages(Some(langs), || match t % 3 {
                                0 => read_text(jpeg, 0, 300).map(|_| ()),
                                1 => read_text_scaled(jpeg, 90, 300, 1800).map(|_| ()),
                                _ => crate::orient::upright_rotation(jpeg, 300).map(|_| ()),
                            })
                            .unwrap();
                        });
                    }
                });
            }
            done.store(true, Ordering::Relaxed);
        });
    }

    #[test]
    #[cfg(windows)]
    fn pages_are_read_side_by_side() {
        read_side_by_side(2, 4);
    }

    /// `LECTOSCAN_OCR_ROUNDS` rounds (default 50) of eight pages at once.
    #[test]
    #[cfg(windows)]
    #[ignore = "slow: run with --ignored"]
    fn many_pages_are_read_side_by_side_again_and_again() {
        let rounds = std::env::var("LECTOSCAN_OCR_ROUNDS")
            .ok()
            .and_then(|r| r.parse().ok())
            .unwrap_or(50);
        read_side_by_side(rounds, 8);
    }
}
