//! The bounded tail of a stream.

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

/// 64 KiB, per vendor-runtime §8 and §13.
pub const STDERR_RING_CAPACITY: usize = 64 * 1024;

/// Keeps the most recent bytes written, up to its capacity.
pub struct RingBuffer {
    bytes: Mutex<VecDeque<u8>>,
    capacity: usize,
}

impl RingBuffer {
    pub fn new(capacity: usize) -> Self {
        Self { bytes: Mutex::new(VecDeque::new()), capacity }
    }

    pub fn write(&self, data: &[u8]) {
        let data = &data[data.len().saturating_sub(self.capacity)..];
        let mut bytes = self.bytes.lock().unwrap_or_else(PoisonError::into_inner);
        let excess = (bytes.len() + data.len()).saturating_sub(self.capacity);
        bytes.drain(..excess);
        bytes.extend(data);
    }

    /// A copy of the kept bytes, oldest first.
    pub fn tail(&self) -> Vec<u8> {
        let bytes = self.bytes.lock().unwrap_or_else(PoisonError::into_inner);
        bytes.iter().copied().collect()
    }

    pub fn len(&self) -> usize {
        self.bytes.lock().unwrap_or_else(PoisonError::into_inner).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
