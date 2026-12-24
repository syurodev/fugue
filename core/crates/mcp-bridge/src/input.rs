//! The vendor's input with the two rules of the Go bridge that `rmcp` does not have: a line longer than
//! [`MAX_LINE_BYTES`] ends the bridge with a failure, and the end of input is announced at once, so calls
//! still waiting are cancelled instead of being drained.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, ReadBuf};
use tokio::sync::watch;

/// One JSON-RPC line from the vendor, newline included.
pub const MAX_LINE_BYTES: usize = 4 << 20;

#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    Open,
    Closed,
    Oversized,
}

/// What happened to the input, shared with the handlers and the exit code.
#[derive(Clone)]
pub struct InputState(watch::Receiver<End>);

impl InputState {
    /// Resolves once no more input will be read.
    pub async fn closed(&self) {
        let mut end = self.0.clone();
        // An error means the reader is gone, which also ends the input.
        let _ = end.wait_for(|end| *end != End::Open).await;
    }

    pub fn oversized(&self) -> bool {
        *self.0.borrow() == End::Oversized
    }
}

pub struct GuardedInput<R> {
    inner: R,
    line_bytes: usize,
    end: watch::Sender<End>,
}

impl<R> GuardedInput<R> {
    pub fn new(inner: R) -> (Self, InputState) {
        let (end, seen) = watch::channel(End::Open);
        (Self { inner, line_bytes: 0, end }, InputState(seen))
    }

    /// Counts the bytes of the line in progress; false once one passes the cap.
    fn admit(&mut self, mut chunk: &[u8]) -> bool {
        while let Some(end) = chunk.iter().position(|b| *b == b'\n') {
            if self.line_bytes + end + 1 > MAX_LINE_BYTES {
                return false;
            }
            self.line_bytes = 0;
            chunk = &chunk[end + 1..];
        }
        self.line_bytes += chunk.len();
        self.line_bytes < MAX_LINE_BYTES
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for GuardedInput<R> {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let start = buf.filled().len();
        let room = buf.remaining();
        match Pin::new(&mut this.inner).poll_read(cx, buf) {
            Poll::Ready(Ok(())) if buf.filled().len() == start && room > 0 => {
                this.end.send_replace(End::Closed);
                Poll::Ready(Ok(()))
            }
            // The error ends the reader's task, so nothing is read after it.
            Poll::Ready(Ok(())) if !this.admit(&buf.filled()[start..]) => {
                this.end.send_replace(End::Oversized);
                buf.set_filled(start);
                Poll::Ready(Err(io::ErrorKind::InvalidData.into()))
            }
            Poll::Ready(Err(err)) => {
                this.end.send_replace(End::Closed);
                Poll::Ready(Err(err))
            }
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn admits(chunks: &[&[u8]]) -> bool {
        let (mut input, _) = GuardedInput::new(tokio::io::empty());
        chunks.iter().all(|chunk| input.admit(chunk))
    }

    #[test]
    fn a_line_at_the_cap_passes_and_one_past_it_does_not() {
        let at_cap = [vec![b'a'; MAX_LINE_BYTES - 1], b"\n".to_vec()].concat();
        assert!(admits(&[&at_cap, &at_cap]));
        let past = [vec![b'a'; MAX_LINE_BYTES], b"\n".to_vec()].concat();
        assert!(!admits(&[&past]));
    }

    #[test]
    fn a_line_without_a_newline_is_stopped_across_chunks() {
        let half = vec![b'a'; MAX_LINE_BYTES / 2];
        assert!(!admits(&[b"x\n", &half, &half]));
    }
}
