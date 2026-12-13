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

/// Characters in words that look like real words: at least three characters, nearly all of them
/// letters or digits. Text read upside down comes out as short fragments and punctuation.
fn score(words: &[String]) -> usize {
    words
        .iter()
        .map(|w| {
            let total = w.chars().count();
            let good = w.chars().filter(|c| c.is_alphanumeric()).count();
            if total >= 3 && good * 10 >= total * 8 {
                good
            } else {
                0
            }
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::score;

    #[test]
    fn real_words_score_fragments_do_not() {
        let good: Vec<String> = ["Telefon", "Musterstraße", "12345"]
            .map(String::from)
            .into();
        let junk: Vec<String> = ["'", "uoj", "Ǝ:", "~.", "ʇ"].map(String::from).into();
        assert_eq!(score(&good), 7 + 12 + 5);
        assert!(score(&junk) <= 3);
    }
}
