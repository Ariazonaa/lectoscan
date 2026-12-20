//! Small fixes on the JPEGs the scanner delivers.

/// At 600 dpi the iX1600 writes the maximum page height into the JPEG frame header (SOF) instead
/// of the real one; viewers then show a large gray area and call the file corrupt. This writes the
/// real `height` (from the image info) into the SOF when the header claims more. Returns whether
/// the JPEG was changed. Never makes the header taller and leaves anything it cannot parse alone.
pub fn fix_jpeg_height(jpeg: &mut [u8], height: u32) -> bool {
    let Ok(height) = u16::try_from(height) else {
        return false;
    };
    if height == 0 || jpeg.get(..2) != Some(&[0xff, 0xd8]) {
        return false;
    }
    let mut i = 2;
    while i + 4 <= jpeg.len() {
        if jpeg[i] != 0xff {
            return false;
        }
        let marker = jpeg[i + 1];
        let len = usize::from(u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]));
        if (0xc0..=0xcf).contains(&marker) && ![0xc4, 0xc8, 0xcc].contains(&marker) {
            let Some(h) = jpeg.get_mut(i + 5..i + 7) else {
                return false;
            };
            let declared = u16::from_be_bytes([h[0], h[1]]);
            if declared <= height {
                return false;
            }
            h.copy_from_slice(&height.to_be_bytes());
            return true;
        }
        if marker == 0xda || len < 2 {
            return false; // scan data reached without a frame header
        }
        i += 2 + len;
    }
    false
}

/// Width and height from the JPEG's frame header (SOF0..SOF3); `None` if there is none.
pub fn jpeg_size(jpeg: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2;
    while i + 9 <= jpeg.len() {
        if jpeg[i] != 0xff {
            return None;
        }
        let marker = jpeg[i + 1];
        let len = usize::from(u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]));
        if (0xc0..=0xc3).contains(&marker) {
            let h = u16::from_be_bytes([jpeg[i + 5], jpeg[i + 6]]);
            let w = u16::from_be_bytes([jpeg[i + 7], jpeg[i + 8]]);
            return (w > 0 && h > 0).then_some((w.into(), h.into()));
        }
        if len < 2 {
            return None;
        }
        i += 2 + len;
    }
    None
}

#[cfg(test)]
mod tests {

    #[test]
    fn jpeg_size_reads_the_frame_header() {
        let mut j = vec![0xff, 0xd8, 0xff, 0xe0, 0x00, 0x04, 0, 0];
        j.extend_from_slice(&[0xff, 0xc0, 0x00, 0x11, 0x08, 0x03, 0x40, 0x0a, 0x30]);
        j.extend_from_slice(&[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1, 0xff, 0xd9]);
        assert_eq!(jpeg_size(&j), Some((0x0a30, 0x0340)));
        assert_eq!(jpeg_size(&[0xff, 0xd8, 0xff, 0xe0]), None);
        assert_eq!(jpeg_size(&[]), None);
    }
    use super::*;

    /// SOI, an APP0 segment, DRI, SOF0 with the given height, then some scan data and EOI.
    fn jpeg(height: u16) -> Vec<u8> {
        let mut j = vec![0xff, 0xd8];
        j.extend_from_slice(&[0xff, 0xe0, 0x00, 0x06, b'J', b'F', b'I', b'F']);
        j.extend_from_slice(&[0xff, 0xdd, 0x00, 0x04, 0x01, 0x46]);
        j.extend_from_slice(&[0xff, 0xc0, 0x00, 0x11, 0x08]);
        j.extend_from_slice(&height.to_be_bytes());
        j.extend_from_slice(&5216u16.to_be_bytes());
        j.extend_from_slice(&[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        j.extend_from_slice(&[0xff, 0xda, 0x00, 0x02, 0x12, 0x34, 0xff, 0xd9]);
        j
    }

    fn sof_height(j: &[u8]) -> u16 {
        let i = j.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
        u16::from_be_bytes([j[i + 5], j[i + 6]])
    }

    #[test]
    fn too_tall_header_is_cut_to_the_real_height() {
        let mut j = jpeg(8912);
        assert!(fix_jpeg_height(&mut j, 1624));
        assert_eq!(sof_height(&j), 1624);
        assert_eq!(
            j.len(),
            jpeg(8912).len(),
            "only the two height bytes change"
        );
    }

    #[test]
    fn correct_header_is_left_alone() {
        let mut j = jpeg(832);
        assert!(!fix_jpeg_height(&mut j, 832));
        assert_eq!(j, jpeg(832));
    }

    #[test]
    fn never_makes_the_header_taller_or_zero() {
        let mut j = jpeg(800);
        assert!(!fix_jpeg_height(&mut j, 900));
        assert!(!fix_jpeg_height(&mut j, 0));
        assert_eq!(sof_height(&j), 800);
    }

    #[test]
    fn garbage_is_left_alone() {
        let mut j = vec![1, 2, 3];
        assert!(!fix_jpeg_height(&mut j, 10));
        assert_eq!(j, vec![1, 2, 3]);
    }
}
