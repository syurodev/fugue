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
//! Failures. A transient one (the link is down, a timeout) keeps the document waiting, so the next `connected` or change sends
//! it; a permanent one (the host refuses the document) drops it. A failed first read is asked once more after a delay if it
//! looks transient. Every read carries a generation: an answer to a read that was replaced (the link came back) is ignored.
//!
//! Owner: the store layer. Callers: `layout.rs`.

/// What the owner has to send next.
#[derive(PartialEq, Eq)]
pub(crate) enum Send {
    Load {
        generation: u64,
    },
    /// Ask `retry_read` after a delay: the first read failed in a way that may pass.
    LoadLater,
    /// Ask `take_write` after a delay: a write failed in a way that may pass. Armed once per change or connection.
    PutLater,
    Put {
        expected_revision: u64,
        document: Vec<u8>,
    },
}

// The document holds ids and paths: only its size is printed.
impl std::fmt::Debug for Send {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Load { generation } => f.debug_struct("Load").field("generation", generation).finish(),
            Self::LoadLater => f.write_str("LoadLater"),
            Self::PutLater => f.write_str("PutLater"),
            Self::Put { expected_revision, document } => {
                f.debug_struct("Put").field("expected_revision", expected_revision).field("bytes", &document.len()).finish()
            }
        }
    }
}

/// Why a call failed, as far as what to do next goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The host holds another revision than the write named.
    Conflict,
    /// The link was down or the call timed out: the same call may work later.
    Transient,
    /// The host refused the call for what it is: sending it again changes nothing.
    Permanent,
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

#[derive(PartialEq, Eq)]
enum Restore {
    Waiting,
    /// The stored text, to be taken once.
    Ready(Vec<u8>),
    Done,
}

struct InFlight {
    document: Vec<u8>,
    retried: bool,
}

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
    /// The number of the read in flight; an answer with another number is stale.
    generation: u64,
    read_retried: bool,
    /// A delayed write retry was armed since the last change or connection, so a second transient failure arms none.
    write_retried: bool,
    restore: Restore,
    /// The read that decides the restore has come back once, with a layout or with a failure.
    answered: bool,
    /// A document the user has not changed away from yet: it is not written, so a refused restore does not replace the record.
    unwritten: Option<Vec<u8>>,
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
            generation: 0,
            read_retried: false,
            write_retried: false,
            restore: Restore::Waiting,
            answered: false,
            unwritten: None,
        }
    }

    fn load(&mut self, purpose: Reading) -> Send {
        self.reading = purpose;
        self.generation += 1;
        Send::Load { generation: self.generation }
    }

    /// Keeps `document` for the next write unless a newer one waits.
    fn requeue(&mut self, document: Vec<u8>) {
        if self.wanted.is_none() {
            self.wanted = Some(document);
        }
    }

    /// The link is Connected, for the first time or again. A read that was running is asked again (its answer, if it ever
    /// comes, is stale); with the revision known, what waits is sent.
    pub(crate) fn connected(&mut self) -> Option<Send> {
        self.read_retried = false;
        self.write_retried = false;
        match self.reading {
            Reading::No if self.known => self.take_write(),
            Reading::No => Some(self.load(Reading::Initial)),
            running => Some(self.load(running)),
        }
    }

    /// The delay after a failed first read is over: ask again, unless something else has read since.
    pub(crate) fn retry_read(&mut self) -> Option<Send> {
        (!self.known && self.reading == Reading::No).then(|| self.load(Reading::Initial))
    }

    /// The user changed the grid. A restore that has not happened is given up, so their layout is not replaced.
    pub(crate) fn touch(&mut self) {
        if self.restore != Restore::Done {
            self.restore = Restore::Done;
        }
    }

    /// The layout is now `document`. True when it is new, so the caller starts its debounce.
    pub(crate) fn changed(&mut self, document: Vec<u8>) -> bool {
        if self.unwritten.as_ref() == Some(&document) {
            return false;
        }
        self.unwritten = None;
        let newest = self.wanted.as_ref().or(self.in_flight.as_ref().map(|f| &f.document)).or(self.stored.as_ref());
        if self.read_only || newest == Some(&document) {
            return false;
        }
        self.wanted = Some(document);
        self.write_retried = false;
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

    /// `document` is the layout of a window whose stored one was refused: it is not written until a different one comes.
    pub(crate) fn leave_unwritten(&mut self, document: Option<Vec<u8>>) {
        self.wanted = None;
        self.unwritten = document;
    }

    /// True while a refused restore holds the stored layout back from being written.
    pub(crate) fn is_unwritten(&self) -> bool {
        self.unwritten.is_some()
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

    /// A document waits to be sent.
    pub(crate) fn has_wanted(&self) -> bool {
        self.wanted.is_some()
    }

    /// True once no restore is to come.
    pub(crate) fn restore_settled(&self) -> bool {
        self.restore == Restore::Done
    }

    /// True once the first read has answered or failed, whether or not the restore is settled by it.
    pub(crate) fn read_answered(&self) -> bool {
        self.answered
    }

    /// The number of the read in flight.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn generation(&self) -> u64 {
        self.generation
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
        self.answered |= self.reading == Reading::Initial;
        self.reading = Reading::No;
        if let Some(flight) = self.in_flight.take() {
            self.requeue(flight.document);
        }
    }

    /// A read answered. An answer to a read that was replaced is dropped.
    pub(crate) fn loaded(&mut self, generation: u64, result: Result<Loaded, Failure>) -> Option<Send> {
        if generation != self.generation || self.reading == Reading::No {
            return None;
        }
        let purpose = std::mem::replace(&mut self.reading, Reading::No);
        self.answered |= purpose == Reading::Initial;
        let loaded = match result {
            Ok(loaded) => loaded,
            Err(failure) => {
                // After a conflict the read is not asked again: the document waits for the next change or reconnect if the
                // failure may pass. A first read that may pass is asked once more after a delay; any other is asked when the link returns.
                if let Some(flight) = self.in_flight.take().filter(|_| failure == Failure::Transient) {
                    self.requeue(flight.document);
                }
                self.in_flight = None;
                let again = purpose == Reading::Initial && failure == Failure::Transient && !self.read_retried;
                self.read_retried |= again;
                return again.then_some(Send::LoadLater);
            }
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

    /// A write answered: the new revision, or why it failed.
    pub(crate) fn saved(&mut self, result: Result<u64, Failure>) -> Option<Send> {
        let flight = self.in_flight.take()?;
        match result {
            Ok(revision) => {
                self.revision = revision;
                self.stored = Some(flight.document);
                self.write_retried = false;
                self.take_write()
            }
            Err(Failure::Conflict) if !flight.retried => {
                self.in_flight = Some(flight);
                Some(self.load(Reading::Retry))
            }
            // The link is down or the call timed out: the document waits, and one delayed retry is armed (none again until the next
            // change or connection, so a host that stays down is not asked in a loop).
            Err(Failure::Transient) => {
                self.requeue(flight.document);
                let arm = !self.write_retried;
                self.write_retried = true;
                arm.then_some(Send::PutLater)
            }
            // A second conflict, or a document the host refuses: dropped; the next change tries again.
            Err(_) => self.take_write(),
        }
    }
}

#[cfg(test)]
#[path = "layout_sync_tests.rs"]
mod tests;
