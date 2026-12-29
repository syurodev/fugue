//! The drawings of the transcript's diagrams (FUG-701), without GPUI: which are ready, failed, being drawn or waiting,
//! and which are on screen. At most [`AT_ONCE`] are drawn at a time and each block waits for one at most.
//!
//! What the pictures take is bounded two ways. Those on screen are held by their blocks and are never thrown out, and
//! together they take at most [`HELD_BYTES`]: a block whose picture would pass that is told there is no room, and asks
//! again only when another lets go. With what is held, at most [`KEPT_BYTES`] are kept of the rest.

/// The most drawings made at once.
pub const AT_ONCE: usize = 2;
/// The most the pictures blocks show take together.
pub const HELD_BYTES: usize = 96 * 1024 * 1024;
/// The most bytes of pictures kept when nobody shows them. The least recently looked at goes first.
pub const KEPT_BYTES: usize = 64 * 1024 * 1024;
const KEPT_FAILURES: usize = 256;

/// What a picture is made of. A theme change, another size or display makes another key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DiagramKey {
    /// A hash of the source, and its length.
    pub source: (u64, usize),
    /// A hash of the colours.
    pub look: u64,
    /// The most pixels wide and high.
    pub width: u32,
    pub height: u32,
    /// The display's scale, in percent.
    pub scale: u32,
    /// The zoom view's: not counted with the blocks' and not kept once it closes.
    pub zoom: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Drawing<P> {
    Ready(P),
    /// Not tried again until the source, the colours or, where it may help, the size changes.
    Failed(String),
    /// What is on screen already takes all the pictures may.
    NoRoom,
    Pending,
}

struct Waiting<J> {
    owner: u64,
    key: DiagramKey,
    /// The block is in view, not only near it.
    seen: bool,
    job: J,
}

pub(crate) struct Drawings<P, J> {
    /// The least recently looked at first.
    ready: Vec<(DiagramKey, P, usize)>,
    /// The key, whether it failed at every size, and the reason.
    failed: Vec<(DiagramKey, bool, String)>,
    running: Vec<(u64, DiagramKey)>,
    /// The oldest first.
    waiting: Vec<Waiting<J>>,
    /// Which picture each block shows.
    held: Vec<(u64, DiagramKey)>,
    /// Which picture each block has asked for and not yet got: it is not thrown out before the block looks.
    wished: Vec<(u64, DiagramKey)>,
    /// Counts the vault's locks: what was asked before one is thrown away.
    generation: u64,
    /// Counts the pictures let go.
    freed: u64,
}

impl<P, J> Default for Drawings<P, J> {
    fn default() -> Self {
        Self {
            ready: Vec::new(),
            failed: Vec::new(),
            running: Vec::new(),
            waiting: Vec::new(),
            held: Vec::new(),
            wished: Vec::new(),
            generation: 0,
            freed: 0,
        }
    }
}

impl<P: Clone, J> Drawings<P, J> {
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn freed(&self) -> u64 {
        self.freed
    }

    fn is_held(&self, key: &DiagramKey) -> bool {
        self.held.iter().any(|(_, held)| held == key)
    }

    /// What the blocks other than `owner` hold, without the picture of `key`.
    fn held_bytes(&self, owner: u64, key: &DiagramKey) -> usize {
        let held = |k: &DiagramKey| !k.zoom && k != key && self.held.iter().any(|(o, held)| *o != owner && held == k);
        self.ready.iter().filter(|(k, ..)| held(k)).map(|(.., bytes)| bytes).sum()
    }

    fn known(&mut self, owner: u64, key: &DiagramKey) -> Option<Drawing<P>> {
        if let Some(at) = self.ready.iter().position(|(k, ..)| k == key) {
            if !key.zoom && self.held_bytes(owner, key).saturating_add(self.ready[at].2) > HELD_BYTES {
                return Some(Drawing::NoRoom);
            }
            let was = self.held.iter().find(|(o, _)| *o == owner).map(|(_, held)| *held);
            let smaller = self.ready.iter().any(|(k, .., bytes)| Some(*k) == was && *bytes > self.ready[at].2);
            self.freed += u64::from(smaller);
            let kept = self.ready.remove(at);
            let picture = kept.1.clone();
            self.ready.push(kept);
            self.held.retain(|(o, _)| *o != owner);
            self.held.push((owner, *key));
            return Some(Drawing::Ready(picture));
        }
        let failed = |(k, every, _): &&(DiagramKey, bool, String)| k == key || (*every && k.source == key.source && k.look == key.look);
        self.failed.iter().find(failed).map(|(.., reason)| Drawing::Failed(reason.clone()))
    }

    /// The block `owner` wants the picture of `key`. What it waited for before is given up; what it shows stays its
    /// own until the new one is there.
    pub(crate) fn want(&mut self, owner: u64, key: DiagramKey, seen: bool, job: impl FnOnce() -> J) -> Drawing<P> {
        let waited = self.waiting.iter().position(|w| w.owner == owner);
        self.wished.retain(|(o, _)| *o != owner);
        if let Some(known) = self.known(owner, &key) {
            // Told there is none: what the block showed is no longer its own.
            if matches!(known, Drawing::Failed(_) | Drawing::NoRoom) {
                self.let_go(owner);
            }
            waited.map(|at| self.waiting.remove(at));
            return known;
        }
        match waited {
            Some(at) if self.waiting[at].key == key => self.waiting[at].seen = seen,
            _ => {
                waited.map(|at| self.waiting.remove(at));
                if !self.running.contains(&(self.generation, key)) {
                    self.waiting.push(Waiting { owner, key, seen, job: job() });
                }
            }
        }
        self.wished.push((owner, key));
        Drawing::Pending
    }

    fn there(&self, key: &DiagramKey) -> bool {
        self.running.contains(&(self.generation, *key)) || self.ready.iter().any(|(k, ..)| k == key)
    }

    /// The next job to run, if there is room for one: what is in view before what is only near it.
    pub(crate) fn start(&mut self) -> Option<(DiagramKey, J)> {
        if self.running.len() >= AT_ONCE {
            return None;
        }
        while !self.waiting.is_empty() {
            let next = self.waiting.iter().position(|w| w.seen).unwrap_or(0);
            let Waiting { key, job, .. } = self.waiting.remove(next);
            // Another block asked for the same picture: it finds it when it is there.
            if !self.there(&key) {
                self.running.push((self.generation, key));
                return Some((key, job));
            }
        }
        None
    }

    /// A job of `generation` ended. Returns the pictures no longer kept, whose textures are to be released.
    pub(crate) fn finished(&mut self, generation: u64, key: DiagramKey, result: Result<(P, usize), (String, bool)>) -> Vec<P> {
        self.running.retain(|run| *run != (generation, key));
        if generation != self.generation {
            return result.ok().map(|(picture, _)| picture).into_iter().collect();
        }
        match result {
            // The zoom view it was for is closed or asks for another one: nothing would show it.
            Ok((picture, _)) if key.zoom && !self.wished.iter().any(|(_, wish)| *wish == key) => return vec![picture],
            Ok((picture, bytes)) => self.ready.push((key, picture, bytes)),
            Err((reason, every_size)) => {
                self.failed.push((key, every_size, reason));
                if self.failed.len() > KEPT_FAILURES {
                    self.failed.remove(0);
                }
            }
        }
        self.trim(Some(key))
    }

    /// Throws out what nobody shows, the oldest first, until the rest is within the bound; `new` has not been looked
    /// at yet and stays.
    fn trim(&mut self, new: Option<DiagramKey>) -> Vec<P> {
        let mut gone = Vec::new();
        while self.ready.iter().map(|(.., bytes)| bytes).sum::<usize>() > KEPT_BYTES {
            let spare = |key: &DiagramKey| Some(*key) != new && !self.is_held(key) && !self.wished.iter().any(|(_, wish)| wish == key);
            let Some(at) = self.ready.iter().position(|(key, ..)| spare(key)) else { break };
            gone.push(self.ready.remove(at).1);
        }
        gone
    }

    fn let_go(&mut self, owner: u64) {
        let held = self.held.len();
        self.held.retain(|(o, _)| *o != owner);
        if held != self.held.len() {
            self.freed += 1;
        }
    }

    /// The block is gone from view: it shows nothing, and nothing is drawn for it that has not started.
    pub(crate) fn release(&mut self, owner: u64) -> Vec<P> {
        self.waiting.retain(|w| w.owner != owner);
        self.wished.retain(|(o, _)| *o != owner);
        self.let_go(owner);
        let mut gone = Vec::new();
        while let Some(at) = self.ready.iter().position(|(key, ..)| key.zoom && !self.is_held(key)) {
            gone.push(self.ready.remove(at).1);
        }
        gone.extend(self.trim(None));
        gone
    }

    /// The vault locked: nothing made from a transcript stays, and what is being drawn is thrown away when it ends.
    pub(crate) fn lock(&mut self) -> Vec<P> {
        self.generation += 1;
        self.waiting.clear();
        self.failed.clear();
        self.held.clear();
        self.wished.clear();
        self.ready.drain(..).map(|(_, picture, _)| picture).collect()
    }
}

#[cfg(test)]
mod tests;
