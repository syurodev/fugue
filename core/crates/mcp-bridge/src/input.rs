//! The vendor's input: lines capped like the Go bridge's, and how the input ended, which the handlers
//! watch so that calls still waiting are cancelled at once instead of being drained.

use std::io;

use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt};
use tokio::sync::watch;

/// One JSON-RPC line from the vendor, newline included.
pub const MAX_LINE_BYTES: usize = 4 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Open,
    Closed,
    Oversized,
    /// Stdout refused a write, before or after the input closed.
    Unwritable,
}

/// What happened to the connection to the vendor.
#[derive(Clone)]
pub struct InputState(pub watch::Receiver<End>);

impl InputState {
    /// Resolves once the connection to the vendor is over.
    pub async fn closed(&self) {
        let mut end = self.0.clone();
        // An error means the reader is gone, which also ends the input.
        let _ = end.wait_for(|end| *end != End::Open).await;
    }

    /// Resolves only if stdout stops taking replies.
    pub async fn unwritable(&self) {
        let mut end = self.0.clone();
        if end.wait_for(|end| *end == End::Unwritable).await.is_err() {
            // Both tasks are gone: what is still queued decides when the input ends.
            std::future::pending::<()>().await;
        }
    }

    pub fn end(&self) -> End {
        *self.0.borrow()
    }
}

pub enum Line {
    Full,
    Eof,
    Oversized,
}

/// Reads the next line into `line`, holding at most one byte more than the cap.
pub async fn read_line<R: AsyncBufRead + Unpin>(reader: &mut R, line: &mut Vec<u8>) -> io::Result<Line> {
    line.clear();
    let read = reader.take(MAX_LINE_BYTES as u64 + 1).read_until(b'\n', line).await?;
    Ok(match read {
        0 => Line::Eof,
        _ if line.len() > MAX_LINE_BYTES || (line.len() == MAX_LINE_BYTES && !line.ends_with(b"\n")) => Line::Oversized,
        _ => Line::Full,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn kinds(mut input: &[u8]) -> Vec<bool> {
        let mut line = Vec::new();
        let mut oversized = Vec::new();
        loop {
            match read_line(&mut input, &mut line).await.unwrap() {
                Line::Eof => return oversized,
                Line::Full => oversized.push(false),
                Line::Oversized => {
                    oversized.push(true);
                    return oversized;
                }
            }
        }
    }

    #[tokio::test]
    async fn a_line_at_the_cap_passes_and_one_past_it_does_not() {
        let at_cap = [vec![b'a'; MAX_LINE_BYTES - 1], b"\n".to_vec()].concat();
        assert_eq!(kinds(&[at_cap.clone(), at_cap].concat()).await, [false, false]);
        let past = [vec![b'a'; MAX_LINE_BYTES], b"\n".to_vec()].concat();
        assert_eq!(kinds(&past).await, [true]);
        assert_eq!(kinds(&vec![b'a'; MAX_LINE_BYTES]).await, [true]);
    }
}
