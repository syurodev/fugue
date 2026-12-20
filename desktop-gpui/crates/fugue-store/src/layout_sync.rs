//! How a window's saved layout is read, restored once and written (FUG-436): the rules, with no GPUI and no link, so each
//! is checked alone.
//!
//! Reading. The first read after the link is up decides the restore, once: if the user changed the grid before it landed the
//! restore is skipped and their layout is saved; a newer schema is left alone and nothing is ever written over it.
//! Writing. At most one write is in flight. A change waits for the caller's debounce, then goes out naming the revision the
//! host holds; a change that arrives meanwhile replaces the one waiting. A document equal to the newest one the host is known to
//! hold is not sent. Nothing is written before the restore is settled, so the default layout of a new launch never goes over the saved one.
//! Conflict. A write the host refuses because the revision moved on reads the window again and sends the newest layout once
//! more with the revision it found (the local layout wins). A second conflict gives up until the next change; there is no loop.
//!
//! Owner: the store layer. Callers: `layout.rs`.

/// What the owner has to send next.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Send {
    Load,
    Put { expected_revision: u64, document: Vec<u8> },
}

/// A stored layout as the host answered a read.
pub(crate) struct Loaded {
    pub revision: u64,
    pub document: Vec<u8>,
    /// The document was saved by a newer client: it is not restored and not overwritten.
    pub higher_schema: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reading {
    No,
    /// The read that decides the restore.
    Initial,
    /// The read after a conflict.
    Retry,
}

#[derive(Debug, PartialEq, Eq)]
enum Restore {
    Waiting,
    /// The stored text, to be taken once.
    Ready(Vec<u8>),
    Done,
}

#[derive(Debug)]
struct InFlight {
    document: Vec<u8>,
    retried: bool,
}

#[derive(Debug)]
pub(crate) struct LayoutSync {
    reading: Reading,
    /// The compare-and-swap token of the next write; meaningful once `known`.
    revision: u64,
    known: bool,
    /// The newest document the host is known to hold.
    stored: Option<Vec<u8>>,
    /// The newest document not sent yet.
    wanted: Option<Vec<u8>>,
    in_flight: Option<InFlight>,
    read_only: bool,
    last_seq: u64,
    restore: Restore,
}

impl Default for LayoutSync {
    fn default() -> Self {
        Self::new()
    }
}

impl LayoutSync {
    pub(crate) fn new() -> Self {
        Self {
            reading: Reading::No,
            revision: 0,
            known: false,
            stored: None,
            wanted: None,
            in_flight: None,
            read_only: false,
            last_seq: 0,
            restore: Restore::Waiting,
        }
    }

    /// The link is Connected, for the first time or again: read if the revision is not known yet, else send what waits.
    pub(crate) fn connected(&mut self) -> Option<Send> {
        if self.known {
            return self.take_write();
        }
        if self.reading != Reading::No {
            return None;
        }
        self.reading = Reading::Initial;
        Some(Send::Load)
    }

    /// The user changed the grid. A restore that has not happened is given up, so their layout is not replaced.
    pub(crate) fn touch(&mut self) {
        if self.restore != Restore::Done {
            self.restore = Restore::Done;
        }
    }

    /// The layout is now `document`. True when it is new, so the caller starts its debounce.
    pub(crate) fn changed(&mut self, document: Vec<u8>) -> bool {
        let newest = self.wanted.as_ref().or(self.in_flight.as_ref().map(|f| &f.document)).or(self.stored.as_ref());
        if self.read_only || newest == Some(&document) {
            return false;
        }
        self.wanted = Some(document);
        true
    }

    /// `document` is what the grid is after a restore, or after a read that gave the default: it is what the host holds as far as
    /// this window goes, so it is not written back.
    pub(crate) fn baseline(&mut self, document: Option<Vec<u8>>) {
        self.wanted = None;
        if document.is_some() {
            self.stored = document;
        }
    }

    /// The debounce ended: the waiting document goes out if nothing is in flight, the revision is known and the restore is settled.
    pub(crate) fn take_write(&mut self) -> Option<Send> {
        let ready =
            self.known && self.reading == Reading::No && self.in_flight.is_none() && self.restore == Restore::Done && !self.read_only;
        if !ready {
            return None;
        }
        let document = self.wanted.take()?;
        if self.stored.as_ref() == Some(&document) {
            return None;
        }
        self.in_flight = Some(InFlight { document: document.clone(), retried: false });
        Some(Send::Put { expected_revision: self.revision, document })
    }

    /// True while a restore waits for the caller.
    pub(crate) fn restore_ready(&self) -> bool {
        matches!(self.restore, Restore::Ready(_))
    }

    /// The stored text to restore from, once.
    pub(crate) fn take_restore(&mut self) -> Option<Vec<u8>> {
        match std::mem::replace(&mut self.restore, Restore::Done) {
            Restore::Ready(document) => Some(document),
            other => {
                self.restore = other;
                None
            }
        }
    }

    /// A command could not leave the app (no link thread): nothing is waiting for its answer, and nothing is sent in its place.
    pub(crate) fn send_failed(&mut self) {
        self.reading = Reading::No;
        self.in_flight = None;
    }

    /// A read answered. `seq` rises with every read; an answer to an older one is dropped.
    pub(crate) fn loaded(&mut self, seq: u64, result: Result<Loaded, ()>) -> Option<Send> {
        if seq < self.last_seq || self.reading == Reading::No {
            return None;
        }
        self.last_seq = seq;
        let purpose = std::mem::replace(&mut self.reading, Reading::No);
        let Ok(loaded) = result else {
            // A failed read after a conflict gives up; a failed first read is asked again when the link comes back.
            self.in_flight = None;
            return None;
        };
        self.known = true;
        self.revision = loaded.revision;
        self.read_only = loaded.higher_schema;
        if !loaded.document.is_empty() {
            self.stored = Some(loaded.document.clone());
        }
        if purpose == Reading::Initial {
            self.restore = match (&self.restore, loaded.document.is_empty() || loaded.higher_schema) {
                (Restore::Waiting, false) => Restore::Ready(loaded.document),
                _ => Restore::Done,
            };
            return self.take_write();
        }
        // After a conflict: the newest layout goes out once more with the revision the host holds now.
        let flight = self.in_flight.take()?;
        if self.read_only {
            return None;
        }
        let document = self.wanted.take().unwrap_or(flight.document);
        self.in_flight = Some(InFlight { document: document.clone(), retried: true });
        Some(Send::Put { expected_revision: self.revision, document })
    }

    /// A write answered: the new revision, or whether the host refused it for a revision that moved on.
    pub(crate) fn saved(&mut self, result: Result<u64, bool>) -> Option<Send> {
        let flight = self.in_flight.take()?;
        match result {
            Ok(revision) => {
                self.revision = revision;
                self.stored = Some(flight.document);
                self.take_write()
            }
            Err(true) if !flight.retried => {
                self.in_flight = Some(flight);
                self.reading = Reading::Retry;
                Some(Send::Load)
            }
            // A second conflict, or any other failure: the document is dropped; the next change tries again.
            Err(_) => self.take_write(),
        }
    }
}

#[cfg(test)]
#[path = "layout_sync_tests.rs"]
mod tests;
