//! The end of a turn: the second snapshot, the difference, the secret scan of what was added and
//! the baselines of the changed files; then the pair is released.

use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::SystemTime;

use fugue_transcript::{NoticeContent, NoticeMetadata, TurnDiffContent, TurnDiffMetadata, TURN_DIFF_UNAVAILABLE};
use futures::future::join_all;
use tokio::time::{timeout_at, Instant};

use super::baselines::{records, FILES_PER_TURN};
use super::item::{shared_fairly, shares, turn_diff_item, unavailable};
use super::left::{honest, Uncovered};
use super::scan::Collector;
use super::{candidates, How, Overlaps, Pin, Root, Started, Turns, BASELINE_FILE_CAP};
use crate::added::AddedScan;
use crate::diff::{Change, ChangeKind};
use crate::error::{self, Result};
use crate::limits::SkipReason;
use crate::repo::{Context, Repo, Slot};
use crate::text::go_lossy;
use tokio::sync::Semaphore;

/// What the end of a turn records.
pub struct TurnEnd {
    pub metadata: TurnDiffMetadata,
    pub content: Option<TurnDiffContent>,
    /// The `notice(possible_secret)` of the added lines, when there is a hit.
    pub notice: Option<(NoticeMetadata, NoticeContent)>,
    /// The secret scan did not cover everything the turn added: no hit does not mean there is none.
    pub scan_incomplete: bool,
    /// What was not covered and what was left out untouched, by reason, for the host to log.
    pub left: Uncovered,
}

impl TurnEnd {
    /// What a turn records when nothing of it could be read, or none was taken.
    pub fn unavailable() -> Self {
        Self { metadata: unavailable(), content: None, notice: None, scan_incomplete: true, left: Uncovered::default() }
    }
}

/// The changes of one directory between the two trees of a turn.
struct Ended {
    label: String,
    repo: Arc<Repo>,
    before: String,
    after: String,
    changes: Vec<Change>,
    left: Uncovered,
    /// How often a rule had come to cover a recorded file when the end was taken.
    drops: u64,
    /// The repositories inside this directory that a snapshot of the turn did not record.
    unseen: Vec<PathBuf>,
}

fn prefixed(label: &str, path: &[u8]) -> Vec<u8> {
    if label.is_empty() {
        return path.to_vec();
    }
    let mut out = label.as_bytes().to_vec();
    out.push(b'/');
    out.extend_from_slice(path);
    out
}

impl Turns {
    async fn end_root(&self, context: &Context, id: &str, started: &Started, deadline: Instant, own: &Semaphore) -> Result<Ended> {
        let repo = Arc::clone(&started.repo);
        let end = self.capture_one(context, &repo, id, Slot::After, &started.below, How::Turn(deadline), own).await?;
        let lease = repo.lock().await?;
        let changes = repo.diff(context, &lease, &started.start.tree, &end.tree).await?;
        // A clock that went back cannot say which file times came before the start.
        let taken: Option<SystemTime> = (self.clock.now() >= started.taken).then_some(started.taken);
        let (changes, left) = honest(changes, &started.start, &end, taken);
        let skipped = [&started.start, &end].into_iter().flat_map(|capture| {
            let nested = capture.skipped.iter().filter(|skip| skip.reason == SkipReason::NestedRepo).map(|skip| &skip.path);
            nested.chain(capture.nested.iter())
        });
        let unseen = skipped.map(|dir| repo.work_tree.join(std::ffi::OsStr::from_bytes(dir))).collect();
        let (label, before) = (started.label.clone(), started.start.tree.clone());
        Ok(Ended { label, repo, before, after: end.tree, changes, left, drops: end.drops, unseen })
    }
}

/// Ends the turn in the overlap registry also when the caller stops waiting.
struct Closing<'a>(&'a Overlaps, &'a str, &'a str);

impl Drop for Closing<'_> {
    fn drop(&mut self) {
        self.0.end(self.1, self.2);
    }
}

impl Turns {
    /// The `turn_diff` of a turn that ends, from the snapshot `begin` gave, which is released. It
    /// never fails: what could not be read is partial or unavailable.
    pub async fn end(&self, session: &str, turn: &str, id: Option<&str>) -> TurnEnd {
        let closing = Closing(&self.overlaps, session, turn);
        let taken = id.and_then(|id| {
            let mut pins = self.pins();
            pins.get(id).filter(|pin| pin.session == session)?;
            // Marked before the snapshot is taken out, so its refs stay until they are compared.
            let under_way = self.under_way(id);
            pins.remove(id).map(|pin| (pin, under_way))
        });
        let deadline = Instant::now() + self.store.limits().turn_cap;
        let context = match &taken {
            Some((pin, _)) => {
                let paths: Vec<&Path> = pin.roots.iter().map(|started| started.repo.work_tree.as_path()).collect();
                timeout_at(deadline, self.context(&paths)).await.ok().and_then(Result::ok)
            }
            None => None,
        };
        let mut out = match (&taken, &context) {
            (Some((pin, _)), Some(context)) => self.changes(context, session, turn, pin, deadline).await,
            _ => TurnEnd::unavailable(),
        };
        // What this turn changed is not known, so nothing kept of an earlier one can be trusted.
        if out.metadata.status == TURN_DIFF_UNAVAILABLE {
            if let Some((pin, _)) = &taken {
                let recorded = pin.roots.iter().map(|started| started.repo.work_tree.clone());
                let roots: Vec<PathBuf> = recorded.chain(pin.lost.iter().cloned()).collect();
                self.baselines.stale(session, pin.started, &[], &roots);
            }
            self.baselines.drop_session(session);
        }
        // Read after the end snapshot: a turn that started meanwhile met this one.
        out.metadata.overlapped = closing.0.end(session, turn);
        let holders = taken.as_ref().map(|(pin, _)| pin.holders.clone()).unwrap_or_default();
        // Released first: what this turn's start held may now be pruned.
        drop(taken);
        if let Some(context) = &context {
            self.prune(context, &holders, deadline).await;
        }
        out
    }

    /// The changes, the scan and the baselines, all within one time cap.
    async fn changes(&self, context: &Context, session: &str, turn: &str, pin: &Pin, deadline: Instant) -> TurnEnd {
        let id = pin.id.as_str();
        let own = self.own_places();
        let own = &own;
        // Made before they are joined: a closure inside would not be `Send` for every lifetime.
        let jobs: Vec<_> =
            pin.roots.iter().map(|started| timeout_at(deadline, self.end_root(context, id, started, deadline, own))).collect();
        let mut left = Uncovered { directories_missed_at_start: pin.missing.len(), ..Uncovered::default() };
        let mut roots = Vec::with_capacity(pin.roots.len());
        let mut missed = Vec::new();
        for (root, started) in join_all(jobs).await.into_iter().zip(&pin.roots) {
            match root {
                Ok(Ok(root)) => roots.push(root),
                _ => missed.push(started.repo.work_tree.clone()),
            }
        }
        left.directories_missed_at_end = missed.len();
        if roots.is_empty() {
            return TurnEnd::unavailable();
        }
        roots.iter().for_each(|root| left.add(&root.left));
        let skipped = left.counted();
        let groups = roots
            .iter()
            .map(|root| root.changes.iter().map(|change| Change { path: prefixed(&root.label, &change.path), ..change.clone() }).collect())
            .collect();
        let (metadata, content) = turn_diff_item(&shared_fairly(groups), skipped);
        let (notice, finished) = self.scan(context, &roots, deadline, &mut left).await;
        // A directory that was not recorded may hold changes of this turn.
        if left.directories_missed_at_start + left.directories_missed_at_end > 0 {
            self.baselines.drop_session(session);
        }
        // What could not be seen may hold changes: the repositories no directory of this turn
        // records (a capture does not list those that have one), and the directories the start or
        // the end missed.
        missed.extend(pin.lost.iter().cloned());
        missed.extend(roots.iter().flat_map(|root| root.unseen.iter().cloned()));
        self.baselines.stale(session, pin.started, &[], &missed);
        self.keep_baselines(context, session, turn, pin.started, &roots, deadline).await;
        TurnEnd { metadata, content, notice, scan_incomplete: !finished || skipped > 0, left }
    }

    /// The secret scan of the added lines, with one byte budget for all directories. Says whether
    /// it covered them all, and notes in `left` why not.
    async fn scan(
        &self,
        context: &Context,
        roots: &[Ended],
        deadline: Instant,
        left: &mut Uncovered,
    ) -> (Option<(NoticeMetadata, NoticeContent)>, bool) {
        if !roots.iter().any(|root| root.changes.iter().any(|change| change.added != 0)) {
            return (None, true);
        }
        let limits = self.store.limits();
        let mut collector = Collector::default();
        let mut scan = AddedScan::default();
        let work = async {
            for root in roots.iter().filter(|root| root.changes.iter().any(|change| change.added != 0)) {
                let lease = root.repo.lock().await?;
                let mut visit = |line: crate::added::AddedLine<'_>| {
                    let path = go_lossy(&prefixed(&root.label, line.path));
                    collector.visit(&path, &line);
                };
                root.repo.added_lines(context, &lease, &root.before, &root.after, limits.scan_bytes, &mut scan, &mut visit).await?;
                if scan.truncated && scan.bytes >= limits.scan_bytes {
                    break;
                }
            }
            Ok::<(), error::Error>(())
        };
        let ran = timeout_at(deadline, work).await;
        left.scan_time_cap = ran.is_err();
        left.scan_failed = matches!(ran, Ok(Err(_)));
        let finished = matches!(ran, Ok(Ok(())));
        left.scan_long_line = scan.long_line;
        left.scan_byte_budget = scan.over_budget;
        left.binary_files = scan.binary;
        // What git takes for binary, as a text with a NUL byte, is not read.
        let covered = finished && !scan.truncated && scan.binary == 0;
        (collector.notice(scan, !finished), covered)
    }

    /// Copies the start-of-turn content of the changed files out of the trees before they are
    /// released. A read that fails or is late keeps nothing.
    async fn keep_baselines(&self, context: &Context, session: &str, turn: &str, started: u64, roots: &[Ended], deadline: Instant) {
        // Every changed file first: one that gets no new baseline (deleted, binary, past the count,
        // a failed or late read) must not keep the one of an earlier turn.
        let changed = roots
            .iter()
            .flat_map(|root| root.changes.iter().map(|change| root.repo.work_tree.join(std::ffi::OsStr::from_bytes(&change.path))));
        self.baselines.stale(session, started, &changed.collect::<Vec<_>>(), &[]);
        let work = async {
            let mut entries = Vec::new();
            let counts: Vec<usize> = roots.iter().map(|root| candidates(&root.changes).count()).collect();
            for (root, share) in roots.iter().zip(shares(&counts, FILES_PER_TURN)) {
                let kept: Vec<&Change> = candidates(&root.changes).take(share).collect();
                let changed: Vec<Vec<u8>> = kept.iter().filter(|c| c.kind == ChangeKind::Modified).map(|c| c.path.clone()).collect();
                let blobs = if changed.is_empty() {
                    Default::default()
                } else {
                    let lease = root.repo.lock().await?;
                    root.repo.blobs(context, &lease, &root.before, &changed, BASELINE_FILE_CAP).await?
                };
                let below = |path: Vec<u8>| root.repo.work_tree.join(std::ffi::OsStr::from_bytes(&path));
                entries.push(records(turn, &kept, &blobs).into_iter().map(|(path, entry)| (below(path), entry)).collect());
            }
            Ok::<_, error::Error>(interleaved(entries))
        };
        if let Ok(Ok(entries)) = timeout_at(deadline, work).await {
            // A rule may have come to cover a file since the end of this turn was taken.
            let fresh = |path: &Path| {
                let holds = roots.iter().filter(|root| path.starts_with(&root.repo.work_tree));
                holds.into_iter().all(|root| root.repo.drops.load(Ordering::Acquire) == root.drops)
            };
            self.baselines.put(session, started, entries, fresh);
        }
    }
}

/// One of each list in turn: what a session cannot hold then leaves every directory alike.
fn interleaved<T>(lists: Vec<Vec<T>>) -> Vec<T> {
    let mut lists: Vec<_> = lists.into_iter().map(Vec::into_iter).collect();
    let mut out = Vec::new();
    loop {
        let before = out.len();
        out.extend(lists.iter_mut().filter_map(Iterator::next));
        if out.len() == before {
            return out;
        }
    }
}

/// The directories as the overlap registry takes them.
impl AsRef<std::path::Path> for Root {
    fn as_ref(&self) -> &std::path::Path {
        &self.path
    }
}
