//! Line frames with a hard size limit.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use fugue_platform::errcode::Error;
use tokio::io::{AsyncRead, AsyncReadExt};

use crate::error::Kind;

/// The hard limit of one line frame (vendor-runtime §8).
pub const MAX_FRAME_SIZE: usize = 8 * 1024 * 1024;

const READ_CHUNK: usize = 64 * 1024;

/// Why a frame could not be read.
#[derive(Debug)]
pub enum ReadError {
    /// The stream ended.
    End,
    /// The stream ended inside a payload of announced length.
    UnexpectedEnd,
    /// The frame is over the limit ([`Kind::FrameTooLarge`]).
    TooLarge,
    /// The stream failed, or the host closed it.
    Failed(Error),
}

type OnFrame = Box<dyn Fn(&[u8]) + Send + Sync>;

/// Reads `\n` terminated frames without ever holding more than the limit. Both reads are cancel
/// safe: what was read stays in the reader.
pub struct LineReader<R> {
    inner: R,
    limit: usize,
    chunk: Box<[u8]>,
    start: usize,
    end: usize,
    line: Vec<u8>,
    ended: bool,
    frames: Arc<AtomicU64>,
    on_frame: Option<OnFrame>,
}

impl<R: AsyncRead + Unpin> LineReader<R> {
    pub fn new(inner: R, limit: usize) -> Self {
        Self {
            inner,
            limit,
            chunk: vec![0; READ_CHUNK].into_boxed_slice(),
            start: 0,
            end: 0,
            line: Vec::new(),
            ended: false,
            frames: Arc::default(),
            on_frame: None,
        }
    }

    pub(crate) fn set_on_frame(&mut self, on_frame: impl Fn(&[u8]) + Send + Sync + 'static) {
        self.on_frame = Some(Box::new(on_frame));
    }

    pub(crate) fn frame_counter(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.frames)
    }

    /// The number of frames returned.
    pub fn frames(&self) -> u64 {
        self.frames.load(Ordering::Relaxed)
    }

    /// The next frame without its trailing `\n` and `\r`.
    pub async fn read_line(&mut self) -> Result<Vec<u8>, ReadError> {
        loop {
            if self.take_buffered()? {
                return Ok(self.finish_line());
            }
            if self.ended {
                return if self.line.is_empty() { Err(ReadError::End) } else { Ok(self.finish_line()) };
            }
            self.fill().await?;
        }
    }

    /// The next `n` bytes, for a payload whose length an earlier line announced.
    pub async fn read_exact_frame(&mut self, n: usize) -> Result<Vec<u8>, ReadError> {
        if n > self.limit {
            return Err(ReadError::TooLarge);
        }
        loop {
            let take = (n - self.line.len().min(n)).min(self.end - self.start);
            self.line.extend_from_slice(&self.chunk[self.start..self.start + take]);
            self.start += take;
            if self.line.len() >= n {
                return Ok(std::mem::take(&mut self.line));
            }
            if self.ended {
                return Err(ReadError::UnexpectedEnd);
            }
            self.fill().await?;
        }
    }

    /// Moves buffered bytes into the line and reports whether it is complete.
    fn take_buffered(&mut self) -> Result<bool, ReadError> {
        let buffered = &self.chunk[self.start..self.end];
        let newline = buffered.iter().position(|byte| *byte == b'\n');
        let part = &buffered[..newline.unwrap_or(buffered.len())];
        if self.line.len() + part.len() > self.limit {
            self.line = Vec::new();
            return Err(ReadError::TooLarge);
        }
        self.line.extend_from_slice(part);
        self.start += part.len() + usize::from(newline.is_some());
        Ok(newline.is_some())
    }

    fn finish_line(&mut self) -> Vec<u8> {
        let mut frame = std::mem::take(&mut self.line);
        if frame.last() == Some(&b'\r') {
            frame.pop();
        }
        self.frames.fetch_add(1, Ordering::Relaxed);
        if let Some(on_frame) = &self.on_frame {
            on_frame(&frame);
        }
        frame
    }

    async fn fill(&mut self) -> Result<(), ReadError> {
        let read = self.inner.read(&mut self.chunk).await;
        let read = read.map_err(|err| ReadError::Failed(Kind::StartFailed.because(format_args!("read stream: {}", err.kind()))))?;
        self.start = 0;
        self.end = read;
        self.ended = read == 0;
        Ok(())
    }
}
