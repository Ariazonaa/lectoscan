//! Which way up a page is, found by reading its text.
//!
//! The page is read in all four orientations; the one in which the most plausible words are
//! recognised wins. Only the needed rotation is returned: the JPEG stays as it is and the turn is
//! applied for display and in the PDF (`/Rotate`). Windows uses its built-in OCR (the user's
//! profile languages). Other systems use the `tesseract` program if it is installed: first its
//! own orientation detection, which is several times quicker, and the four readings only when
//! that is unsure (little text). Without Tesseract pages are not turned. The recognition itself
//! lives in [`crate::ocr`].

use image::GrayImage;

use crate::ocr::{backend, decode, scaled_dpi, shrink, turned};

/// Why a page could not be read (the same as for the text layer).
pub use crate::ocr::OcrError as OrientError;

/// Longest side handed to the OCR: enough for print at 150 dpi, quick to read.
const MAX_SIDE: u32 = 1800;
/// The winner needs at least this many characters in plausible words…
const MIN_SCORE: usize = 12;
/// …and this many times the score of the runner-up.
const MARGIN: f32 = 1.5;
/// The four clockwise turns tried.
const TURNS: [u16; 4] = [0, 90, 180, 270];

/// Clockwise turn (0, 90, 180, 270) that makes the page readable; `None` when it cannot be told
/// (no text, unclear result, or no text recognition on this system). `dpi` is the page's
/// resolution (0: unknown).
pub fn upright_rotation(jpeg: &[u8], dpi: u16) -> Result<Option<u16>, OrientError> {
    let img = decode(jpeg)?;
    // Before shrinking: Tesseract's detection misjudges small print at 1800 px.
    if let Some(turn) = backend::orientation(&img, dpi)? {
        return Ok(Some(turn));
    }
    let long = img.width().max(img.height());
    let img = shrink(img, MAX_SIDE);
    let dpi = scaled_dpi(dpi, long, MAX_SIDE);
    let views: Vec<GrayImage> = TURNS.iter().map(|turn| turned(&img, *turn)).collect();
    let Some(read) = backend::words_in(&views, dpi)? else {
        return Ok(None);
    };
    let mut scores: Vec<(usize, u16)> = read.iter().map(|w| score(w)).zip(TURNS).collect();
    scores.sort_by_key(|s| std::cmp::Reverse(s.0));
    let (best, turn) = scores[0];
    let second = scores[1].0;
    if best >= MIN_SCORE && best as f32 >= MARGIN * second as f32 {
        Ok(Some(turn))
    } else {
        Ok(None)
    }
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
    use super::{plausible_chars, score};

    fn words(w: &[&str]) -> Vec<String> {
        w.iter().map(|s| s.to_string()).collect()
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
