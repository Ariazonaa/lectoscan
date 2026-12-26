//! Text recognition: the words on a page and where they stand.
//!
//! Used for the PDF's invisible text layer ([`read_text`]), for the file name from the first page
//! ([`crate::fields`]) and for finding which way up a page is ([`crate::orient`]). Windows uses
//! its built-in OCR, macOS its Vision framework, other systems the `tesseract` program if it is
//! installed; without it there is no text recognition and callers carry on without text. The
//! languages are automatic (Windows: the user's profile languages; macOS: the user's languages
//! and German and English; Tesseract: German and English) or chosen in the settings (see
//! [`set_languages`]).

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
    /// macOS' text recognition (Vision).
    Vision,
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

/// Loads the text recognition ahead of the first page, where that takes long: macOS' Vision
/// prepares its accurate recogniser the first time a new version of the program uses it (about
/// 20 s on an M-series Mac, then it is kept). Reads a small made-up word and returns how long
/// that took; `None` where nothing is to be loaded (Windows, Tesseract) or nothing can read.
/// Blocks: call it on a thread of its own.
pub fn warm_up() -> Option<std::time::Duration> {
    backend::warm_up()
}

/// A small made-up word ("SCAN") in black block letters on white, for [`warm_up`].
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn sample_word() -> GrayImage {
    // 5 x 7 glyphs, one row of bits per line, the leftmost bit first
    const GLYPHS: [[u8; 7]; 4] = [
        [
            0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110,
        ], // S
        [
            0b01111, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b01111,
        ], // C
        [
            0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ], // A
        [
            0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001,
        ], // N
    ];
    const SCALE: u32 = 8;
    const MARGIN: u32 = 40;
    let w = MARGIN * 2 + GLYPHS.len() as u32 * 6 * SCALE;
    let h = MARGIN * 2 + 7 * SCALE;
    GrayImage::from_fn(w, h, |x, y| {
        let (Some(gx), Some(gy)) = (x.checked_sub(MARGIN), y.checked_sub(MARGIN)) else {
            return image::Luma([255]);
        };
        let (cell, col, row) = (gx / (6 * SCALE), gx % (6 * SCALE) / SCALE, gy / SCALE);
        let ink = col < 5
            && row < 7
            && GLYPHS
                .get(cell as usize)
                .is_some_and(|g| g[row as usize] & (0b10000 >> col) != 0);
        image::Luma([if ink { 0 } else { 255 }])
    })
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
#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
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
    lines_of(&turned(&img, rotate), dpi)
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
    lines_of(&turned(&small, rotate), scaled_dpi(dpi, long, max_side))
}

/// The lines of an upright page: read with the PaddleOCR models if they are in use (see
/// `crate::paddle`), else, or when they fail on it, with the system's text recognition. That one
/// also reads a document whose language was picked by hand (see [`with_languages`]): the models
/// know one script only and take no language.
fn lines_of(img: &GrayImage, dpi: u16) -> Result<Option<Vec<TextLine>>, OcrError> {
    #[cfg(feature = "paddle")]
    if THREAD_LANGUAGES.with(|l| l.borrow().is_none())
        && let Some(read) = crate::paddle::lines(img)
    {
        return or_else_system(read.map(plausible_lines), || system_lines(img, dpi));
    }
    system_lines(img, dpi)
}

/// The lines as the system's text recognition reads them, in the page's own language (unless one
/// was picked by hand for this document).
fn system_lines(img: &GrayImage, dpi: u16) -> Result<Option<Vec<TextLine>>, OcrError> {
    let read = backend::lines(img, dpi)?;
    if THREAD_LANGUAGES.with(|l| l.borrow().is_some()) {
        return Ok(read);
    }
    let Some(read) = read else {
        return Ok(None);
    };
    let to_read_in = || {
        let installed = backend::installed_tags();
        let chosen = chosen_installed(&languages(), &installed);
        let choice = if chosen.is_empty() { installed } else { chosen };
        (backend::main_languages(), choice)
    };
    Ok(Some(in_its_language(read, to_read_in, |tag| {
        with_languages(Some(&[tag.to_owned()]), || backend::lines(img, dpi))
    })))
}

/// `read`, or the page read again in the language it turns out to be written in: when `read` was
/// not read in it, but it is one to choose from (`languages` gives both lists and is asked only
/// when needed). The second reading counts only if it lost no text.
fn in_its_language(
    read: Vec<TextLine>,
    languages: impl FnOnce() -> (Vec<String>, Vec<String>),
    again: impl FnOnce(&str) -> Result<Option<Vec<TextLine>>, OcrError>,
) -> Vec<TextLine> {
    let told = |lines: &[TextLine]| {
        let words = lines.iter().flat_map(|l| &l.words);
        crate::language::of(words.map(|w| w.text.as_str()))
    };
    let Some(lang) = told(&read) else {
        return read;
    };
    let (used, choice) = languages();
    if used.iter().any(|l| crate::language::same(l, lang)) {
        return read;
    }
    // a page in a language not known here (Catalan) is taken for one close to it (Spanish)
    if !used.iter().all(|l| crate::language::known(l)) {
        return read;
    }
    // a second language on the page would lose its accents
    let words = read.iter().flat_map(|l| &l.words);
    if crate::language::mixed(words.map(|w| w.text.as_str()), lang, &used) {
        return read;
    }
    let Some(tag) = choice.iter().find(|l| crate::language::same(l, lang)) else {
        return read;
    };
    match again(tag) {
        // two of a hundred characters fewer are accents that were marks of their own before
        Ok(Some(own)) if told(&own) == Some(lang) && score(&own).0 * 50 >= score(&read).0 * 49 => {
            own
        }
        _ => read,
    }
}

/// Why the system's text recognition had to stand in last (see [`stood_in`]).
static STOOD_IN: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Why the PaddleOCR models failed on a page since the last call, so that the system's text
/// recognition read it instead; `None` if that did not happen. For the log.
pub fn stood_in() -> Option<String> {
    STOOD_IN.lock().unwrap_or_else(|p| p.into_inner()).take()
}

/// What the models `read`; if they failed, what the `system` reads. Their error stays when
/// the system cannot read either.
#[cfg_attr(not(feature = "paddle"), allow(dead_code))]
fn or_else_system(
    read: Result<Vec<TextLine>, OcrError>,
    system: impl FnOnce() -> Result<Option<Vec<TextLine>>, OcrError>,
) -> Result<Option<Vec<TextLine>>, OcrError> {
    let e = match read {
        Ok(lines) => return Ok(Some(lines)),
        Err(e) => e,
    };
    match system() {
        Ok(Some(lines)) => {
            *STOOD_IN.lock().unwrap_or_else(|p| p.into_inner()) = Some(e.to_string());
            Ok(Some(lines))
        }
        _ => Err(e),
    }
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
/// for two or more characters. Such boxes would give a huge, squeezed text layer. Real narrow
/// words look the same on their own: [`plausible_lines`] tells them apart by their line.
fn implausible(text: &str, width: f32, height: f32) -> bool {
    !(width > 0.0 && height > 0.0 && width.is_finite() && height.is_finite())
        || (text.chars().count() >= 2 && height > width)
}

/// How much taller than the print around it a word taller than wide may be. Measured with
/// Windows OCR on 15 fonts of 7 to 24 pt: at most 1.35 (brackets, commas), Arial Narrow included.
const NARROW_MAX_HEIGHT: f32 = 1.6;

/// `lines` without words whose box is [`implausible`]. Words of two or three characters may be
/// taller than wide (`1,` `1)` `l.` `11`) where the print around them says that they stand
/// upright: beside a word of their line that is clearly upright (see [`upright`]), on its height
/// and about as tall; or, in a line without such a word (the numbers of a list), when they are
/// narrow by their letters, no taller than the page's print, and the nearest long word on the
/// page is upright too.
fn plausible_lines(mut lines: Vec<TextLine>) -> Vec<TextLine> {
    // the words that show which way the text around them runs
    let clear: Vec<TextWord> = lines
        .iter()
        .flat_map(|l| &l.words)
        .filter(|w| upright(w) || sideways(w))
        .cloned()
        .collect();
    let mut heights: Vec<f32> = clear
        .iter()
        .filter(|w| upright(w))
        .map(|w| w.height)
        .collect();
    heights.sort_by(f32::total_cmp);
    let print = heights.get(heights.len() / 2).copied().unwrap_or(0.0);
    for line in &mut lines {
        let all = line.clone();
        line.words.retain(|w| {
            !implausible(&w.text, w.width, w.height) || narrow_but_upright(w, &all, &clear, print)
        });
    }
    lines.retain(|l| !l.words.is_empty());
    lines
}

/// A word that is clearly upright: three characters or more, wider than tall.
fn upright(w: &TextWord) -> bool {
    w.text.chars().count() >= 3 && !implausible(&w.text, w.width, w.height)
}

/// A word that clearly runs sideways: four characters or more, taller than wide.
fn sideways(w: &TextWord) -> bool {
    w.text.chars().count() >= 4 && w.width > 0.0 && w.height > w.width && w.height.is_finite()
}

/// Whether `w`, a word of `line` taller than wide, is an upright narrow word (see
/// [`plausible_lines`]). `clear`: the page's words that are clearly upright or sideways,
/// `print`: the usual height of the upright ones, 0 without any.
fn narrow_but_upright(w: &TextWord, line: &TextLine, clear: &[TextWord], print: f32) -> bool {
    // an empty or unusable box stays implausible whatever is read in it
    if implausible("", w.width, w.height) || !(2..=3).contains(&w.text.chars().count()) {
        return false;
    }
    let (across, middle) = (w.left + w.width / 2.0, w.top + w.height / 2.0);
    let beside = |top: f32, bottom: f32| (top..=bottom).contains(&middle);
    let (mut top, mut bottom, mut tallest) = (f32::MAX, f32::MIN, 0.0f32);
    for o in line.words.iter().filter(|o| upright(o)) {
        top = top.min(o.top);
        bottom = bottom.max(o.top + o.height);
        tallest = tallest.max(o.height);
    }
    if tallest > 0.0 {
        return beside(top, bottom) && w.height <= NARROW_MAX_HEIGHT * tallest.max(print);
    }
    let wide = |c: &char| c.is_alphanumeric() && !"1iIljtfr".contains(*c);
    let distance = |o: &TextWord| {
        let x = (o.left - across).max(across - o.left - o.width).max(0.0);
        let y = (o.top - middle).max(middle - o.top - o.height).max(0.0);
        x.hypot(y)
    };
    w.height <= NARROW_MAX_HEIGHT * print
        && w.text.chars().filter(wide).count() <= 1
        && line.words.iter().all(|o| beside(o.top, o.top + o.height))
        && clear
            .iter()
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))
            .is_some_and(upright)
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
    /// The language every page is read in first.
    pub fn main_languages() -> Vec<String> {
        let first = engines().into_iter().next();
        let tag = first.and_then(|e| e.RecognizerLanguage().ok()?.LanguageTag().ok());
        tag.map(|t| t.to_string()).into_iter().collect()
    }

    pub fn installed_tags() -> Vec<String> {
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

    /// Windows OCR is ready at once: nothing to load.
    pub fn warm_up() -> Option<std::time::Duration> {
        None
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
    /// implausible boxes left out (see [`super::plausible_lines`]).
    fn read_lines(result: &OcrResult, scale: f32) -> Result<Vec<TextLine>, OcrError> {
        let mut out = Vec::new();
        for line in result.Lines().map_err(err)? {
            let mut words = Vec::new();
            for word in line.Words().map_err(err)? {
                let text = word.Text().map_err(err)?.to_string();
                let r = word.BoundingRect().map_err(err)?;
                if text.trim().is_empty() {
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
            out.push(TextLine { words });
        }
        Ok(super::plausible_lines(out))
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

/// The words of a line of text with where each starts and how long it is, counted in UTF-16
/// code units as macOS counts them in strings (words: runs without white space).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn utf16_words(line: &str) -> Vec<(String, usize, usize)> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut start = 0;
    let mut at = 0;
    for c in line.chars() {
        if c.is_whitespace() {
            if !word.is_empty() {
                out.push((std::mem::take(&mut word), start, at - start));
            }
        } else {
            if word.is_empty() {
                start = at;
            }
            word.push(c);
        }
        at += c.len_utf16();
    }
    if !word.is_empty() {
        out.push((word, start, at - start));
    }
    out
}

/// A box in coordinates from 0 to 1 with the origin at the lower left (as macOS' Vision gives
/// them: `x`, `y`, width, height) in pixels of a `w` x `h` page from its top left corner:
/// left, top, width, height.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn from_unit_box((x, y, bw, bh): (f64, f64, f64, f64), w: u32, h: u32) -> (f32, f32, f32, f32) {
    let (w, h) = (f64::from(w), f64::from(h));
    (
        (x * w) as f32,
        ((1.0 - y - bh) * h) as f32,
        (bw * w) as f32,
        (bh * h) as f32,
    )
}

/// Marks that Vision reads as a word of their own at the start of a line where other
/// recognisers see none: a logo's mark before the company's name, a list's bullet. Such a "word"
/// at the start of a line is left out; between words (`Straße 12 • 12345 Stadt`) it stays, the
/// readers of the page split at it.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn is_mark(word: &str) -> bool {
    !word.is_empty() && word.chars().all(|c| "•·∙●▪■◦‣=|".contains(c))
}

/// The box (left, top, width, height in pixels of `img`) shrunk to the ink inside it. Vision's
/// (and the PaddleOCR models') word boxes are as tall as the line with some room around it, other recognisers' boxes end at
/// the letters; the readers of the page compare print sizes by the boxes' heights. The ink is
/// what is darker than halfway between the box's darkest and lightest pixel; rows of ink split
/// by more than an eighth of the box's height count apart (the descenders of the line above),
/// the run with the most ink stays. A box without contrast stays as it is.
#[cfg_attr(not(any(target_os = "macos", feature = "paddle")), allow(dead_code))]
pub(crate) fn tighten(
    img: &GrayImage,
    (left, top, width, height): (f32, f32, f32, f32),
) -> (f32, f32, f32, f32) {
    let (iw, ih) = img.dimensions();
    let x0 = left.max(0.0).floor() as u32;
    let y0 = top.max(0.0).floor() as u32;
    let x1 = ((left + width).ceil().max(0.0) as u32).min(iw);
    let y1 = ((top + height).ceil().max(0.0) as u32).min(ih);
    if x1 <= x0 + 1 || y1 <= y0 + 1 {
        return (left, top, width, height);
    }
    let (mut lo, mut hi) = (u8::MAX, u8::MIN);
    for y in y0..y1 {
        for x in x0..x1 {
            let v = img.get_pixel(x, y).0[0];
            lo = lo.min(v);
            hi = hi.max(v);
        }
    }
    if hi.saturating_sub(lo) < 40 {
        return (left, top, width, height);
    }
    let cut = ((u16::from(lo) + u16::from(hi)) / 2) as u8;
    let ink_in_row = |y: u32| (x0..x1).filter(|&x| img.get_pixel(x, y).0[0] < cut).count();
    // runs of rows with ink, joined across small gaps; the one with the most ink wins
    let gap = ((y1 - y0) / 8).max(1);
    let mut best: Option<(u32, u32, usize)> = None;
    let mut run: Option<(u32, u32, usize)> = None;
    for y in y0..y1 {
        let n = ink_in_row(y);
        if n == 0 {
            continue;
        }
        run = match run {
            Some((a, b, sum)) if y - b <= gap + 1 => Some((a, y, sum + n)),
            other => {
                if let Some(r) = other
                    && best.is_none_or(|b| r.2 > b.2)
                {
                    best = Some(r);
                }
                Some((y, y, n))
            }
        };
    }
    if let Some(r) = run
        && best.is_none_or(|b| r.2 > b.2)
    {
        best = Some(r);
    }
    let Some((ty, by, _)) = best else {
        return (left, top, width, height);
    };
    let ink_in_col = |x: u32| (ty..=by).any(|y| img.get_pixel(x, y).0[0] < cut);
    let lx = (x0..x1).find(|&x| ink_in_col(x)).unwrap_or(x0);
    let rx = (x0..x1).rev().find(|&x| ink_in_col(x)).unwrap_or(x1 - 1);
    (
        lx as f32,
        ty as f32,
        (rx + 1 - lx) as f32,
        (by + 1 - ty) as f32,
    )
}

/// The languages Vision reads in without a choice: the user's languages (as macOS lists them)
/// that it supports, then German and English; each as Vision spells it.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn automatic_languages(preferred: &[String], supported: &[String]) -> Vec<String> {
    let mut wanted = preferred.to_vec();
    wanted.extend(["de-DE".to_owned(), "en-US".to_owned()]);
    chosen_installed(&wanted, supported)
}

/// The clockwise turn (0, 90, 180, 270) that makes a page upright, from its lines as read in
/// whatever direction they run: each line's baseline (from its first letter to its last, in
/// pixels with y upwards) and its letters. The direction most letters run in wins, when it has
/// at least [`TURN_MIN_LETTERS`] and twice the letters of any other; lines at a slant (more than
/// 20 degrees off) do not count. `None` when it cannot be told.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn turn_from_baselines(lines: &[(f64, f64, usize)]) -> Option<u16> {
    // letters running right, up, left and down: upright, needing a turn of 90 (the page lies on
    // its right side), upside down, needing 270
    let mut votes = [0usize; 4];
    for &(dx, dy, letters) in lines {
        if letters == 0 || (dx == 0.0 && dy == 0.0) {
            continue;
        }
        let angle = dy.atan2(dx).to_degrees();
        let quarter = ((angle / 90.0).round() as i64).rem_euclid(4) as usize;
        let off = (angle - (angle / 90.0).round() * 90.0).abs();
        if off <= 20.0 {
            votes[quarter] += letters;
        }
    }
    let (best, &most) = votes.iter().enumerate().max_by_key(|(_, v)| **v)?;
    let second = votes
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != best)
        .map(|(_, v)| *v)
        .max()
        .unwrap_or(0);
    (most >= TURN_MIN_LETTERS && most >= 2 * second).then_some([0, 90, 180, 270][best])
}

/// Letters needed in one direction before [`turn_from_baselines`] tells a turn.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const TURN_MIN_LETTERS: usize = 8;

#[cfg(target_os = "macos")]
pub(crate) mod backend {
    //! macOS' own text recognition (the Vision framework, `VNRecognizeTextRequest`): nothing to
    //! install. It reads line by line; the word boxes come from each line's string ranges.

    use std::sync::OnceLock;

    use image::GrayImage;
    use objc2::AnyThread as _;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::NSObjectProtocol as _;
    use objc2::sel;
    use objc2_core_foundation::{CFData, CFRetained};
    use objc2_core_graphics::{
        CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage,
    };
    use objc2_foundation::{NSArray, NSDictionary, NSLocale, NSRange, NSString};
    use objc2_vision::{
        VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel,
    };

    use super::{MissingLanguage, OcrError, OcrLanguage, OcrSystem, TextLine, TextWord};

    /// Vision's languages are part of macOS: none can be missing.
    pub fn missing_languages() -> Vec<MissingLanguage> {
        Vec::new()
    }

    /// The name of the language `tag` in the system's language (the tag if unknown).
    pub fn display_name(tag: &str) -> String {
        autoreleasepool(|_| {
            let name = NSLocale::currentLocale()
                .localizedStringForLocaleIdentifier(&NSString::from_str(tag))
                .to_string();
            if name.is_empty() {
                tag.to_owned()
            } else {
                name
            }
        })
    }

    /// The languages Vision reads at its accurate level, as it spells them (`de-DE`), asked
    /// once: they come with macOS.
    fn supported() -> &'static [String] {
        static SUPPORTED: OnceLock<Vec<String>> = OnceLock::new();
        SUPPORTED.get_or_init(|| {
            autoreleasepool(|_| {
                let req = VNRecognizeTextRequest::new();
                req.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
                let list = if req.respondsToSelector(sel!(supportedRecognitionLanguagesAndReturnError:)) {
                    // SAFETY: the request answers the selector (macOS 12 and later).
                    unsafe { req.supportedRecognitionLanguagesAndReturnError() }.ok()
                } else {
                    // macOS 11: the older class method, for the request's revision
                    #[allow(deprecated)]
                    // SAFETY: a class method of Vision since macOS 10.15.
                    unsafe {
                        VNRecognizeTextRequest::supportedRecognitionLanguagesForTextRecognitionLevel_revision_error(
                            VNRequestTextRecognitionLevel::Accurate,
                            req.revision(),
                        )
                    }
                    .ok()
                };
                list.map(|l| l.iter().map(|s| s.to_string()).collect())
                    .unwrap_or_default()
            })
        })
    }

    /// The languages macOS lists for the user, in their order (`de-DE`, `en-GB`).
    fn preferred() -> Vec<String> {
        autoreleasepool(|_| {
            NSLocale::preferredLanguages()
                .iter()
                .map(|s| s.to_string())
                .collect()
        })
    }

    /// The languages to read in now: the chosen ones Vision supports, otherwise automatic (see
    /// [`super::automatic_languages`]). Empty if Vision cannot read at all.
    fn langs() -> Vec<String> {
        let supported = supported();
        let picked = super::chosen_installed(&super::languages(), supported);
        if !picked.is_empty() {
            return picked;
        }
        let auto = super::automatic_languages(&preferred(), supported);
        if auto.is_empty() {
            supported.iter().take(1).cloned().collect()
        } else {
            auto
        }
    }

    /// The languages every page is read in.
    pub fn main_languages() -> Vec<String> {
        langs()
    }

    pub fn installed_tags() -> Vec<String> {
        supported().to_vec()
    }

    /// Vision and its languages, named in the system's language.
    pub fn installed() -> (OcrSystem, Vec<OcrLanguage>) {
        let list = supported()
            .iter()
            .map(|tag| OcrLanguage {
                tag: tag.clone(),
                name: display_name(tag),
            })
            .collect();
        (OcrSystem::Vision, list)
    }

    /// Nothing is kept between readings that could change.
    pub fn forget() {}

    /// Vision reads in at least one language.
    pub fn available() -> bool {
        !supported().is_empty()
    }

    /// Reads [`super::sample_word`] once, so that Vision prepares its recogniser now.
    pub fn warm_up() -> Option<std::time::Duration> {
        let langs = langs();
        if langs.is_empty() {
            return None;
        }
        let start = std::time::Instant::now();
        let _ = observe(&super::sample_word(), &langs);
        Some(start.elapsed())
    }

    /// A page's turn and its lines as turned by it (see [`reading`]).
    pub type Turned = (Option<u16>, Vec<TextLine>);

    /// The turn `img` needs (see [`super::turn_from_baselines`]; `None` when it cannot be told)
    /// and its lines as turned by it: Vision reads text in any direction, so one reading tells
    /// both, and an upright page is not read again. `None` if Vision cannot read.
    pub fn reading(img: &GrayImage) -> Result<Option<Turned>, OcrError> {
        let langs = langs();
        if langs.is_empty() {
            return Ok(None);
        }
        let seen = observe(img, &langs)?;
        let turn = super::turn_from_baselines(
            &seen
                .iter()
                .map(|s| (s.baseline.0, s.baseline.1, s.letters))
                .collect::<Vec<_>>(),
        );
        let lines = match turn {
            Some(t) if t != 0 => read(&super::turned(img, t), &langs, true)?,
            _ => to_lines(seen, true),
        };
        Ok(Some((turn, lines)))
    }

    /// The lines in `img` with their word boxes, sideways boxes left out; `None` if Vision
    /// cannot read. Vision takes no resolution.
    pub fn lines(img: &GrayImage, _dpi: u16) -> Result<Option<Vec<TextLine>>, OcrError> {
        let langs = langs();
        if langs.is_empty() {
            return Ok(None);
        }
        read(img, &langs, true).map(Some)
    }

    /// One line as Vision saw it.
    struct Seen {
        /// Its words with their boxes, in pixels from the top left corner.
        words: Vec<TextWord>,
        /// From the start of its baseline to its end, in pixels with y upwards.
        baseline: (f64, f64),
        /// The letters in it.
        letters: usize,
    }

    /// The lines of `img`. `plausible`: words with implausible boxes left out (see
    /// [`super::plausible_lines`]).
    fn read(img: &GrayImage, langs: &[String], plausible: bool) -> Result<Vec<TextLine>, OcrError> {
        Ok(to_lines(observe(img, langs)?, plausible))
    }

    /// The lines of what Vision saw. `plausible`: words with implausible boxes left out.
    fn to_lines(seen: Vec<Seen>, plausible: bool) -> Vec<TextLine> {
        let lines = seen
            .into_iter()
            .filter(|s| !s.words.is_empty())
            .map(|s| TextLine { words: s.words })
            .collect();
        if plausible {
            super::plausible_lines(lines)
        } else {
            lines
        }
    }

    /// Reads `img` in `langs`; when Vision refuses that mix of languages, in the main language
    /// alone.
    fn observe(img: &GrayImage, langs: &[String]) -> Result<Vec<Seen>, OcrError> {
        match recognize(img, langs) {
            Err(_) if langs.len() > 1 => recognize(img, &langs[..1]),
            r => r,
        }
    }

    /// `img` as a grey Core Graphics image (its pixels copied).
    fn cg_image(img: &GrayImage) -> Option<CFRetained<CGImage>> {
        let (w, h) = img.dimensions();
        let data = CFData::from_bytes(img.as_raw());
        let provider = CGDataProvider::with_cf_data(Some(&data))?;
        let space = CGColorSpace::new_device_gray()?;
        // SAFETY: 8-bit grey without alpha, one byte per pixel and `w` bytes per row, as the
        // provider's data holds them; no decode array.
        unsafe {
            CGImage::new(
                w as usize,
                h as usize,
                8,
                8,
                w as usize,
                Some(&space),
                CGBitmapInfo::empty(),
                Some(&provider),
                std::ptr::null(),
                false,
                CGColorRenderingIntent::RenderingIntentDefault,
            )
        }
    }

    fn recognize(img: &GrayImage, langs: &[String]) -> Result<Vec<Seen>, OcrError> {
        let (w, h) = img.dimensions();
        if w == 0 || h == 0 {
            return Ok(Vec::new());
        }
        autoreleasepool(|_| {
            let image = cg_image(img).ok_or_else(|| OcrError::Ocr("image not taken".into()))?;
            let req = VNRecognizeTextRequest::new();
            req.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
            req.setUsesLanguageCorrection(true);
            let names: Vec<Retained<NSString>> =
                langs.iter().map(|l| NSString::from_str(l)).collect();
            req.setRecognitionLanguages(&NSArray::from_retained_slice(&names));
            // SAFETY: an empty options dictionary is valid for any option type.
            let handler = unsafe {
                VNImageRequestHandler::initWithCGImage_options(
                    VNImageRequestHandler::alloc(),
                    &image,
                    &NSDictionary::new(),
                )
            };
            let request: &VNRequest = &req;
            handler
                .performRequests_error(&NSArray::from_slice(&[request]))
                .map_err(|e| OcrError::Ocr(e.localizedDescription().to_string()))?;
            let (fw, fh) = (f64::from(w), f64::from(h));
            let mut out = Vec::new();
            for obs in req.results().iter().flat_map(|r| r.iter()) {
                let Some(text) = obs.topCandidates(1).firstObject() else {
                    continue;
                };
                let string = text.string().to_string();
                // SAFETY: plain properties of the observation.
                let (start, end) = unsafe { (obs.bottomLeft(), obs.bottomRight()) };
                let mut words = Vec::new();
                for (n, (word, at, len)) in super::utf16_words(&string).into_iter().enumerate() {
                    if n == 0 && super::is_mark(&word) {
                        continue;
                    }
                    // SAFETY: the range lies inside the candidate's string (counted in UTF-16
                    // code units, as NSString counts).
                    let Ok(found) =
                        (unsafe { text.boundingBoxForRange_error(NSRange::new(at, len)) })
                    else {
                        continue;
                    };
                    // SAFETY: a plain property of the observation.
                    let b = unsafe { found.boundingBox() };
                    let (left, top, width, height) = super::tighten(
                        img,
                        super::from_unit_box(
                            (b.origin.x, b.origin.y, b.size.width, b.size.height),
                            w,
                            h,
                        ),
                    );
                    words.push(TextWord {
                        text: word,
                        left,
                        top,
                        width,
                        height,
                    });
                }
                out.push(Seen {
                    words,
                    baseline: ((end.x - start.x) * fw, (end.y - start.y) * fh),
                    letters: string.chars().filter(|c| c.is_alphabetic()).count(),
                });
            }
            Ok(out)
        })
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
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

    /// Tesseract starts anew for every page: nothing to load.
    pub fn warm_up() -> Option<std::time::Duration> {
        None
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

    /// The languages every page is read in.
    pub fn main_languages() -> Vec<String> {
        let langs = langs().unwrap_or_default();
        langs.split('+').map(str::to_owned).collect()
    }

    pub fn installed_tags() -> Vec<String> {
        tesseract().map_or_else(Vec::new, |t| t.installed.clone())
    }

    /// The `tesseract` command. One thread per run: with OpenMP's default Tesseract is several
    /// times slower on small machines.
    fn command() -> Command {
        let mut cmd = program("tesseract");
        cmd.env("OMP_THREAD_LIMIT", "1");
        cmd
    }

    /// The system's program `name`. Started from an AppImage, the bundled libraries are left out
    /// of the library path, so the program loads its own.
    pub(crate) fn program(name: &str) -> Command {
        let mut cmd = Command::new(name);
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
    pub(crate) fn finish(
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
        super::plausible_lines(parse_tsv(out, MIN_TEXT_CONF))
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
        fn text_layer_keeps_narrow_words() {
            let tsv = "5\t1\t1\t1\t1\t1\t71\t75\t237\t41\t96\tMusterweg\n\
                       5\t1\t1\t1\t1\t2\t330\t75\t24\t39\t91\t1,\n\
                       5\t1\t1\t1\t1\t3\t379\t75\t124\t34\t95\t12345\n";
            let lines = text_lines(tsv);
            let texts: Vec<&str> = lines[0].words.iter().map(|w| w.text.as_str()).collect();
            assert_eq!(texts, ["Musterweg", "1,", "12345"]);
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
    fn the_system_reads_a_page_the_models_fail_on() {
        let page = || vec![line(&["Rechnung"])];
        let failed = || Err(OcrError::Ocr("out of order".into()));
        let read = or_else_system(Ok(page()), || panic!("not needed"));
        assert_eq!(read, Ok(Some(page())));
        assert_eq!(
            or_else_system(failed(), || Ok(Some(page()))),
            Ok(Some(page()))
        );
        assert!(stood_in().unwrap().contains("out of order"));
        assert_eq!(stood_in(), None);
        // no Tesseract: the page counts as failed, not as read
        assert_eq!(or_else_system(failed(), || Ok(None)).ok(), None);
        assert_eq!(stood_in(), None);
    }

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

    fn page(text: &str) -> Vec<TextLine> {
        let word = |t: &str| TextWord {
            text: t.into(),
            left: 0.0,
            top: 0.0,
            width: 1.0,
            height: 1.0,
        };
        vec![TextLine {
            words: text.split_whitespace().map(word).collect(),
        }]
    }

    #[test]
    fn a_page_in_another_language_is_read_again_in_it() {
        let tags = |t: &[&str]| t.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>();
        let plain = "Nous vous remercions pour votre commande et le montant de la facture est a \
                     payer dans les trente jours avec votre numero de client";
        let own = plain.replace("numero", "numéro").replace(" a ", " à ");
        let run = |used: &[&str], choice: &[&str], second: &str| {
            let mut asked = None;
            let read = in_its_language(
                page(plain),
                || (tags(used), tags(choice)),
                |tag| {
                    asked = Some(tag.to_owned());
                    Ok(Some(page(second)))
                },
            );
            (asked, read == page(&own))
        };
        let french = (Some("fr-FR".to_owned()), true);
        assert_eq!(run(&["de-DE"], &["de-DE", "fr-FR"], &own), french);
        assert_eq!(
            run(&["deu", "eng"], &["fra"], &own),
            (Some("fra".into()), true)
        );
        // read in it already, or not installed or chosen
        assert_eq!(run(&["fr-FR"], &["fr-FR"], &own), (None, false));
        assert_eq!(run(&["deu", "fra"], &["deu", "fra"], &own), (None, false));
        assert_eq!(run(&["de-DE"], &["de-DE", "en-US"], &own), (None, false));
        // the second reading lost a part of the page
        let half = own.split_at(own.len() / 2).0;
        assert_eq!(run(&["deu"], &["fra"], half), (Some("fra".into()), false));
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
    fn words_are_counted_in_utf16_code_units() {
        assert_eq!(
            utf16_words("  Rechnung Nr. 12 "),
            [
                ("Rechnung".to_owned(), 2, 8),
                ("Nr.".to_owned(), 11, 3),
                ("12".to_owned(), 15, 2)
            ]
        );
        // an emoji takes two code units, an umlaut one
        assert_eq!(
            utf16_words("Grüße \u{1F600}x z"),
            [
                ("Grüße".to_owned(), 0, 5),
                ("\u{1F600}x".to_owned(), 6, 3),
                ("z".to_owned(), 10, 1)
            ]
        );
        assert!(utf16_words(" \t ").is_empty());
    }

    #[test]
    fn unit_boxes_from_the_lower_left_become_pixels_from_the_top_left() {
        // the lower left quarter of a 1000 x 2000 page
        assert_eq!(
            from_unit_box((0.0, 0.0, 0.5, 0.5), 1000, 2000),
            (0.0, 1000.0, 500.0, 1000.0)
        );
        // a line near the top
        assert_eq!(
            from_unit_box((0.1, 0.9, 0.25, 0.05), 1000, 2000),
            (100.0, 100.0, 250.0, 100.0)
        );
    }

    #[test]
    fn the_turn_follows_the_direction_the_lines_run_in() {
        // as Vision saw the made-up business card turned by 0, 90, 180 and 270 degrees
        let card = |dx: f64, dy: f64| vec![(dx, dy, 12), (dx * 0.8, dy * 0.8, 15), (dx, dy, 30)];
        assert_eq!(turn_from_baselines(&card(400.0, -3.0)), Some(0));
        assert_eq!(turn_from_baselines(&card(2.0, -400.0)), Some(270));
        assert_eq!(turn_from_baselines(&card(-400.0, 5.0)), Some(180));
        assert_eq!(turn_from_baselines(&card(-1.0, 400.0)), Some(90));
        // too few letters, a slanted line, a draw
        assert_eq!(turn_from_baselines(&[(400.0, 0.0, 5)]), None);
        assert_eq!(turn_from_baselines(&[(400.0, 400.0, 50)]), None);
        assert_eq!(
            turn_from_baselines(&[(400.0, 0.0, 20), (-400.0, 0.0, 15)]),
            None
        );
        // a sideways page number does not outvote the text
        assert_eq!(
            turn_from_baselines(&[(400.0, 0.0, 120), (0.0, 50.0, 4)]),
            Some(0)
        );
        assert_eq!(turn_from_baselines(&[]), None);
    }

    #[test]
    fn the_sample_word_is_black_on_white() {
        let img = sample_word();
        assert_eq!(img.dimensions(), (80 + 4 * 48, 80 + 56));
        let black = img.pixels().filter(|p| p.0[0] == 0).count();
        // S 15, C 13, A 18, N 17 cells of 8 x 8 pixels
        assert_eq!(black, (15 + 13 + 18 + 17) * 64);
        assert_eq!(img.get_pixel(0, 0).0[0], 255);
        // the top left cell of the S is white, the next one black
        assert_eq!(img.get_pixel(40 + 4, 40 + 4).0[0], 255);
        assert_eq!(img.get_pixel(40 + 12, 40 + 4).0[0], 0);
        assert!(cfg!(target_os = "macos") || warm_up().is_none());
    }

    #[test]
    fn boxes_shrink_to_their_ink() {
        // white, a black word 40 x 10 at (20, 15), and the descender of the line above at the
        // top of the box
        let img = GrayImage::from_fn(100, 40, |x, y| {
            let word = (20..60).contains(&x) && (15..25).contains(&y);
            let above = (30..34).contains(&x) && y < 2;
            image::Luma([if word || above { 0 } else { 255 }])
        });
        assert_eq!(
            tighten(&img, (10.0, 0.0, 60.0, 34.0)),
            (20.0, 15.0, 40.0, 10.0)
        );
        // no contrast: as it was
        let blank = GrayImage::from_pixel(50, 50, image::Luma([200]));
        assert_eq!(
            tighten(&blank, (5.0, 5.0, 20.0, 10.0)),
            (5.0, 5.0, 20.0, 10.0)
        );
        // outside the image or empty: as it was
        assert_eq!(
            tighten(&img, (200.0, 5.0, 20.0, 10.0)),
            (200.0, 5.0, 20.0, 10.0)
        );
    }

    #[test]
    fn bullets_and_logo_marks_are_no_words() {
        for mark in ["•", "·", "=", "■"] {
            assert!(is_mark(mark), "{mark}");
        }
        for word in ["a", "12", "€", "=5", "E-Mail", ""] {
            assert!(!is_mark(word), "{word}");
        }
    }

    #[test]
    fn vision_reads_the_users_languages_then_german_and_english() {
        let tags = |t: &[&str]| t.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let supported = tags(&["en-US", "fr-FR", "de-DE", "zh-Hans"]);
        assert_eq!(
            automatic_languages(&tags(&["fr-CH", "de-AT"]), &supported),
            ["fr-FR", "de-DE", "en-US"]
        );
        assert_eq!(
            automatic_languages(&tags(&["ja-JP"]), &supported),
            ["de-DE", "en-US"],
            "not supported: left out"
        );
        assert!(automatic_languages(&[], &[]).is_empty());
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

    /// A line of words at `(text, left, top, width, height)`.
    fn boxes(words: &[(&str, f32, f32, f32, f32)]) -> TextLine {
        TextLine {
            words: words
                .iter()
                .map(|&(text, left, top, width, height)| TextWord {
                    text: text.to_owned(),
                    left,
                    top,
                    width,
                    height,
                })
                .collect(),
        }
    }

    /// The words left of `lines`, line by line.
    fn kept(lines: &[TextLine]) -> Vec<String> {
        plausible_lines(lines.to_vec())
            .iter()
            .map(|l| {
                let words: Vec<&str> = l.words.iter().map(|w| w.text.as_str()).collect();
                words.join(" ")
            })
            .collect()
    }

    /// `line` as Tesseract and Vision give text that runs up the page: the same words, their
    /// boxes on their side, one above the other.
    fn on_its_side(line: &TextLine) -> TextLine {
        TextLine {
            words: line
                .words
                .iter()
                .map(|w| TextWord {
                    text: w.text.clone(),
                    left: w.top,
                    top: 3000.0 - w.left - w.width,
                    width: w.height,
                    height: w.width,
                })
                .collect(),
        }
    }

    /// Boxes as Windows OCR gives them for 11 pt at 300 dpi.
    fn address() -> TextLine {
        boxes(&[
            ("Musterweg", 71.0, 75.0, 237.0, 41.0),
            ("1,", 330.0, 75.0, 24.0, 39.0),
            ("12345", 379.0, 75.0, 124.0, 34.0),
            ("Musterstadt", 525.0, 73.0, 263.0, 36.0),
        ])
    }

    #[test]
    fn narrow_words_stay_in_their_line() {
        assert_eq!(kept(&[address()]), ["Musterweg 1, 12345 Musterstadt"]);
        for word in ["1:", "1)", "l.", "I.", "i)", "11", "Il", "7,", "(1)", "11,"] {
            let line = boxes(&[
                (word, 70.0, 73.0, 19.0, 44.0),
                ("Vertrag", 110.0, 75.0, 150.0, 41.0),
            ]);
            assert_eq!(kept(&[line]), [format!("{word} Vertrag")]);
        }
        // a word of small letters only beside it: the page's print tells the size
        let line = boxes(&[
            ("1)", 70.0, 173.0, 30.0, 44.0),
            ("nur", 110.0, 183.0, 60.0, 25.0),
        ]);
        assert_eq!(kept(&[address(), line])[1], "1) nur");
    }

    #[test]
    fn narrow_words_in_a_column_of_their_own_stay() {
        let lines = [
            address(),
            boxes(&[("1.", 70.0, 200.0, 18.0, 34.0)]),
            boxes(&[("11", 70.0, 260.0, 30.0, 34.0)]),
            boxes(&[("7,", 70.0, 320.0, 28.0, 40.0)]),
        ];
        assert_eq!(kept(&lines)[1..], ["1.", "11", "7,"]);
        // two letters that are never that narrow, or nothing on the page to compare with
        let lines = [address(), boxes(&[("am", 70.0, 200.0, 25.0, 60.0)])];
        assert_eq!(kept(&lines).len(), 1);
        assert!(kept(&[boxes(&[("11", 70.0, 260.0, 30.0, 34.0)])]).is_empty());
    }

    #[test]
    fn words_running_sideways_are_left_out() {
        let side = boxes(&[
            ("Seite", 100.0, 900.0, 120.0, 34.0),
            ("am", 240.0, 910.0, 55.0, 24.0),
            ("im", 315.0, 900.0, 45.0, 34.0),
            ("Rand", 380.0, 900.0, 110.0, 34.0),
        ]);
        assert!(kept(&[on_its_side(&side)]).is_empty());
        // also on a page of upright text, and without a long word in the line
        assert_eq!(kept(&[address(), on_its_side(&side)]).len(), 1);
        let short = boxes(&[
            ("im", 100.0, 900.0, 45.0, 34.0),
            ("am", 165.0, 910.0, 55.0, 24.0),
        ]);
        assert_eq!(kept(&[address(), on_its_side(&short)]).len(), 1);
        // a list on its side: its numbers follow the long words next to them
        let list = [
            boxes(&[("11", 100.0, 900.0, 40.0, 34.0)]),
            boxes(&[("Vertrag", 260.0, 900.0, 150.0, 41.0)]),
        ];
        let mut lines = vec![address()];
        lines.extend(list.iter().map(on_its_side));
        assert_eq!(kept(&lines).len(), 1);
    }

    #[test]
    fn smudges_are_left_out() {
        // a rule or a fold read as letters: much taller than the print, in a line and alone
        let mut line = address();
        line.words
            .push(boxes(&[("ll", 800.0, 10.0, 12.0, 160.0)]).words.remove(0));
        assert_eq!(kept(&[line]), ["Musterweg 1, 12345 Musterstadt"]);
        let alone = boxes(&[("1l", 900.0, 300.0, 12.0, 160.0)]);
        assert_eq!(kept(&[address(), alone]).len(), 1);
        // of the print's height, but above the line it is counted to
        let mut line = address();
        line.words
            .push(boxes(&[("ll", 800.0, 10.0, 12.0, 34.0)]).words.remove(0));
        assert_eq!(kept(&[line]), ["Musterweg 1, 12345 Musterstadt"]);
        // longer words are never that narrow
        let mut line = address();
        line.words
            .push(boxes(&[("Wort", 800.0, 75.0, 20.0, 34.0)]).words.remove(0));
        assert_eq!(kept(&[line]), ["Musterweg 1, 12345 Musterstadt"]);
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
    /// thread changes the settings' languages and lists the installed ones. Windows and macOS:
    /// there all readings share the system's recogniser in this process.
    #[cfg(any(windows, target_os = "macos"))]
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
    #[cfg(any(windows, target_os = "macos"))]
    fn pages_are_read_side_by_side() {
        read_side_by_side(2, 4);
    }

    /// `LECTOSCAN_OCR_ROUNDS` rounds (default 50) of eight pages at once.
    #[test]
    #[cfg(any(windows, target_os = "macos"))]
    #[ignore = "slow: run with --ignored"]
    fn many_pages_are_read_side_by_side_again_and_again() {
        let rounds = std::env::var("LECTOSCAN_OCR_ROUNDS")
            .ok()
            .and_then(|r| r.parse().ok())
            .unwrap_or(50);
        read_side_by_side(rounds, 8);
    }
}
