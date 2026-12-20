//! Recognised lines as rows of words with their place, for the readers of receipts and business
//! cards: the recognition's lines either joined where they stand side by side (a receipt's label
//! and its amount) or split where a wide gap separates columns (a card's name and its contact
//! block).

use crate::ocr::{TextLine, TextWord};

/// Words on one row, left to right, with the box around them (pixels of the upright page).
#[derive(Debug, Clone)]
pub(crate) struct Row {
    pub words: Vec<String>,
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    /// Median height of its words.
    pub height: f32,
    /// Which page of a document the row is on (0: the first).
    pub page: usize,
}

impl Row {
    pub fn text(&self) -> String {
        self.words.join(" ")
    }

    /// How much of the lower of the two this row shares in height with `o`.
    fn v_overlap(&self, o: &Row) -> f32 {
        let common = self.bottom.min(o.bottom) - self.top.max(o.top);
        common / (self.bottom - self.top).min(o.bottom - o.top).max(1.0)
    }
}

/// A gap wider than this many word heights splits a line into columns.
const COLUMN_GAP: f32 = 1.8;

fn median(mut v: Vec<f32>) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f32::total_cmp);
    v[v.len() / 2]
}

fn row_of(words: &[&TextWord], page: usize) -> Row {
    Row {
        words: words.iter().map(|w| w.text.trim().to_owned()).collect(),
        left: words.iter().map(|w| w.left).fold(f32::MAX, f32::min),
        top: words.iter().map(|w| w.top).fold(f32::MAX, f32::min),
        right: words
            .iter()
            .map(|w| w.left + w.width)
            .fold(f32::MIN, f32::max),
        bottom: words
            .iter()
            .map(|w| w.top + w.height)
            .fold(f32::MIN, f32::max),
        height: median(words.iter().map(|w| w.height).collect()).max(1.0),
        page,
    }
}

/// The usable words of `line`, left to right.
fn words_of(line: &TextLine) -> Vec<&TextWord> {
    let mut words: Vec<&TextWord> = line
        .words
        .iter()
        .filter(|w| !w.text.trim().is_empty() && w.height > 0.0 && w.width > 0.0)
        .collect();
    words.sort_by(|a, b| a.left.total_cmp(&b.left));
    words
}

/// Each line of each page split where a wide gap separates columns, top to bottom per page.
pub(crate) fn split_rows(pages: &[&[TextLine]]) -> Vec<Row> {
    let mut out = Vec::new();
    for (page, lines) in pages.iter().enumerate() {
        let mut rows = Vec::new();
        for line in *lines {
            let words = words_of(line);
            if words.is_empty() {
                continue;
            }
            let h = median(words.iter().map(|w| w.height).collect()).max(1.0);
            let mut cur: Vec<&TextWord> = Vec::new();
            for w in words {
                if let Some(last) = cur.last()
                    && w.left - (last.left + last.width) > COLUMN_GAP * h
                {
                    rows.push(row_of(&cur, page));
                    cur.clear();
                }
                cur.push(w);
            }
            if !cur.is_empty() {
                rows.push(row_of(&cur, page));
            }
        }
        rows.sort_by(|a, b| a.top.total_cmp(&b.top).then(a.left.total_cmp(&b.left)));
        out.extend(rows);
    }
    out
}

/// The lines of each page with the lines that stand side by side on the same height joined
/// into one row (a label on the left, its amount on the right), top to bottom per page.
pub(crate) fn joined_rows(pages: &[&[TextLine]]) -> Vec<Row> {
    let mut out = Vec::new();
    for (page, lines) in pages.iter().enumerate() {
        let mut parts: Vec<Row> = lines
            .iter()
            .map(words_of)
            .filter(|w| !w.is_empty())
            .map(|w| row_of(&w, page))
            .collect();
        parts.sort_by(|a, b| a.top.total_cmp(&b.top).then(a.left.total_cmp(&b.left)));
        let mut rows: Vec<Row> = Vec::new();
        for p in parts {
            let beside = rows.iter_mut().rev().take(4).find(|r| {
                r.v_overlap(&p) > 0.5 && (p.left >= r.right - 1.0 || p.right <= r.left + 1.0)
            });
            match beside {
                Some(r) => {
                    if p.left >= r.right - 1.0 {
                        r.words.extend(p.words);
                    } else {
                        let mut words = p.words;
                        words.append(&mut r.words);
                        r.words = words;
                    }
                    r.left = r.left.min(p.left);
                    r.right = r.right.max(p.right);
                    r.top = r.top.min(p.top);
                    r.bottom = r.bottom.max(p.bottom);
                    r.height = r.height.max(p.height);
                }
                None => rows.push(p),
            }
        }
        out.extend(rows);
    }
    out
}

/// Made-up recognised lines for tests: each `(y, height, text)` becomes one line whose words
/// stand where their characters are, at 0.6 heights per character (runs of spaces make gaps).
#[cfg(test)]
pub(crate) fn lines(rows: &[(f32, f32, &str)]) -> Vec<TextLine> {
    rows.iter()
        .map(|(y, h, text)| {
            let cw = h * 0.6;
            let mut words = Vec::new();
            let mut start = None;
            let chars: Vec<char> = text.chars().collect();
            for i in 0..=chars.len() {
                let space = i == chars.len() || chars[i] == ' ';
                match (start, space) {
                    (None, false) => start = Some(i),
                    (Some(s), true) => {
                        words.push(TextWord {
                            text: chars[s..i].iter().collect(),
                            left: 20.0 + s as f32 * cw,
                            top: *y,
                            width: (i - s) as f32 * cw,
                            height: *h,
                        });
                        start = None;
                    }
                    _ => {}
                }
            }
            TextLine { words }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn side_by_side_lines_join_and_columns_split() {
        let mut l = lines(&[(10.0, 10.0, "SUMME EUR"), (30.0, 10.0, "Karte")]);
        // the amount as a line of its own on the right, on the height of "SUMME EUR"
        l.push(TextLine {
            words: vec![TextWord {
                text: "18,50".into(),
                left: 300.0,
                top: 11.0,
                width: 30.0,
                height: 10.0,
            }],
        });
        let rows = joined_rows(&[&l]);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].text(), "SUMME EUR 18,50");
        let split = split_rows(&[&lines(&[(
            10.0,
            10.0,
            "Lena Beispiel          Telefon 0123",
        )])]);
        assert_eq!(split.len(), 2);
        assert_eq!(split[1].text(), "Telefon 0123");
    }
}
