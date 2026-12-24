//! The touch panel of an iX1500 or iX1600 on a USB port: without a computer that has signed in,
//! its Scan button stays locked.
//!
//! JSON documents (the same as over the network, see [`crate::users`]) travel in SEND DIAGNOSTIC
//! and RECEIVE DIAGNOSTIC RESULTS: every exchange has five steps, each a command with the
//! [`NAME`], and all but [`Step::Fetch`] are acknowledged with 8 bytes. Facts from the protocol
//! description of panelbeater (iX1500), tried on an iX1600.

use serde_json::{Value, json};

/// Starts every command of an exchange.
const NAME: &[u8; 16] = b"SETUP PROF INFO ";

/// Length of the answer to every step but [`Step::Fetch`].
pub const ACK_LEN: usize = 8;

/// The largest answer one RECEIVE DIAGNOSTIC RESULTS can bring.
const MAX_ANSWER: usize = 0xffff;

/// What an exchange is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subject {
    /// The users and all their profiles.
    Users,
    /// Written: the computer that is there now. Read: the profile chosen on the panel.
    Session,
}

/// The steps of an exchange, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step<'a> {
    /// Says how long the block of the next step is.
    Announce(&'a [u8]),
    /// The block (see [`block`]).
    Block(&'a [u8]),
    /// Asks how much answer there is (see [`waiting`]).
    Ask,
    /// Asks for that much; the next read brings it, without an acknowledgement before it.
    Fetch(usize),
    /// Ends the exchange.
    End,
}

impl Step<'_> {
    /// The parameters of its SEND DIAGNOSTIC.
    pub fn parameters(&self) -> Vec<u8> {
        let (nr, count, block): (u8, usize, &[u8]) = match *self {
            Step::Announce(b) => (0, b.len(), &[]),
            Step::Block(b) => (1, b.len(), b),
            Step::Ask => (2, 0, &[]),
            Step::Fetch(n) => (3, n + ACK_LEN, &[]),
            Step::End => (4, 0, &[]),
        };
        let mut p = NAME.to_vec();
        p.extend([nr, 0, 0, 0, 0, 0, 0, 0]);
        p.extend((count as u32).to_be_bytes());
        p.extend([0; 4]);
        p.extend(block);
        p
    }
}

/// The block that reads `subject`, or writes `document` to it.
pub fn block(subject: Subject, document: Option<&[u8]>) -> Vec<u8> {
    let id = match subject {
        Subject::Users => 1,
        Subject::Session => 2,
    };
    let text = document.unwrap_or_default();
    let mut b = vec![id, if document.is_some() { 0x10 } else { 0 }];
    b.resize(12, 0);
    b.extend((text.len() as u32).to_le_bytes());
    b.extend(text);
    b
}

/// How many bytes of answer wait, from the acknowledgement of [`Step::Ask`]; `None` if it is
/// unusable.
pub fn waiting(ack: &[u8]) -> Option<usize> {
    let n = u32::from_be_bytes(ack.get(4..8)?.try_into().ok()?) as usize;
    (n <= MAX_ANSWER - answer_len(0)).then_some(n)
}

/// The bytes to read after [`Step::Fetch`] for `waiting` bytes of answer.
pub fn answer_len(waiting: usize) -> usize {
    waiting + 2 * ACK_LEN
}

/// The JSON in an answer.
pub fn document(answer: &[u8]) -> Option<Value> {
    let len = u32::from_le_bytes(answer.get(20..24)?.try_into().ok()?) as usize;
    let text = answer.get(24..)?;
    let text = text.get(..len).unwrap_or(text);
    let end = text.iter().position(|&b| b == 0).unwrap_or(text.len());
    serde_json::from_slice(&text[..end]).ok()
}

/// The user ID to sign in with: the one on the profiles in the users list. Each scanner has its
/// own. `None` without profiles.
pub fn user_id(users: &Value) -> Option<&str> {
    users
        .get("profiles")?
        .as_array()?
        .iter()
        .filter_map(|p| p.get("user_id")?.as_str())
        .find(|id| !id.is_empty())
}

/// The document that signs this computer in ([`Subject::Session`]).
pub fn sign_in(user_id: &str) -> Vec<u8> {
    json!({
        "version": 1,
        "function_level": 2,
        "current_user_id": user_id,
        // there is no address over USB
        "host_address": "",
        "host_port": 53220
    })
    .to_string()
    .into_bytes()
}

/// MODE SELECT parameters (12 bytes): the panel offers the Scan button.
pub fn panel_ready() -> [u8; 12] {
    [0, 0, 0, 0, 0x2c, 6, 6, 0, 0, 0, 0, 0]
}

/// The same: a scan begins.
pub fn panel_scanning() -> [u8; 12] {
    [0, 0, 0, 0, 0x2c, 6, 4, 0, 0, 0, 0, 0]
}

/// MODE SELECT parameters (12 bytes): the panel counts sheets from 0 again. It goes on from the
/// scan before otherwise.
pub fn count_from_zero() -> [u8; 12] {
    [0, 0, 0, 0, 0x2f, 6, 1, 0, 0, 0, 0, 0]
}

/// The panel's mode: the scan is over, the panel shows the profiles again.
pub fn panel_done() -> [u8; 12] {
    [0, 0, 0, 0, 0x2c, 6, 5, 0, 0, 0, 0, 0]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_steps_count_what_follows() {
        let b = block(Subject::Session, Some(b"{}"));
        assert_eq!(b, *b"\x02\x10\0\0\0\0\0\0\0\0\0\0\x02\0\0\0{}");
        assert_eq!(block(Subject::Users, None)[..2], [1, 0]);
        let p = Step::Announce(&b).parameters();
        assert_eq!((p.len(), p[16], &p[24..28]), (32, 0, &[0, 0, 0, 18][..]));
        let p = Step::Block(&b).parameters();
        assert_eq!(
            (p[16], &p[24..28], &p[32..]),
            (1, &[0, 0, 0, 18][..], &b[..])
        );
        assert_eq!(Step::Fetch(100).parameters()[24..28], [0, 0, 0, 108]);
    }

    #[test]
    fn an_answer_and_its_length() {
        assert_eq!(waiting(&[0, 0, 0, 0, 0, 0, 1, 2]), Some(258));
        assert_eq!(waiting(&[0, 0, 0, 0, 0, 1, 0, 0]), None, "too long to read");
        assert_eq!(waiting(&[0; 7]), None);
        let mut a = vec![0u8; 20];
        a.extend(3u32.to_le_bytes());
        a.extend(b"[1]\0\0");
        assert_eq!(document(&a), Some(json!([1])));
        a[20] = 200;
        assert_eq!(document(&a), Some(json!([1])), "a length beyond the end");
        assert_eq!(document(&a[..22]), None);
    }

    #[test]
    fn signs_in_as_the_user_of_the_profiles() {
        let list = json!({"profiles": [{"user_id": ""}, {"user_id": "u1"}, {"user_id": "u2"}]});
        assert_eq!(user_id(&list), Some("u1"));
        assert_eq!(user_id(&json!({"profiles": []})), None);
        let d: Value = serde_json::from_slice(&sign_in("u1")).unwrap();
        assert_eq!(d["current_user_id"], "u1");
    }
}
