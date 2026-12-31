//! Which way up a page is, found by reading its text.
//!
//! The page is read in all four orientations; the one in which the most plausible words are
//! recognised wins. Only the needed rotation is returned: the JPEG stays as it is and the turn is
//! applied for display and in the PDF (`/Rotate`). Windows uses its built-in OCR (the user's
//! profile languages). macOS uses its Vision framework, which reads text in any direction: the
//! direction the lines run in gives the turn. Other systems use the `tesseract` program if it is
//! installed: first its own orientation detection, which is several times quicker, and the four
//! readings only when that is unsure (little text). Without Tesseract pages with text are not
//! turned. The recognition itself lives in [`crate::ocr`]. Where the text gives no answer, the
//! faces on a photo do (see `crate::faces`).

// macOS decides by the direction of the lines: the four readings and their scoring stay unused
#![cfg_attr(target_os = "macos", allow(dead_code))]

use image::GrayImage;

use crate::ocr::{TextLine, backend, decode, shrink};
#[cfg(not(target_os = "macos"))]
use crate::ocr::{lines_scaled, scaled_dpi, turned};

/// Why a page could not be read (the same as for the text layer).
pub use crate::ocr::OcrError as OrientError;

/// Longest side handed to the OCR: enough for print at 150 dpi, quick to read.
pub const MAX_SIDE: u32 = 1800;
/// The winner needs at least this many characters in plausible words…
const MIN_SCORE: usize = 12;
/// …and this many times the score of the runner-up…
const MARGIN: f32 = 1.5;
/// …and at least this many letters in them. Digits alone are no evidence: the only text on the
/// back of a form is often a reference number with a page number, printed sideways along an
/// edge, which reads as a plausible number when the page is turned onto its side; and digits
/// say little about which way is up (0, 1 and 8 look the same turned, 6 and 9 swap).
const MIN_LETTERS: usize = 8;
/// Where the best reading is not [`MARGIN`] better: letters in words one could say aloud it needs,
/// and how many times more than any other turn. A price list with post codes: 310 to 82.
const MIN_SPOKEN: usize = 40;
const SPOKEN_MARGIN: f32 = 2.5;
/// The four clockwise turns tried.
const TURNS: [u16; 4] = [0, 90, 180, 270];

/// Clockwise turn (0, 90, 180, 270) that makes the page readable; `None` when it cannot be told
/// (no text, unclear result, or no text recognition on this system). `dpi` is the page's
/// resolution (0: unknown).
pub fn upright_rotation(jpeg: &[u8], dpi: u16) -> Result<Option<u16>, OrientError> {
    upright_reading(jpeg, dpi, false).map(|r| r.turn)
}

/// The turn a page needs and, where the reading gave them, its lines.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reading {
    /// As [`upright_rotation`] returns it.
    pub turn: Option<u16>,
    /// The lines of the page turned by `turn` (as scanned when that is unclear), with boxes in
    /// pixels of the page scaled to at most [`MAX_SIDE`]; `None` without text recognition.
    pub lines: Option<Vec<TextLine>>,
}

/// Like [`upright_rotation`], keeping the lines read in the winning turn: the text of the page
/// comes without a second reading. When the turn is known without reading the page
/// (Tesseract's own orientation detection), the page is read once more only with `text`.
pub fn upright_reading(jpeg: &[u8], dpi: u16, text: bool) -> Result<Reading, OrientError> {
    let reading = decode(jpeg).and_then(|img| by_text(img, dpi, text));
    #[cfg(feature = "faces")]
    if !matches!(&reading, Ok(r) if r.turn.is_some())
        && let Ok(img) = crate::page::decode(jpeg)
        && let Some(turn) = crate::faces::upright(&img)
    {
        // a word or two read on it lie the wrong way: they are of no use
        let lines = reading.ok().and_then(|r| r.lines).filter(|_| turn == 0);
        return Ok(Reading {
            turn: Some(turn),
            lines,
        });
    }
    reading
}

/// The text of a page without dark marks, if there is some to read: pale print, which looks no
/// different from the front shining through. That is mirrored and mostly reads as garbage, so
/// what is read has to look like real words. macOS makes words of it all the same: then the page
/// read in a mirror has more of them. `None` without text or text recognition.
pub fn pale_text(img: GrayImage, dpi: u16) -> Option<Reading> {
    let mirrored = image::imageops::flip_horizontal(&img);
    let r = by_text(img, dpi, true).ok()?;
    let words = words_of(&r);
    if !are_words(&words) {
        return None;
    }
    let other = by_text(mirrored, dpi, true).map_or(0, |r| real_letters(&words_of(&r)));
    (real_letters(&words) > other).then_some(r)
}

fn words_of(r: &Reading) -> Vec<String> {
    let lines = r.lines.iter().flatten();
    lines
        .flat_map(|l| l.words.iter().map(|w| w.text.clone()))
        .collect()
}

/// A word of four letters or more that is written like a real one.
fn is_real(w: &str) -> bool {
    let core = w.trim_matches(|c: char| !c.is_alphanumeric());
    core.chars().count() >= 4 && core.chars().all(char::is_alphabetic) && plausible_chars(w) > 0
}

fn real_letters(words: &[String]) -> usize {
    let real = words.iter().filter(|w| is_real(w));
    real.map(|w| w.chars().count()).sum()
}

/// See [`pale_text`]: at least [`PALE_LETTERS`] letters in real words, which are at least half of
/// what was read.
fn are_words(words: &[String]) -> bool {
    let long = words.iter().filter(|w| w.chars().count() >= 4).count();
    let good = words.iter().filter(|w| is_real(w)).count();
    real_letters(words) >= PALE_LETTERS && good * 2 >= long
}

/// Two or three words.
const PALE_LETTERS: usize = 12;

fn by_text(img: GrayImage, dpi: u16, text: bool) -> Result<Reading, OrientError> {
    #[cfg(target_os = "macos")]
    {
        // Vision reads every turn alike: the direction of its lines tells the turn
        let _ = (dpi, text);
        Ok(match backend::reading(&shrink(img, MAX_SIDE))? {
            Some((turn, lines)) => Reading {
                turn,
                lines: Some(lines),
            },
            None => Reading::default(),
        })
    }
    #[cfg(not(target_os = "macos"))]
    readings(img, dpi, text)
}

/// [`upright_reading`] with Windows OCR or Tesseract on the decoded page.
#[cfg(not(target_os = "macos"))]
fn readings(img: GrayImage, dpi: u16, text: bool) -> Result<Reading, OrientError> {
    // Before shrinking: Tesseract's detection misjudges small print at 1800 px.
    if let Some(turn) = backend::orientation(&img, dpi)? {
        let lines = if text {
            lines_scaled(img, turn, dpi, MAX_SIDE)?
        } else {
            None
        };
        return Ok(Reading {
            turn: Some(turn),
            lines,
        });
    }
    let long = img.width().max(img.height());
    let img = shrink(img, MAX_SIDE);
    let dpi = scaled_dpi(dpi, long, MAX_SIDE);
    let views: Vec<GrayImage> = TURNS.iter().map(|turn| turned(&img, *turn)).collect();
    let Some(read) = backend::words_in(&views, dpi)? else {
        return Ok(Reading::default());
    };
    let words: Vec<Vec<String>> = read
        .iter()
        .map(|lines| {
            lines
                .iter()
                .flat_map(|l| l.words.iter().map(|w| w.text.clone()))
                .collect()
        })
        .collect();
    let turn = decide(&words);
    let shown = TURNS
        .iter()
        .position(|t| *t == turn.unwrap_or(0))
        .unwrap_or(0);
    Ok(Reading {
        turn,
        lines: read.into_iter().nth(shown),
    })
}

/// The turn whose reading (`read`, one list of words per turn in [`TURNS`]) is clearly the best,
/// or `None` when it is not clear or there is too little text to tell.
fn decide(read: &[Vec<String>]) -> Option<u16> {
    let mut scores: Vec<(usize, &[String], u16)> = read
        .iter()
        .map(|w| (score(w), w.as_slice()))
        .zip(TURNS)
        .map(|((s, w), t)| (s, w, t))
        .collect();
    scores.sort_by_key(|s| std::cmp::Reverse(s.0));
    let (best, words, turn) = scores[0];
    let second = scores.get(1).map_or(0, |s| s.0);
    let clear = best as f32 >= MARGIN * second as f32
        || spoken(words) >= MIN_SPOKEN
            && scores[1..]
                .iter()
                .all(|s| spoken(words) as f32 >= SPOKEN_MARGIN * spoken(s.1) as f32);
    (best >= MIN_SCORE && clear && letters(words) >= MIN_LETTERS).then_some(turn)
}

/// The letters in the words one could say aloud. Codes and amounts read upside down nearly as well
/// as upright; words with vowels and consonants in turn hardly come out of that.
fn spoken(words: &[String]) -> usize {
    words
        .iter()
        .filter(|w| plausible_chars(w) > 0)
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
                .chars()
                .collect::<Vec<_>>()
        })
        .filter(|w| w.len() >= 4 && w.iter().all(|c| c.is_alphabetic()))
        .filter(|w| {
            let vowel = |c: &char| "aeiouyäöüáàâéèêëíìîïóòôúùûæøåœ".contains(*c);
            let longest = |v: bool| {
                let runs = w.split(|c| vowel(c) != v);
                runs.map(<[char]>::len).max().unwrap_or(0)
            };
            (1..=3).contains(&longest(true))
                && (1..=4).contains(&longest(false))
                && (0..w.len()).all(|i| w[i] != 'q' || w.get(i + 1) == Some(&'u'))
        })
        .map(|w| w.len())
        .sum()
}

/// The letters in the words that look like real words.
fn letters(words: &[String]) -> usize {
    words
        .iter()
        .filter(|w| plausible_chars(w) > 0)
        .map(|w| w.chars().filter(|c| c.is_alphabetic()).count())
        .sum()
}

/// Letters and digits in the words that look like real words. Text read upside down comes out
/// as short fragments and punctuation, but on pages full of dates and amounts also as many
/// long "words" in which the turned digits stand for letters (6 for g, 1 for l, 0 for o).
fn score(words: &[String]) -> usize {
    words.iter().map(|w| plausible_chars(w)).sum()
}

/// Marks that join the parts of a real word: `E-Mail`, `z.B.`, `14.12.2026`, `1.234,56`,
/// `12/2026`, `info@example.org`.
const JOINERS: &[char] = &['-', '.', ',', '/', ':', '\'', '’', '&', '@', '+', '_'];

/// The letters and digits of `word` if it looks like a real word, else 0. A real word has at
/// least three characters, nearly all of them letters or digits; inside it (marks at its ends
/// do not count) only joining marks, letters and digits not mixed back and forth (`AF-200`,
/// `10kg`, but not `6un0e`), and no capital right after a small letter (`Straße`, `IBAN`, but
/// not `uapuaJ`). A few real words fail the last two (`GmbH`, `MP3-Player`); that costs a page
/// a little score, garbage passing would cost the turn.
fn plausible_chars(word: &str) -> usize {
    let total = word.chars().count();
    let good = word.chars().filter(|c| c.is_alphanumeric()).count();
    if total < 3 || good * 10 < total * 8 {
        return 0;
    }
    let core = word.trim_matches(|c: char| !c.is_alphanumeric());
    if core
        .chars()
        .any(|c| !c.is_alphanumeric() && !JOINERS.contains(&c))
    {
        return 0;
    }
    let kinds: Vec<bool> = core
        .chars()
        .filter(|c| c.is_alphanumeric())
        .map(char::is_numeric)
        .collect();
    let switches = kinds.windows(2).filter(|k| k[0] != k[1]).count();
    let chars: Vec<char> = core.chars().collect();
    let small_then_capital = chars
        .windows(2)
        .any(|c| c[0].is_lowercase() && c[1].is_uppercase());
    if switches > 1 || small_then_capital {
        return 0;
    }
    good
}

#[cfg(test)]
mod tests {
    use super::{decide, plausible_chars, score};

    fn words(w: &[&str]) -> Vec<String> {
        w.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn pale_words_count_and_mirrored_ones_do_not() {
        let are = |t: &str| super::are_words(&t.split(' ').map(String::from).collect::<Vec<_>>());
        assert!(are("Allgemeine Geschäftsbedingungen"));
        assert!(are(
            "I. Geltungsbereich und Vertragsschluss für alle Leistungen"
        ));
        // as read from print shining through
        assert!(!are(
            "r19prwenib9deflÉrb?9D 9ni9ff19pJJA r19erllJTei9_1 9JJß aauJrbaapE1fi9V"
        ));
        assert!(!are("liji bruj 9]Jß"));
        assert!(!are("Seite 2"));
    }

    #[test]
    fn numbers_alone_are_no_evidence() {
        // the only text read: a made-up reference number and a page number, in one turn only
        let read = [
            words(&[]),
            words(&["l"]),
            words(&[]),
            words(&["20260417-0031", "2"]),
        ];
        assert_eq!(decide(&read), None);
        // a few dates and amounts, nothing else
        let read = [
            words(&["14.12.2026", "1.234,56", "12/2026"]),
            words(&[]),
            words(&[]),
            words(&[]),
        ];
        assert_eq!(decide(&read), None);
    }

    /// A price list full of codes and amounts: upside down it reads nearly as well.
    #[test]
    fn real_words_decide_where_codes_and_amounts_read_both_ways() {
        let codes = [
            "H3N", "36H", "50-75", "26.50", "0-25", "HVH", "XVH", "061-4",
        ]
        .repeat(12);
        let upright = [
            &codes[..],
            &["Gewicht", "Stunden", "Zuschlag", "Lieferung"].repeat(3),
        ];
        let turned = [
            &codes[..],
            &["OSZE", "SEIZ", "atpuen", "aqouen", "sntdlns"].repeat(2),
        ];
        let read = |a: &[&str]| words(a);
        let (up, down) = (read(&upright.concat()), read(&turned.concat()));
        assert!((score(&up) as f32) < super::MARGIN * score(&down) as f32);
        let none = || words(&[]);
        assert_eq!(
            decide(&[down.clone(), none(), up.clone(), none()]),
            Some(180)
        );
        assert_eq!(decide(&[up.clone(), none(), down.clone(), none()]), Some(0));
        // without such words, or with as many both ways, it stays open
        let codes = read(&codes);
        assert_eq!(decide(&[codes.clone(), none(), codes, none()]), None);
        assert_eq!(decide(&[up.clone(), none(), up, none()]), None);
    }

    #[test]
    fn a_few_lines_or_one_long_word_decide() {
        let note = words(&[
            "Musterstadt,",
            "14.12.2026",
            "Bitte",
            "bis",
            "Freitag",
            "zurück",
            "senden.",
        ]);
        let junk = words(&["'", "uoj", "Ǝ:"]);
        let read = [words(&[]), junk.clone(), note, junk];
        assert_eq!(decide(&read), Some(180));
        // the side of a business card with only a long web address
        let read = [
            words(&["www.musterwerke-beispiel.example"]),
            words(&[]),
            words(&[]),
            words(&[]),
        ];
        assert_eq!(decide(&read), Some(0));
        // a reference with a few letters only is still a number
        let read = [
            words(&[]),
            words(&["VS-2026041700", "2"]),
            words(&[]),
            words(&[]),
        ];
        assert_eq!(decide(&read), None);
    }

    #[test]
    fn real_words_score_fragments_do_not() {
        let good = words(&["Telefon", "Musterstraße", "12345"]);
        let junk = words(&["'", "uoj", "Ǝ:", "~.", "ʇ"]);
        assert_eq!(score(&good), 7 + 12 + 5);
        assert!(score(&junk) <= 3);
    }

    #[test]
    fn words_of_a_form_count() {
        for (word, chars) in [
            ("RE-2026-0417", 10),
            ("AF-200", 5),
            ("E-Mail", 5),
            ("info@musterwerke.example", 22),
            ("14.12.2026", 8),
            ("89,00", 4),
            ("(Musterstadt)", 11),
            ("Geschäftsführung:", 16),
            ("IBAN", 4),
            ("DE00", 4),
            ("10kg", 4),
            ("Straße", 6),
        ] {
            assert_eq!(plausible_chars(word), chars, "{word}");
        }
    }

    /// Made-up words as Windows OCR reads printed text upside down: turned digits inside words,
    /// capitals at the end, stray marks inside.
    #[test]
    fn words_read_upside_down_do_not_count() {
        for word in [
            "6unueM",
            "uapua610J",
            "6ums!apqpMöD",
            "L6'69E",
            "9aaaA9!A9",
            "HquuD",
            "aa9aaa!aa",
        ] {
            assert_eq!(plausible_chars(word), 0, "{word}");
        }
    }
}

#[cfg(all(test, feature = "faces"))]
mod photo_tests {
    use image::{DynamicImage, ImageFormat, RgbImage, imageops};

    use super::*;

    fn jpeg(img: RgbImage) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(img)
            .write_to(&mut out, ImageFormat::Jpeg)
            .unwrap();
        out.into_inner()
    }

    /// With the photo of `faces::tests::a_photo_is_turned_upright`.
    #[test]
    fn a_photo_without_text_goes_by_its_faces() {
        let Ok(path) = std::env::var("LECTOSCAN_TEST_FACE") else {
            return;
        };
        let img = image::open(path).unwrap().to_rgb8();
        let r = upright_reading(&jpeg(imageops::rotate180(&img)), 300, true).unwrap();
        assert_eq!((r.turn, r.lines), (Some(180), None));
        assert_eq!(upright_rotation(&jpeg(img), 300).unwrap(), Some(0));
    }
}
