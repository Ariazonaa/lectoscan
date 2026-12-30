//! Password protection for the PDF writer: the standard security handler with AES-256
//! (`/V 5 /R 6`, ISO 32000-2 7.6.4), as Acrobat, pdf.js, PDFium, MuPDF, Poppler and qpdf read it.
//!
//! Opening the file needs the user password. The owner password is random and never shown (but see
//! [`Crypt::new`]), and every permission is granted (printing, copying, ...): the password only keeps strangers out.
//! Streams and strings are encrypted with the file key itself (AESV3 has no per-object keys),
//! each with its own initialisation vector in front of the data.

use aes::{Aes128, Aes256};
use cbc::cipher::block_padding::{NoPadding, Pkcs7};
use cbc::cipher::{BlockCipherEncrypt, BlockModeEncrypt, KeyInit, KeyIvInit};
use sha2::{Digest, Sha256, Sha384, Sha512};

/// All permissions granted: every bit set except the two lowest, which must be clear.
const PERMISSIONS: i32 = -4;

/// The random values one encrypted file needs, from the system's random source.
#[derive(Clone)]
pub(crate) struct Random {
    /// The key all streams and strings are encrypted with.
    pub file_key: [u8; 32],
    /// Validation salt and key salt of the user password.
    pub user_salts: [u8; 16],
    /// Validation salt and key salt of the owner password.
    pub owner_salts: [u8; 16],
    /// The owner password before it is written as hex digits; nobody ever sees it.
    pub owner_password: [u8; 16],
    /// Filler for the last four bytes of `/Perms`.
    pub perms_filler: [u8; 4],
}

impl Random {
    /// Fresh values from the operating system; `None` when it gives none.
    pub fn from_system() -> Option<Random> {
        let mut b = [0u8; 84];
        getrandom::fill(&mut b).ok()?;
        let mut r = Random {
            file_key: [0; 32],
            user_salts: [0; 16],
            owner_salts: [0; 16],
            owner_password: [0; 16],
            perms_filler: [0; 4],
        };
        r.file_key.copy_from_slice(&b[..32]);
        r.user_salts.copy_from_slice(&b[32..48]);
        r.owner_salts.copy_from_slice(&b[48..64]);
        r.owner_password.copy_from_slice(&b[64..80]);
        r.perms_filler.copy_from_slice(&b[80..84]);
        Some(r)
    }
}

/// Encrypts the streams and strings of one file.
pub(crate) struct Crypt {
    key: [u8; 32],
    /// Counts encryptions, so every one gets its own initialisation vector.
    count: u64,
}

impl Crypt {
    /// The encryption for `password` and the `/Encrypt` dictionary that lets a reader open the
    /// file with it.
    ///
    /// The standard has readers write some characters another way before they try a password
    /// (SASLprep: "²" becomes "2"). Some do (pypdf), many do not (qpdf, Poppler, MuPDF, PDFium).
    /// Where that makes a difference the file gets both: the user password as typed, and the one
    /// the standard wants as the owner password, which readers try as well.
    pub fn new(password: &str, r: &Random) -> (Crypt, String) {
        let user = password_bytes(password);
        let prepared = saslprep(password);
        let prepared = password_bytes(&prepared);
        let owner_hex: String = r
            .owner_password
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let owner = if prepared == user {
            owner_hex.as_bytes()
        } else {
            prepared
        };
        let (u_valid, u_key) = r.user_salts.split_at(8);
        let (o_valid, o_key) = r.owner_salts.split_at(8);

        // Algorithm 8: U and UE from the user password
        let mut u = hash_2b(user, u_valid, &[]).to_vec();
        u.extend_from_slice(&r.user_salts);
        let ue = aes256_cbc_zero_iv(&hash_2b(user, u_key, &[]), &r.file_key);
        // Algorithm 9: O and OE from the owner password, bound to U
        let mut o = hash_2b(owner, o_valid, &u).to_vec();
        o.extend_from_slice(&r.owner_salts);
        let oe = aes256_cbc_zero_iv(&hash_2b(owner, o_key, &u), &r.file_key);
        // Algorithm 10: the permissions, encrypted so they cannot be changed unnoticed
        let mut perms = [0u8; 16];
        perms[..4].copy_from_slice(&PERMISSIONS.to_le_bytes());
        perms[4..8].copy_from_slice(&[0xff; 4]);
        perms[8] = b'T';
        perms[9..12].copy_from_slice(b"adb");
        perms[12..].copy_from_slice(&r.perms_filler);
        let mut block = perms.into();
        Aes256::new(&r.file_key.into()).encrypt_block(&mut block);
        let perms: [u8; 16] = block.into();

        let dict = format!(
            "<< /Filter /Standard /V 5 /R 6 /Length 256 \
             /CF << /StdCF << /Type /CryptFilter /CFM /AESV3 /AuthEvent /DocOpen /Length 32 >> >> \
             /StmF /StdCF /StrF /StdCF /O <{}> /U <{}> /OE <{}> /UE <{}> /Perms <{}> /P {PERMISSIONS} \
             /EncryptMetadata true >>",
            hex(&o),
            hex(&u),
            hex(&oe),
            hex(&ue),
            hex(&perms)
        );
        (
            Crypt {
                key: r.file_key,
                count: 0,
            },
            dict,
        )
    }

    /// `data` encrypted for a stream or string: 16 bytes initialisation vector, then the data
    /// in AES-256-CBC with PKCS#7 padding.
    pub fn encrypt(&mut self, data: &[u8]) -> Vec<u8> {
        // The vector comes from the secret file key and a counter: unique within the file and
        // unpredictable without the key, which is all CBC asks of it.
        self.count += 1;
        let mut h = Sha256::new();
        h.update(self.key);
        h.update(b"iv");
        h.update(self.count.to_be_bytes());
        let mut iv = [0u8; 16];
        iv.copy_from_slice(&h.finalize()[..16]);
        let mut out = iv.to_vec();
        out.extend(
            cbc::Encryptor::<Aes256>::new(&self.key.into(), &iv.into())
                .encrypt_padded_vec::<Pkcs7>(data),
        );
        out
    }
}

/// `password` as SASLprep (RFC 4013) writes it: other spaces as a space, invisible characters
/// left out, the rest in Unicode's form KC. What it forbids is let through: the password as
/// typed opens the file as well.
fn saslprep(password: &str) -> String {
    let mapped: String = password
        .chars()
        .filter_map(|c| match c {
            '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200b}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}' => Some(' '),
            '\u{ad}'
            | '\u{34f}'
            | '\u{1806}'
            | '\u{180b}'..='\u{180d}'
            | '\u{200c}'
            | '\u{200d}'
            | '\u{2060}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}' => None,
            c => Some(c),
        })
        .collect();
    let form = icu_normalizer::ComposingNormalizerBorrowed::new_nfkc();
    let prepared = form.normalize(&mapped).into_owned();
    if prepared.is_empty() {
        // an empty password would open for everybody
        return password.to_owned();
    }
    prepared
}

/// The password as the algorithm takes it: UTF-8, at most 127 bytes (cut at a character
/// boundary).
pub(crate) fn password_bytes(password: &str) -> &[u8] {
    let mut end = password.len().min(127);
    while !password.is_char_boundary(end) {
        end -= 1;
    }
    &password.as_bytes()[..end]
}

/// ISO 32000-2 7.6.4.3.4, Algorithm 2.B: the hash of `password` with `salt` and (for the owner
/// password) the 48 bytes of `/U`.
pub(crate) fn hash_2b(password: &[u8], salt: &[u8], udata: &[u8]) -> [u8; 32] {
    let mut k: Vec<u8> = Sha256::new()
        .chain_update(password)
        .chain_update(salt)
        .chain_update(udata)
        .finalize()
        .to_vec();
    let mut round: u32 = 0;
    loop {
        let mut k1 = Vec::with_capacity(64 * (password.len() + k.len() + udata.len()));
        for _ in 0..64 {
            k1.extend_from_slice(password);
            k1.extend_from_slice(&k);
            k1.extend_from_slice(udata);
        }
        let key: [u8; 16] = k[..16].try_into().expect("16 bytes");
        let iv: [u8; 16] = k[16..32].try_into().expect("16 bytes");
        let e = cbc::Encryptor::<Aes128>::new(&key.into(), &iv.into())
            .encrypt_padded_vec::<NoPadding>(&k1);
        // the first 16 bytes as a number modulo 3 equal their sum modulo 3 (256 = 1 mod 3)
        k = match e[..16].iter().map(|b| u32::from(*b)).sum::<u32>() % 3 {
            0 => Sha256::digest(&e).to_vec(),
            1 => Sha384::digest(&e).to_vec(),
            _ => Sha512::digest(&e).to_vec(),
        };
        round += 1;
        let last = u32::from(*e.last().expect("not empty"));
        if round >= 64 && last + 32 <= round {
            break;
        }
    }
    k[..32].try_into().expect("32 bytes")
}

/// 32 bytes encrypted with AES-256-CBC, zero initialisation vector, no padding (`/UE`, `/OE`).
fn aes256_cbc_zero_iv(key: &[u8; 32], data: &[u8; 32]) -> Vec<u8> {
    cbc::Encryptor::<Aes256>::new(&(*key).into(), &[0u8; 16].into())
        .encrypt_padded_vec::<NoPadding>(data)
}

pub(crate) fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02X}")).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use cbc::cipher::{BlockCipherDecrypt, BlockModeDecrypt};

    pub(crate) fn unhex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    fn field(dict: &str, key: &str) -> Vec<u8> {
        let at = dict.find(&format!("/{key} <")).unwrap() + key.len() + 3;
        let end = at + dict[at..].find('>').unwrap();
        unhex(&dict[at..end])
    }

    fn fixed() -> Random {
        Random {
            file_key: [7; 32],
            user_salts: *b"usalt-v1ukey-s1!",
            owner_salts: *b"osalt-v1okey-s1!",
            owner_password: [9; 16],
            perms_filler: *b"fill",
        }
    }

    /// The file key from `/UE` with the user password, as a reader finds it (Algorithm 2.A).
    pub(crate) fn file_key(dict: &str, password: &str) -> Option<[u8; 32]> {
        let u = field(dict, "U");
        let ue = field(dict, "UE");
        let pw = password_bytes(password);
        if hash_2b(pw, &u[32..40], &[]) != u[..32] {
            return None;
        }
        let k = hash_2b(pw, &u[40..48], &[]);
        let mut buf = ue.clone();
        let key = cbc::Decryptor::<Aes256>::new(&k.into(), &[0u8; 16].into())
            .decrypt_padded::<NoPadding>(&mut buf)
            .unwrap();
        Some(key.try_into().unwrap())
    }

    /// Data written by [`Crypt::encrypt`], decrypted.
    pub(crate) fn decrypt(key: &[u8; 32], data: &[u8]) -> Vec<u8> {
        let (iv, rest) = data.split_at(16);
        let iv: [u8; 16] = iv.try_into().unwrap();
        let mut buf = rest.to_vec();
        cbc::Decryptor::<Aes256>::new(&(*key).into(), &iv.into())
            .decrypt_padded::<Pkcs7>(&mut buf)
            .unwrap()
            .to_vec()
    }

    #[test]
    fn the_user_password_opens_and_others_do_not() {
        let (_, dict) = Crypt::new("Geheim 123", &fixed());
        assert_eq!(file_key(&dict, "Geheim 123"), Some([7; 32]));
        assert_eq!(file_key(&dict, "geheim 123"), None);
        assert_eq!(file_key(&dict, ""), None);
        assert!(dict.contains("/V 5 /R 6"), "{dict}");
        assert!(dict.contains("/CFM /AESV3"), "{dict}");
        assert!(dict.contains("/P -4"), "{dict}");
        assert_eq!(field(&dict, "U").len(), 48);
        assert_eq!(field(&dict, "O").len(), 48);
        assert_eq!(field(&dict, "UE").len(), 32);
        assert_eq!(field(&dict, "OE").len(), 32);
    }

    /// Whether `password` is the owner password.
    fn owner_opens(dict: &str, password: &str) -> bool {
        let (u, o) = (field(dict, "U"), field(dict, "O"));
        hash_2b(password.as_bytes(), &o[32..40], &u) == o[..32]
    }

    #[test]
    fn special_characters_open_in_readers_of_both_kinds() {
        for (typed, prepared) in [
            ("10m²", "10m2"),
            ("ﬁx\u{a0}½", "fix 1⁄2"),
            ("a\u{ad}b", "ab"),
            // an umlaut in two parts, as copied from a Mac's file name
            ("Pru\u{308}fung", "Prüfung"),
        ] {
            assert_eq!(saslprep(typed), prepared);
            let (_, dict) = Crypt::new(typed, &fixed());
            assert_eq!(file_key(&dict, typed), Some([7; 32]), "{typed}");
            assert!(owner_opens(&dict, prepared), "{typed}");
        }
        // nothing changes: the second password stays the random one
        for same in ["Geheim 123", "Prüfung ß€", "Пароль"] {
            assert_eq!(saslprep(same), same);
            let (_, dict) = Crypt::new(same, &fixed());
            assert!(!owner_opens(&dict, same));
        }
        // never empty
        assert_eq!(saslprep("\u{ad}\u{200d}"), "\u{ad}\u{200d}");
    }

    #[test]
    fn algorithm_2b_matches_qpdf() {
        // From a file qpdf 12 encrypted with `--encrypt "Geheim 123" ownerpw 256`; qpdf's
        // `--show-encryption-key` gave the file key.
        let dict = "/U <c57093b782fa2cd4a107be1642d6cea5583d0dd77f37858ddcce69b6c493de81bd67a51d3b3e7644e1a86c32f57e3515> \
                    /UE <726228a95b50dcb764ed8c87874e0c2455857f7ad83e01b33b06ce47b148cab5> \
                    /O <5fe9f779a9a3d64eba48a384b83df6b6e0488fe8f9b5b745d87cb424711db4fe9a34f3aa11d4e315e1bd9259bbb86d4c>";
        let key = file_key(dict, "Geheim 123").expect("the user password matches");
        assert_eq!(
            hex(&key),
            "A41DAC9F555473E2C043402843FF9BF3025DED2ECD6CD748260CC180C7EE5B47"
        );
        assert!(file_key(dict, "Geheim 12").is_none());
        let (u, o) = (field(dict, "U"), field(dict, "O"));
        assert_eq!(hash_2b(b"ownerpw", &o[32..40], &u), o[..32]);
    }

    #[test]
    fn the_random_owner_password_opens_too() {
        let r = fixed();
        let (_, dict) = Crypt::new("x", &r);
        let owner: String = r
            .owner_password
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let (u, o, oe) = (field(&dict, "U"), field(&dict, "O"), field(&dict, "OE"));
        let ob = owner.as_bytes();
        assert_eq!(hash_2b(ob, &o[32..40], &u), o[..32]);
        let k = hash_2b(ob, &o[40..48], &u);
        let mut buf = oe.clone();
        let key = cbc::Decryptor::<Aes256>::new(&k.into(), &[0u8; 16].into())
            .decrypt_padded::<NoPadding>(&mut buf)
            .unwrap();
        assert_eq!(key, [7; 32]);
    }

    #[test]
    fn perms_grant_everything_and_are_tied_to_the_key() {
        let (_, dict) = Crypt::new("x", &fixed());
        let perms: [u8; 16] = field(&dict, "Perms").try_into().unwrap();
        let mut block = perms.into();
        Aes256::new(&[7u8; 32].into()).decrypt_block(&mut block);
        let p: [u8; 16] = block.into();
        assert_eq!(&p[..4], &(-4i32).to_le_bytes());
        assert_eq!(&p[4..8], &[0xff; 4]);
        assert_eq!(&p[8..12], b"Tadb");
    }

    #[test]
    fn each_encryption_has_its_own_vector_and_decrypts() {
        let (mut c, _) = Crypt::new("x", &fixed());
        let a = c.encrypt(b"same text");
        let b = c.encrypt(b"same text");
        assert_ne!(a[..16], b[..16]);
        assert_ne!(a, b);
        assert_eq!(a.len(), 16 + 16);
        assert_eq!(decrypt(&[7; 32], &a), b"same text");
        assert_eq!(decrypt(&[7; 32], &b), b"same text");
        // a whole block of padding when the data fills its blocks
        assert_eq!(c.encrypt(&[1; 32]).len(), 16 + 48);
    }

    #[test]
    fn long_passwords_are_cut_at_127_bytes_on_a_character_boundary() {
        assert_eq!(password_bytes("abc"), b"abc");
        let long = "a".repeat(200);
        assert_eq!(password_bytes(&long).len(), 127);
        // 126 ASCII bytes and a two-byte letter: the letter does not fit
        let s = format!("{}ä", "a".repeat(126));
        assert_eq!(password_bytes(&s).len(), 126);
        assert_eq!(password_bytes("Prüfung"), "Prüfung".as_bytes());
    }
}
