//! A tiny TrueType font without visible glyphs for the invisible text layer, built in code (our
//! own, no third-party font data).
//!
//! It has two glyphs, both [`ADVANCE`] wide: an empty `.notdef`, and glyph 1, to which the PDF
//! maps every character code (as Tesseract and OCRmyPDF do: some viewers dislike glyph 0). Glyph
//! 1 is a single line from the bottom left to the top right of its cell: it encloses no area, so
//! even drawn it would show nothing, but it gives the glyph a bounding box. Viewers take a
//! character's selection box from it (PDFium, the engine of Chrome and Edge, finds no text at all
//! on turned pages without one). Ascender and descender are Helvetica's ([`ASCENT`],
//! [`DESCENT`]), so a selection covers the same height as with the standard font used before.
//! The `cmap` table maps nothing: the PDF chooses glyphs through its CIDToGIDMap, and the text
//! comes back through its ToUnicode map.

/// Units per em; with 1000 the font's numbers are the PDF's glyph space units.
const UNITS_PER_EM: u16 = 1000;
/// Advance width of both glyphs, in 1/1000 of the font size.
pub(crate) const ADVANCE: u16 = 500;
/// Ascender and descender (Helvetica's, from its AFM), in 1/1000 of the font size.
pub(crate) const ASCENT: i16 = 718;
pub(crate) const DESCENT: i16 = 207;
/// The font's name in the PDF and in its `name` table.
pub(crate) const NAME: &str = "GlyphLessFont";

fn u16s(out: &mut Vec<u8>, values: &[u16]) {
    for v in values {
        out.extend_from_slice(&v.to_be_bytes());
    }
}

fn i16s(out: &mut Vec<u8>, values: &[i16]) {
    for v in values {
        out.extend_from_slice(&v.to_be_bytes());
    }
}

/// The TrueType checksum: the sum of the big-endian 32-bit words, the end padded with zeros.
fn checksum(data: &[u8]) -> u32 {
    data.chunks(4)
        .map(|c| {
            let mut w = [0u8; 4];
            w[..c.len()].copy_from_slice(c);
            u32::from_be_bytes(w)
        })
        .fold(0u32, u32::wrapping_add)
}

fn head() -> Vec<u8> {
    let mut t = Vec::with_capacity(54);
    u16s(&mut t, &[1, 0, 1, 0]); // version 1.0, font revision 1.0
    t.extend_from_slice(&[0; 4]); // checkSumAdjustment, set once the whole font is known
    t.extend_from_slice(&0x5f0f_3cf5u32.to_be_bytes()); // magic number
    // flags: baseline at y=0, left sidebearing at x=0, integer scaling
    u16s(&mut t, &[0x000b, UNITS_PER_EM]);
    t.extend_from_slice(&[0; 16]); // created and modified: left at the epoch, so builds match
    i16s(&mut t, &[0, -DESCENT, ADVANCE as i16, ASCENT]); // bounding box
    // mac style, smallest readable size, direction hint, short loca, glyph data format
    i16s(&mut t, &[0, 8, 2, 0, 0]);
    t
}

fn hhea() -> Vec<u8> {
    let mut t = Vec::with_capacity(36);
    u16s(&mut t, &[1, 0]); // version 1.0
    i16s(&mut t, &[ASCENT, -DESCENT, 0]); // ascender, descender, line gap
    u16s(&mut t, &[ADVANCE]); // widest advance
    // min left and right sidebearing, max extent, caret slope rise and run, caret offset, four
    // reserved, metric data format
    i16s(&mut t, &[0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
    u16s(&mut t, &[2]); // advance widths for both glyphs
    t
}

fn maxp() -> Vec<u8> {
    let mut t = Vec::with_capacity(32);
    u16s(&mut t, &[1, 0, 2]); // version 1.0 (TrueType outlines), two glyphs
    // points, contours, composite points and contours, zones (2, the usual value), twilight
    // points, storage, function and instruction definitions, stack, instruction size, component
    // elements and depth
    u16s(&mut t, &[2, 1, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0]);
    t
}

fn os2() -> Vec<u8> {
    let mut t = Vec::with_capacity(96);
    // version 4, average width, weight regular, width normal, embedding: installable (no
    // restriction, as PDF/A asks for legally embeddable fonts)
    u16s(&mut t, &[4, ADVANCE, 400, 5, 0]);
    // sub- and superscript size and offset, strikeout size and position, family class
    i16s(&mut t, &[650, 600, 0, 75, 650, 600, 0, 350, 50, 300, 0]);
    t.extend_from_slice(&[0; 10]); // PANOSE: any
    t.extend_from_slice(&[0; 16]); // Unicode ranges: none (the cmap maps nothing)
    t.extend_from_slice(b"NONE"); // vendor
    // selection: regular; first and last character: none mapped
    u16s(&mut t, &[0x0040, 0xffff, 0xffff]);
    i16s(&mut t, &[ASCENT, -DESCENT, 0]); // typographic ascender, descender, line gap
    u16s(&mut t, &[ASCENT as u16, DESCENT as u16]); // Windows ascent and descent
    t.extend_from_slice(&[0; 8]); // code page ranges: none
    // x height, cap height, default and break character, context
    i16s(&mut t, &[500, ASCENT, 0, 32, 0]);
    t
}

fn hmtx() -> Vec<u8> {
    let mut t = Vec::with_capacity(8);
    u16s(&mut t, &[ADVANCE, 0, ADVANCE, 0]); // advance and left sidebearing per glyph
    t
}

/// A character map that maps no character: one format 4 subtable for Windows Unicode with only
/// the closing segment.
fn cmap() -> Vec<u8> {
    let mut t = Vec::with_capacity(36);
    u16s(&mut t, &[0, 1]); // version, one subtable
    u16s(&mut t, &[3, 1, 0, 12]); // Windows, Unicode BMP, offset 12
    // format 4, length 24, language, segment count 1 (×2), search range, entry selector, range
    // shift, end code, reserved, start code, delta, range offset
    u16s(&mut t, &[4, 24, 0, 2, 2, 0, 0, 0xffff, 0, 0xffff, 1, 0]);
    t
}

/// The glyph data: `.notdef` has none; glyph 1 is one contour of two points on the curve, from
/// (0, -descent) to (advance, ascent).
fn glyf() -> Vec<u8> {
    let mut t = Vec::with_capacity(24);
    i16s(&mut t, &[1, 0, -DESCENT, ADVANCE as i16, ASCENT]); // one contour, bounding box
    u16s(&mut t, &[1, 0]); // last point of the contour, no instructions
    t.extend_from_slice(&[1, 1]); // flags: on the curve, coordinates as 16-bit deltas
    i16s(&mut t, &[0, ADVANCE as i16]); // x deltas
    i16s(&mut t, &[-DESCENT, ASCENT + DESCENT]); // y deltas
    t
}

/// Where each glyph starts in the glyph data, and where the last ends (short format: offsets / 2).
fn loca() -> Vec<u8> {
    let mut t = Vec::with_capacity(6);
    u16s(&mut t, &[0, 0, glyf().len() as u16 / 2]);
    t
}

fn name() -> Vec<u8> {
    let strings: [(u16, &str); 4] = [(1, NAME), (2, "Regular"), (4, NAME), (6, NAME)];
    let mut storage: Vec<u8> = Vec::new();
    let mut records: Vec<u8> = Vec::new();
    for (id, s) in strings {
        let bytes: Vec<u8> = s.encode_utf16().flat_map(u16::to_be_bytes).collect();
        // Windows, Unicode BMP, US English, name ID, length, offset
        u16s(
            &mut records,
            &[3, 1, 0x0409, id, bytes.len() as u16, storage.len() as u16],
        );
        storage.extend_from_slice(&bytes);
    }
    let mut t = Vec::new();
    u16s(&mut t, &[0, strings.len() as u16, 6 + records.len() as u16]);
    t.extend_from_slice(&records);
    t.extend_from_slice(&storage);
    t
}

fn post() -> Vec<u8> {
    let mut t = Vec::with_capacity(32);
    u16s(&mut t, &[3, 0, 0, 0]); // version 3.0 (no glyph names), italic angle 0
    i16s(&mut t, &[-100, 50]); // underline position and thickness
    t.extend_from_slice(&1u32.to_be_bytes()); // fixed pitch
    t.extend_from_slice(&[0; 16]); // memory hints
    t
}

/// The font program: a TrueType file of a few hundred bytes, the same every time.
pub(crate) fn font() -> Vec<u8> {
    // tables in the order of their tags, as the table directory requires
    let tables: [(&[u8; 4], Vec<u8>); 10] = [
        (b"OS/2", os2()),
        (b"cmap", cmap()),
        (b"glyf", glyf()),
        (b"head", head()),
        (b"hhea", hhea()),
        (b"hmtx", hmtx()),
        (b"loca", loca()),
        (b"maxp", maxp()),
        (b"name", name()),
        (b"post", post()),
    ];
    let count = tables.len() as u16;
    // search range: the largest power of two not above the table count, times 16
    let power = 1u16 << (15 - count.leading_zeros() as u16);
    let mut out = Vec::new();
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // TrueType outlines
    u16s(
        &mut out,
        &[
            count,
            power * 16,
            power.trailing_zeros() as u16,
            (count - power) * 16,
        ],
    );
    let mut offset = 12 + 16 * tables.len();
    let mut head_at = 0;
    for (tag, data) in &tables {
        out.extend_from_slice(*tag);
        out.extend_from_slice(&checksum(data).to_be_bytes());
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        if *tag == b"head" {
            head_at = offset;
        }
        offset += data.len().next_multiple_of(4);
    }
    for (_, data) in &tables {
        out.extend_from_slice(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    let adjust = 0xb1b0_afbau32.wrapping_sub(checksum(&out));
    out[head_at + 8..head_at + 12].copy_from_slice(&adjust.to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn be16(d: &[u8], at: usize) -> u16 {
        u16::from_be_bytes([d[at], d[at + 1]])
    }

    fn be32(d: &[u8], at: usize) -> u32 {
        u32::from_be_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
    }

    /// The tables of `font` as (tag, data), checking each checksum on the way.
    fn tables(font: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
        let count = usize::from(be16(font, 4));
        (0..count)
            .map(|i| {
                let e = 12 + 16 * i;
                let tag: [u8; 4] = font[e..e + 4].try_into().unwrap();
                let (sum, at, len) = (
                    be32(font, e + 4),
                    be32(font, e + 8) as usize,
                    be32(font, e + 12) as usize,
                );
                assert_eq!(at % 4, 0, "{tag:?} aligned");
                let data = font[at..at + len].to_vec();
                if &tag != b"head" {
                    assert_eq!(checksum(&data), sum, "checksum of {tag:?}");
                }
                (tag, data)
            })
            .collect()
    }

    #[test]
    fn the_font_is_tiny_and_well_formed() {
        let f = font();
        assert!(f.len() < 1024, "{} bytes", f.len());
        assert_eq!(f, font(), "the same every time");
        assert_eq!(be32(&f, 0), 0x0001_0000);
        let t = tables(&f);
        let tags: Vec<[u8; 4]> = t.iter().map(|(tag, _)| *tag).collect();
        let mut sorted = tags.clone();
        sorted.sort();
        assert_eq!(tags, sorted, "directory in tag order");
        // the whole file sums to the magic value
        assert_eq!(checksum(&f), 0xb1b0_afba);
        let get = |tag: &[u8; 4]| t.iter().find(|(x, _)| x == tag).unwrap().1.clone();
        let head = get(b"head");
        assert_eq!((head.len(), be32(&head, 12)), (54, 0x5f0f_3cf5));
        assert_eq!(be16(&head, 18), UNITS_PER_EM);
        assert_eq!((get(b"hhea").len(), get(b"maxp").len()), (36, 32));
        assert_eq!(be16(&get(b"maxp"), 4), 2, "two glyphs");
        assert_eq!(be16(&get(b"hhea"), 34), 2, "two advance widths");
        assert_eq!(get(b"hmtx"), [1, 244, 0, 0, 1, 244, 0, 0], "500 wide");
        assert_eq!(get(b"OS/2").len(), 96);
        assert_eq!(get(b"post").len(), 32);
        assert_eq!(get(b"glyf").len(), 24);
        assert_eq!(get(b"loca"), [0, 0, 0, 0, 0, 12]);
    }

    #[test]
    fn a_font_parser_reads_it() {
        let f = font();
        let font = ab_glyph::FontRef::try_from_slice(&f).unwrap();
        use ab_glyph::Font;
        assert_eq!(font.glyph_count(), 2);
        assert_eq!(font.units_per_em(), Some(1000.0));
        assert_eq!(font.ascent_unscaled(), f32::from(ASCENT));
        assert_eq!(font.descent_unscaled(), -f32::from(DESCENT));
        let one = ab_glyph::GlyphId(1);
        assert_eq!(font.h_advance_unscaled(one), f32::from(ADVANCE));
        // glyph 1: a line across its cell, nothing to fill
        let outline = font.outline(one).unwrap();
        let b = outline.bounds;
        // ab_glyph's outline bounds keep font units but swap the y ends: min.y is the top
        assert_eq!(
            (b.min.x, b.max.y, b.max.x, b.min.y),
            (
                0.0,
                -f32::from(DESCENT),
                f32::from(ADVANCE),
                f32::from(ASCENT)
            )
        );
        assert!(
            outline
                .curves
                .iter()
                .all(|c| matches!(c, ab_glyph::OutlineCurve::Line(..))),
            "straight lines only"
        );
        assert!(
            font.outline(ab_glyph::GlyphId(0)).is_none(),
            ".notdef is empty"
        );
    }
}
