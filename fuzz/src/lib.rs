//! Code the fuzz targets share: the command-line tool's capture reader (a binary crate, so it is
//! compiled in here from its source files) and small helpers.

#![allow(dead_code, unused_imports, clippy::all)]

#[path = "../../tools/onyxscan-cli/src/capture/mod.rs"]
pub mod capture;

/// Splits `data` at the first `n` bytes (fewer if it is shorter).
pub fn split(data: &[u8], n: usize) -> (&[u8], &[u8]) {
    data.split_at(n.min(data.len()))
}
