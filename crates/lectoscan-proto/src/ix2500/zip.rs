//! The small ZIP archives of the iX2500's profile calls: `POST profiles/` uploads one, `GET
//! profiles` answers with one (snapctl `docs/protocol.md` sections 7.2 and 7.3).
//!
//! Written like `java.util.zip.ZipOutputStream` writes them, as the protocol asks: deflated
//! entries, general purpose flags 0x0808 (data descriptor, UTF-8 names), sizes and CRC in the
//! data descriptor and the central directory. Adapted from snapctl `src/protocol/zip.rs` (MIT,
//! commit `5153f31`); reading takes stored and deflated entries and checks size and CRC.

use miniz_oxide::deflate::compress_to_vec;
use miniz_oxide::inflate::decompress_to_vec_with_limit;

const LOC_SIG: u32 = 0x0403_4b50;
const EXT_SIG: u32 = 0x0807_4b50;
const CEN_SIG: u32 = 0x0201_4b50;
const END_SIG: u32 = 0x0605_4b50;
const VERSION_DEFLATE: u16 = 20;
const FLAGS: u16 = 0x0808;
const METHOD_STORED: u16 = 0;
const METHOD_DEFLATE: u16 = 8;
const DEFLATE_LEVEL: u8 = 6;
/// Decoded bytes one archive may hold: the profile lists are a few kilobytes.
pub const MAX_DECODED: usize = 4 << 20;

/// One file of an archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Its name, e.g. `profile.json`.
    pub name: String,
    /// Its content.
    pub data: Vec<u8>,
}

/// An MS-DOS time and date as ZIP headers carry them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DosTime {
    /// Hours << 11 | minutes << 5 | seconds / 2.
    pub time: u16,
    /// (year - 1980) << 9 | month << 5 | day.
    pub date: u16,
}

impl DosTime {
    /// From local calendar fields; years before 1980 become 1980-01-01.
    pub fn new(year: i32, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> DosTime {
        if year < 1980 {
            return DosTime {
                time: 0,
                date: (1 << 5) | 1,
            };
        }
        let y = (year - 1980).min(127) as u16;
        DosTime {
            time: (u16::from(hour) << 11) | (u16::from(minute) << 5) | u16::from(second / 2),
            date: (y << 9) | (u16::from(month) << 5) | u16::from(day),
        }
    }
}

/// CRC-32 (IEEE, as ZIP uses it).
pub fn crc32(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for &b in data {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
    }
    !c
}

fn put16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

/// Writes `entries` in this order. `None` when an entry or the archive is beyond the 32-bit
/// fields (never for profile lists).
pub fn write(entries: &[Entry], when: DosTime) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    let count = u16::try_from(entries.len()).ok()?;
    for e in entries {
        let name = e.name.as_bytes();
        let name_len = u16::try_from(name.len()).ok()?;
        let offset = u32::try_from(out.len()).ok()?;
        let crc = crc32(&e.data);
        let packed = compress_to_vec(&e.data, DEFLATE_LEVEL);
        let csize = u32::try_from(packed.len()).ok()?;
        let size = u32::try_from(e.data.len()).ok()?;

        put32(&mut out, LOC_SIG);
        put16(&mut out, VERSION_DEFLATE);
        put16(&mut out, FLAGS);
        put16(&mut out, METHOD_DEFLATE);
        put16(&mut out, when.time);
        put16(&mut out, when.date);
        put32(&mut out, 0); // CRC, compressed size and size follow in the data descriptor
        put32(&mut out, 0);
        put32(&mut out, 0);
        put16(&mut out, name_len);
        put16(&mut out, 0);
        out.extend_from_slice(name);
        out.extend_from_slice(&packed);
        put32(&mut out, EXT_SIG);
        put32(&mut out, crc);
        put32(&mut out, csize);
        put32(&mut out, size);

        put32(&mut central, CEN_SIG);
        put16(&mut central, VERSION_DEFLATE);
        put16(&mut central, VERSION_DEFLATE);
        put16(&mut central, FLAGS);
        put16(&mut central, METHOD_DEFLATE);
        put16(&mut central, when.time);
        put16(&mut central, when.date);
        put32(&mut central, crc);
        put32(&mut central, csize);
        put32(&mut central, size);
        put16(&mut central, name_len);
        put16(&mut central, 0); // extra
        put16(&mut central, 0); // comment
        put16(&mut central, 0); // disk
        put16(&mut central, 0); // internal attributes
        put32(&mut central, 0); // external attributes
        put32(&mut central, offset);
        central.extend_from_slice(name);
    }
    let cen_offset = u32::try_from(out.len()).ok()?;
    let cen_size = u32::try_from(central.len()).ok()?;
    out.extend_from_slice(&central);
    put32(&mut out, END_SIG);
    put16(&mut out, 0);
    put16(&mut out, 0);
    put16(&mut out, count);
    put16(&mut out, count);
    put32(&mut out, cen_size);
    put32(&mut out, cen_offset);
    put16(&mut out, 0);
    Some(out)
}

fn get16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn get32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// Reads every file of an archive through its central directory. `Err` names what is wrong;
/// at most [`MAX_DECODED`] bytes are decoded.
pub fn read(zip: &[u8]) -> Result<Vec<Entry>, String> {
    let bad = |what: &str| format!("zip archive: {what}");
    if zip.len() < 22 {
        return Err(bad("shorter than an end record"));
    }
    let lowest = zip.len().saturating_sub(22 + 0xFFFF);
    let end = (lowest..=zip.len() - 22)
        .rev()
        .find(|&i| get32(zip, i) == Some(END_SIG))
        .ok_or_else(|| bad("no end of the central directory"))?;
    let count = usize::from(get16(zip, end + 10).ok_or_else(|| bad("truncated"))?);
    let mut at = get32(zip, end + 16).ok_or_else(|| bad("truncated"))? as usize;
    let mut left = MAX_DECODED;
    let mut entries = Vec::with_capacity(count.min(64));
    for _ in 0..count {
        let field16 = |o: usize| get16(zip, at + o).ok_or_else(|| bad("truncated"));
        let field32 = |o: usize| get32(zip, at + o).ok_or_else(|| bad("truncated"));
        if field32(0)? != CEN_SIG {
            return Err(bad("bad central header"));
        }
        let flags = field16(8)?;
        let method = field16(10)?;
        let crc = field32(16)?;
        let csize = field32(20)? as usize;
        let size = field32(24)? as usize;
        let name_len = usize::from(field16(28)?);
        let skip = usize::from(field16(30)?) + usize::from(field16(32)?);
        let local = field32(42)? as usize;
        let name = zip
            .get(at + 46..at + 46 + name_len)
            .ok_or_else(|| bad("truncated name"))?;
        let name = String::from_utf8_lossy(name).into_owned();
        at += 46 + name_len + skip;
        if flags & 1 != 0 {
            return Err(bad("encrypted entry"));
        }
        if name.ends_with('/') {
            continue;
        }
        if get32(zip, local) != Some(LOC_SIG) {
            return Err(bad("bad local header"));
        }
        let head = usize::from(get16(zip, local + 26).ok_or_else(|| bad("truncated"))?)
            + usize::from(get16(zip, local + 28).ok_or_else(|| bad("truncated"))?);
        let data_at = local + 30 + head;
        let packed = zip
            .get(data_at..data_at + csize)
            .ok_or_else(|| bad("truncated data"))?;
        if size > left {
            return Err(bad("too large"));
        }
        let data = match method {
            METHOD_STORED => packed.to_vec(),
            METHOD_DEFLATE => {
                decompress_to_vec_with_limit(packed, left).map_err(|_| bad("inflate failed"))?
            }
            _ => return Err(bad("unknown method")),
        };
        if data.len() != size || crc32(&data) != crc {
            return Err(bad("size or CRC mismatch"));
        }
        left -= data.len();
        entries.push(Entry { name, data });
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_check_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn dos_time_packs_fields() {
        let t = DosTime::new(2026, 12, 14, 15, 30, 42);
        assert_eq!(t.time, (15 << 11) | (30 << 5) | 21);
        assert_eq!(t.date, (46 << 9) | (12 << 5) | 14);
        let old = DosTime::new(1970, 1, 1, 0, 0, 0);
        assert_eq!((old.time, old.date), (0, 0x21));
    }

    #[test]
    fn round_trip_with_java_style_headers() {
        let entries = vec![
            Entry {
                name: "profile.json".into(),
                data: br#"{"version":10}"#.to_vec(),
            },
            Entry {
                name: "info.json".into(),
                data: br#"{"total_number":0}"#.to_vec(),
            },
        ];
        let zip = write(&entries, DosTime::new(2026, 12, 20, 12, 0, 0)).unwrap();
        assert_eq!(&zip[0..4], b"PK\x03\x04");
        assert_eq!(get16(&zip, 6), Some(0x0808), "flags");
        assert_eq!(get16(&zip, 8), Some(8), "deflated");
        assert_eq!(get32(&zip, 14), Some(0), "CRC in the data descriptor");
        assert_eq!(read(&zip).unwrap(), entries);
    }

    #[test]
    fn damaged_archives_are_refused() {
        let zip = write(
            &[Entry {
                name: "a".into(),
                data: b"hello hello hello".to_vec(),
            }],
            DosTime::new(2026, 1, 1, 0, 0, 0),
        )
        .unwrap();
        assert!(read(&zip[..10]).is_err());
        let mut bad = zip.clone();
        let at = 30 + 1; // the first byte of the deflated data
        bad[at] ^= 0xFF;
        assert!(read(&bad).is_err());
        assert!(read(b"not a zip at all, but long enough").is_err());
    }
}
