//! Code the fuzz targets share: the command-line tool's capture reader (a binary crate, so it is
//! compiled in here from its source files) and small helpers.

#![allow(dead_code, unused_imports, clippy::all)]

#[path = "../../tools/lectoscan-cli/src/capture/mod.rs"]
pub mod capture;

/// Splits `data` at the first `n` bytes (fewer if it is shorter).
pub fn split(data: &[u8], n: usize) -> (&[u8], &[u8]) {
    data.split_at(n.min(data.len()))
}

/// Runs a future that never waits (it reads from memory) to its end.
pub fn block_on<F: std::future::Future>(f: F) -> F::Output {
    let mut f = std::pin::pin!(f);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    loop {
        if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
    }
}
