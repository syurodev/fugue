//! Replay protection for commands that carry a `command_id`: the results of the last successful
//! ones are kept. The caller holds one lock across [`Dedup::replay`], the work and
//! [`Dedup::save`], so a retry waits for the first attempt. Only hashes are kept of the id and of
//! the request.
//!
//! Callers: the workspace and app state services.

use std::collections::{HashMap, VecDeque};

use fugue_platform::errcode::{Code, Error};
use sha2::{Digest, Sha256};

pub(crate) type Fingerprint = [u8; 32];

/// The hash of the parts of a request, each followed by a zero byte.
pub(crate) fn fingerprint(parts: &[&[u8]]) -> Fingerprint {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part);
        hash.update([0]);
    }
    hash.finalize().into()
}

pub(crate) struct Dedup<V> {
    cap: usize,
    entries: HashMap<Fingerprint, (Fingerprint, V)>,
    order: VecDeque<Fingerprint>,
}

impl<V: Clone> Dedup<V> {
    pub(crate) fn new(cap: usize) -> Self {
        Self { cap, entries: HashMap::new(), order: VecDeque::new() }
    }

    /// The result of an earlier success of this command, or an error when the id was used for
    /// another request.
    pub(crate) fn replay(&self, command_id: &str, request: &Fingerprint) -> Result<Option<V>, Error> {
        match self.entries.get(&fingerprint(&[command_id.as_bytes()])) {
            None => Ok(None),
            Some((seen, value)) if seen == request => Ok(Some(value.clone())),
            Some(_) => Err(Error::new(Code::InvalidArgument, "command_id was already used for a different command")),
        }
    }

    pub(crate) fn save(&mut self, command_id: &str, request: Fingerprint, value: V) {
        let id = fingerprint(&[command_id.as_bytes()]);
        if self.order.len() >= self.cap {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            }
        }
        if self.entries.insert(id, (request, value)).is_none() {
            self.order.push_back(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replay_answers_and_the_oldest_command_is_forgotten() {
        let mut dedup = Dedup::new(2);
        let request = fingerprint(&[b"a"]);
        dedup.save("1", request, 1);
        dedup.save("2", request, 2);
        assert_eq!(dedup.replay("1", &request).unwrap(), Some(1));
        assert_eq!(dedup.replay("1", &fingerprint(&[b"b"])).unwrap_err().code(), Code::InvalidArgument);
        dedup.save("3", request, 3);
        assert_eq!(dedup.replay("1", &request).unwrap(), None);
        assert_eq!(dedup.replay("3", &request).unwrap(), Some(3));
    }

    #[test]
    fn the_parts_of_a_request_do_not_run_together() {
        assert_ne!(fingerprint(&[b"ab", b"c"]), fingerprint(&[b"a", b"bc"]));
    }
}
