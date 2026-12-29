//! The drawings of the transcript's diagrams (FUG-701), without GPUI: which are ready, failed, being drawn or waiting.
//! At most [`AT_ONCE`] are drawn at a time, each block waits for one at most, and the pictures kept are bounded.

/// The most drawings made at once.
pub const AT_ONCE: usize = 2;
/// The most bytes of pictures kept. The least recently looked at goes first.
pub const KEPT_BYTES: usize = 64 * 1024 * 1024;
const KEPT_FAILURES: usize = 256;

/// What a picture is made of. A theme change, another width or display makes another key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DiagramKey {
    /// A hash of the source, and its length.
    pub source: (u64, usize),
    /// A hash of the colours.
    pub look: u64,
    /// The most pixels wide.
    pub width: u32,
    /// The display's scale, in percent.
    pub scale: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Drawing<P> {
    Ready(P),
    /// Not tried again until the source or the colours change.
    Failed(String),
    Pending,
}

pub(crate) struct Drawings<P, J> {
    /// The least recently looked at first.
    ready: Vec<(DiagramKey, P, usize)>,
    failed: Vec<((u64, usize), u64, String)>,
    running: Vec<DiagramKey>,
    /// The oldest first.
    waiting: Vec<(u64, DiagramKey, J)>,
}

impl<P, J> Default for Drawings<P, J> {
    fn default() -> Self {
        Self { ready: Vec::new(), failed: Vec::new(), running: Vec::new(), waiting: Vec::new() }
    }
}

impl<P: Clone, J> Drawings<P, J> {
    fn known(&mut self, key: &DiagramKey) -> Option<Drawing<P>> {
        if let Some(at) = self.ready.iter().position(|(k, ..)| k == key) {
            let kept = self.ready.remove(at);
            let picture = kept.1.clone();
            self.ready.push(kept);
            return Some(Drawing::Ready(picture));
        }
        let failed = self.failed.iter().find(|(source, look, _)| *source == key.source && *look == key.look);
        failed.map(|(.., reason)| Drawing::Failed(reason.clone()))
    }

    /// The block `owner` wants the picture of `key`. What it waited for before is given up.
    pub(crate) fn want(&mut self, owner: u64, key: DiagramKey, job: impl FnOnce() -> J) -> Drawing<P> {
        let waited = self.waiting.iter().position(|(o, ..)| *o == owner);
        if let Some(known) = self.known(&key) {
            waited.map(|at| self.waiting.remove(at));
            return known;
        }
        match waited {
            Some(at) if self.waiting[at].1 == key => {}
            _ => {
                waited.map(|at| self.waiting.remove(at));
                if !self.running.contains(&key) {
                    self.waiting.push((owner, key, job()));
                }
            }
        }
        Drawing::Pending
    }

    /// The next job to run, if there is room for one.
    pub(crate) fn start(&mut self) -> Option<(DiagramKey, J)> {
        if self.running.len() >= AT_ONCE {
            return None;
        }
        while !self.waiting.is_empty() {
            let (_, key, job) = self.waiting.remove(0);
            // Another block asked for the same picture: it finds it when it is there.
            if !self.running.contains(&key) && self.known(&key).is_none() {
                self.running.push(key);
                return Some((key, job));
            }
        }
        None
    }

    /// A job ended. Returns the pictures no longer kept, whose textures are to be released.
    pub(crate) fn finished(&mut self, key: DiagramKey, result: Result<(P, usize), String>) -> Vec<P> {
        self.running.retain(|k| *k != key);
        match result {
            Ok((picture, bytes)) => self.ready.push((key, picture, bytes)),
            Err(reason) => {
                self.failed.push((key.source, key.look, reason));
                if self.failed.len() > KEPT_FAILURES {
                    self.failed.remove(0);
                }
            }
        }
        let mut gone = Vec::new();
        while self.ready.len() > 1 && self.ready.iter().map(|(.., bytes)| bytes).sum::<usize>() > KEPT_BYTES {
            gone.push(self.ready.remove(0).1);
        }
        gone
    }

    /// The block is gone from view: nothing is drawn for it that has not started.
    pub(crate) fn release(&mut self, owner: u64) {
        self.waiting.retain(|(o, ..)| *o != owner);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(n: u64) -> DiagramKey {
        DiagramKey { source: (n, 1), look: 0, width: 600, scale: 200 }
    }

    type Test = Drawings<u64, ()>;

    #[test]
    fn two_run_at_once_and_a_block_waits_for_one_picture_only() {
        let mut d = Test::default();
        for owner in 1..=3 {
            assert_eq!(d.want(owner, key(owner), || ()), Drawing::Pending);
        }
        assert_eq!(d.start().map(|s| s.0), Some(key(1)));
        assert_eq!(d.start().map(|s| s.0), Some(key(2)));
        assert_eq!(d.start(), None);
        // The third block wants another one now: the first wish is gone.
        d.want(3, key(4), || ());
        d.finished(key(1), Ok((1, 4)));
        assert_eq!(d.start().map(|s| s.0), Some(key(4)));
        assert_eq!(d.want(9, key(1), || ()), Drawing::Ready(1));
    }

    #[test]
    fn a_released_block_is_not_drawn_and_the_same_picture_is_drawn_once() {
        let mut d = Test::default();
        d.want(1, key(1), || ());
        d.release(1);
        assert_eq!(d.start(), None);
        d.want(1, key(2), || ());
        d.want(2, key(2), || ());
        assert!(d.start().is_some());
        assert_eq!(d.start(), None);
        d.want(3, key(2), || panic!("it runs already"));
    }

    #[test]
    fn a_failure_is_kept_for_the_source_and_its_colours() {
        let mut d = Test::default();
        d.want(1, key(1), || ());
        d.start();
        d.finished(key(1), Err("no".into()));
        assert_eq!(d.want(1, DiagramKey { width: 900, ..key(1) }, || ()), Drawing::Failed("no".into()));
        assert_eq!(d.want(1, DiagramKey { look: 7, ..key(1) }, || ()), Drawing::Pending);
    }

    #[test]
    fn the_pictures_kept_are_bounded_and_the_least_looked_at_goes() {
        let mut d = Test::default();
        let third = KEPT_BYTES / 3 + 1;
        assert!(d.finished(key(1), Ok((1, third))).is_empty());
        assert!(d.finished(key(2), Ok((2, third))).is_empty());
        d.want(1, key(1), || ());
        assert_eq!(d.finished(key(3), Ok((3, third))), [2]);
        // One picture over the whole bound is still shown.
        assert_eq!(d.finished(key(4), Ok((4, KEPT_BYTES + 1))).len(), 2);
        assert_eq!(d.want(1, key(4), || ()), Drawing::Ready(4));
    }
}
