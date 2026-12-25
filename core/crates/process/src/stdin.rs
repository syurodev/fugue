//! Serialised writes to a child's stdin.

use std::sync::Arc;

use fugue_platform::errcode::Error;
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::error::Kind;
use crate::options::{FrameTap, Stream};
use crate::reader::MAX_FRAME_SIZE;

type Sink = Box<dyn AsyncWrite + Send + Unpin>;

struct Shared {
    sink: Mutex<Option<Sink>>,
    /// Cancelled by `close`, by the leader's exit and by a write that was abandoned half way.
    closed: CancellationToken,
    tap: Option<Arc<dyn FrameTap>>,
}

/// A handle on the process stdin.
#[derive(Clone)]
pub struct Stdin(Arc<Shared>);

/// Closes stdin when a write is dropped part way: the peer's framing is broken by then.
struct Poison<'a>(Option<&'a CancellationToken>);

impl Drop for Poison<'_> {
    fn drop(&mut self) {
        if let Some(closed) = self.0 {
            closed.cancel();
        }
    }
}

impl Stdin {
    pub(crate) fn new(sink: Option<impl AsyncWrite + Send + Unpin + 'static>, tap: Option<Arc<dyn FrameTap>>) -> Self {
        let sink = sink.map(|sink| Box::new(sink) as Sink);
        Self(Arc::new(Shared { sink: Mutex::new(sink), closed: CancellationToken::new(), tap }))
    }

    /// Writes `line`, adding the newline it lacks. A newline inside it is [`Kind::InvalidFrame`],
    /// a frame over [`MAX_FRAME_SIZE`] is [`Kind::FrameTooLarge`].
    pub async fn write_line(&self, line: &[u8]) -> Result<(), Error> {
        let body = line.strip_suffix(b"\n").unwrap_or(line);
        if body.contains(&b'\n') {
            return Err(Kind::InvalidFrame.error());
        }
        if body.len() + 1 > MAX_FRAME_SIZE {
            return Err(Kind::FrameTooLarge.error());
        }
        let newline: &[u8] = if body.len() == line.len() { b"\n" } else { b"" };
        self.write(line, newline).await
    }

    /// Writes `bytes` as they are, for a protocol that is not line based.
    pub async fn write_raw(&self, bytes: &[u8]) -> Result<(), Error> {
        if bytes.len() > MAX_FRAME_SIZE {
            return Err(Kind::FrameTooLarge.error());
        }
        self.write(bytes, b"").await
    }

    async fn write(&self, payload: &[u8], tail: &[u8]) -> Result<(), Error> {
        let closed = &self.0.closed;
        let work = async {
            let mut slot = self.0.sink.lock().await;
            // Taken out while it is written: a write that fails or is dropped closes the pipe.
            let Some(mut sink) = slot.take().filter(|_| !closed.is_cancelled()) else {
                return Err(Kind::StdinClosed.error());
            };
            let mut poison = Poison(Some(closed));
            let written = async {
                sink.write_all(payload).await?;
                sink.write_all(tail).await?;
                sink.flush().await
            }
            .await;
            // A failed write may have left half a frame behind, so it closes stdin too.
            let written: std::io::Result<()> = written;
            written.map_err(|_| Kind::StdinClosed.error())?;
            poison.0 = None;
            *slot = Some(sink);
            if let Some(tap) = &self.0.tap {
                tap.tap(Stream::Stdin, payload);
            }
            Ok(())
        };
        tokio::select! {
            biased;
            () = closed.cancelled() => Err(Kind::StdinClosed.error()),
            result = work => result,
        }
    }

    /// Closes stdin so the child sees its end. Never waits for a blocked write: it ends it.
    pub async fn close(&self) {
        self.0.closed.cancel();
        self.0.sink.lock().await.take();
    }

    /// Refuses further writes without waiting; the descriptor goes with [`Stdin::close`].
    pub(crate) fn seal(&self) {
        self.0.closed.cancel();
    }
}
