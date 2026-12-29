//! The page number printed on a page ("Seite 2 von 3", "Page 2 of 3", "2/3", "- 2 -"), for
//! telling where a stack of letters goes from one document to the next.
//!
//! A wrong number would tear a document apart, so only what can hardly be anything else counts:
//! the word for page with a number and a total anywhere, everything shorter only in the top or
//! bottom margin and with nothing else in its line. Two different numbers on one page say nothing.

use crate::ocr::TextLine;

/// A page number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageNo {
    /// Counted from 1.
    pub n: u32,
    /// How many pages the document has, if it says so.
    pub of: Option<u32>,
}

/// The most pages a document of a feeder scan may say it has.
const MOST: u32 = 500;
/// Margins reach this share of the page's text height in from its first and last line.
const MARGIN: f32 = 0.12;

/// The page number in the recognised `lines` of an upright page.
pub fn page_number(lines: &[TextLine]) -> Option<PageNo> {
    let ends = |l: &TextLine| {
        let top = l.words.iter().map(|w| w.top).fold(f32::MAX, f32::min);
        let bottom = l.words.iter().map(|w| w.top + w.height).fold(0.0, f32::max);
        (top, bottom)
    };
    let first = lines.iter().map(|l| ends(l).0).fold(f32::MAX, f32::min);
    let last = lines.iter().map(|l| ends(l).1).fold(0.0, f32::max);
    let margin = (last - first) * MARGIN;
    let mut found: Option<PageNo> = None;
    for line in lines.iter().filter(|l| !l.words.is_empty()) {
        let (top, bottom) = ends(line);
        let outside = bottom <= first + margin || top >= last - margin;
        let words: Vec<String> = line.words.iter().map(|w| w.text.to_lowercase()).collect();
        let Some(no) = in_line(&words, outside) else {
            continue;
        };
        found = match found {
            None => Some(no),
            Some(f) if f.n == no.n => Some(PageNo {
                n: f.n,
                of: f.of.or(no.of),
            }),
            Some(_) => return None,
        };
    }
    found
}

/// The page number in the words of one line; `outside`: it is in a margin.
fn in_line(words: &[String], outside: bool) -> Option<PageNo> {
    let parts: Vec<Part> = words.iter().flat_map(|w| split(w)).collect();
    for i in 0..parts.len() {
        if parts[i] != Part::Page {
            continue;
        }
        match parts[i + 1..] {
            [Part::Number(n), Part::Of, Part::Number(of), ..] => return valid(n, Some(of)),
            // "Seite 2" and the like, not "siehe Seite 2 des Vertrags"
            [Part::Number(n)] if outside && i == 0 => return valid(n, None),
            _ => {}
        }
    }
    if !outside {
        return None;
    }
    match parts[..] {
        [Part::Number(n), Part::Of, Part::Number(of)] => valid(n, Some(of)),
        [Part::Dash, Part::Number(n), Part::Dash] => valid(n, None),
        _ => None,
    }
}

fn valid(n: u32, of: Option<u32>) -> Option<PageNo> {
    ((1..=MOST).contains(&n) && of.is_none_or(|of| (n..=MOST).contains(&of)))
        .then_some(PageNo { n, of })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    /// The word for page.
    Page,
    Of,
    Number(u32),
    Dash,
    Other,
}

/// A word in its parts: "2/3" is three, "Seite:" one, "3." a number.
fn split(word: &str) -> Vec<Part> {
    let mut out = Vec::new();
    for piece in word.split_inclusive(['/', '|']) {
        let (text, slash) = match piece.strip_suffix(['/', '|']) {
            Some(t) => (t, true),
            None => (piece, false),
        };
        let core =
            text.trim_matches(|c: char| matches!(c, '.' | ',' | ':' | '(' | ')' | '[' | ']'));
        if !core.is_empty() {
            out.push(match core {
                "seite" | "blatt" | "page" | "página" | "pagina" | "pág" | "pag" => Part::Page,
                "von" | "of" | "sur" | "de" | "di" => Part::Of,
                "-" | "–" | "—" => Part::Dash,
                // a year or an amount is no page number
                n if n.len() <= 3 && n.bytes().all(|b| b.is_ascii_digit()) => {
                    n.parse().map_or(Part::Other, Part::Number)
                }
                _ => Part::Other,
            });
        }
        if slash {
            out.push(Part::Of);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr::TextWord;

    /// Lines of text from top to bottom, evenly spaced.
    fn page(lines: &[&str]) -> Vec<TextLine> {
        let line = |(i, text): (usize, &&str)| TextLine {
            words: text
                .split(' ')
                .enumerate()
                .map(|(k, w)| TextWord {
                    text: w.to_owned(),
                    left: k as f32 * 80.0,
                    top: i as f32 * 50.0,
                    width: 70.0,
                    height: 20.0,
                })
                .collect(),
        };
        lines.iter().enumerate().map(line).collect()
    }

    fn of(line: &str) -> Option<(u32, Option<u32>)> {
        let mut lines = vec!["Musterwerke GmbH"; 1];
        lines.extend(["Vielen Dank für Ihre Nachricht"; 20]);
        lines.push(line);
        page_number(&page(&lines)).map(|p| (p.n, p.of))
    }

    #[test]
    fn page_numbers_as_letters_print_them() {
        for (text, want) in [
            ("Seite 2 von 3", (2, Some(3))),
            ("Seite: 1/4", (1, Some(4))),
            ("Seite 1 / 4", (1, Some(4))),
            ("Rechnung Nr. 4711 Seite 1 von 2", (1, Some(2))),
            ("Page 10 of 12", (10, Some(12))),
            ("Page 2 sur 3", (2, Some(3))),
            ("Página 2 de 3", (2, Some(3))),
            ("Pagina 2 di 3", (2, Some(3))),
            ("2/3", (2, Some(3))),
            ("Seite 2", (2, None)),
            ("- 2 -", (2, None)),
        ] {
            assert_eq!(of(text), Some(want), "{text}");
        }
    }

    #[test]
    fn other_numbers_are_none() {
        for text in [
            "siehe Seite 2 des Vertrags",
            "am 24/12 geschlossen",
            "12/2026",
            "3/2",
            "2026",
            "2",
            "Seite 0 von 3",
            "Seite 2 von 900",
            "Konto - 200 - gesperrt",
        ] {
            assert_eq!(of(text), None, "{text}");
        }
        // in the middle of the text only with the word and the total
        let mut lines = vec!["Musterwerke GmbH dankt"; 21];
        lines[10] = "2/3";
        assert_eq!(page_number(&page(&lines)), None);
        lines[10] = "Seite 2 von 3";
        assert_eq!(page_number(&page(&lines)).map(|p| p.n), Some(2));
        // two that differ
        lines[20] = "Seite 1 von 3";
        assert_eq!(page_number(&page(&lines)), None);
        assert_eq!(page_number(&[]), None);
    }
}
