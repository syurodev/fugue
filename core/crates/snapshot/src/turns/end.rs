//! The end of a turn: the second snapshot, the difference, the secret scan of what was added and
//! the baselines of the changed files; then the pair is released.

use std::collections::HashSet;
use std::os::unix::ffi::OsStrExt;
use std::sync::Arc;

use fugue_transcript::{NoticeContent, NoticeMetadata, TurnDiffContent, TurnDiffMetadata};
use futures::future::join_all;
use tokio::time::{timeout_at, Instant};

use super::baselines::{records, FILES_PER_TURN};
use super::item::{shared_fairly, shares, turn_diff_item, unavailable};
use super::scan::Collector;
use super::{candidates, Overlaps, Pin, Root, Started, Turns, BASELINE_FILE_CAP};
use crate::added::AddedScan;
use crate::diff::{Change, ChangeKind};
use crate::error::{self, Result};
use crate::limits::{Skip, SkipReason};
use crate::repo::{Captured, Context, Repo, Slot};
use crate::text::go_lossy;

/// What the end of a turn records.
pub struct TurnEnd {
    pub metadata: TurnDiffMetadata,
    pub content: Option<TurnDiffContent>,
    /// The `notice(possible_secret)` of the added lines, when there is a hit.
    pub notice: Option<(NoticeMetadata, NoticeContent)>,
    /// The secret scan did not cover everything the turn added: no hit does not mean there is none.
    pub scan_incomplete: bool,
}

/// The changes of one directory between the two trees of a turn.
struct Ended {
    label: String,
    repo: Arc<Repo>,
    before: String,
    after: String,
    changes: Vec<Change>,
    skipped: usize,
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

/// The names a snapshot could not hold, for the reasons given.
fn unrecorded<'a>(skips: &'a [Skip], reasons: &'a [SkipReason]) -> impl Iterator<Item = &'a [u8]> {
    skips.iter().filter(move |skip| reasons.contains(&skip.reason)).map(|skip| skip.path.as_slice())
}

fn within(path: &[u8], dir: &[u8]) -> bool {
    path.strip_prefix(dir).is_some_and(|rest| rest.is_empty() || rest.starts_with(b"/"))
}

fn is_ignore_file(path: &[u8]) -> bool {
    path.split(|b| *b == b'/').next_back() == Some(b".gitignore")
}

/// The changes the turn made, and how much was left out. A file one snapshot could not hold was
/// not deleted or created by the turn: its one-sided change is dropped and counted. When what is
/// recorded changed for another reason than the files (a rule, a repository that came or went)
/// the result is counted short.
fn honest(changes: Vec<Change>, start: &Captured, end: &Captured) -> (Vec<Change>, usize) {
    let missed = [SkipReason::TooLarge, SkipReason::Unreadable, SkipReason::Refused, SkipReason::NestedRepo];
    let before: Vec<&[u8]> = unrecorded(&start.skipped, &missed).chain(start.nested.iter().map(Vec::as_slice)).collect();
    let hidden = [SkipReason::TooLarge, SkipReason::Ignored, SkipReason::Excluded];
    let after: HashSet<&[u8]> = unrecorded(&end.skipped, &hidden).collect();
    let rules_changed = start.rules != end.rules || changes.iter().any(|change| is_ignore_file(&change.path));
    let appeared = end.nested.iter().filter(|dir| !start.nested.contains(dir)).count();
    let mut skipped = end.skipped.len() + appeared + usize::from(start.incomplete || end.incomplete) + usize::from(rules_changed);
    let kept = changes
        .into_iter()
        .filter(|change| match change.kind {
            ChangeKind::Deleted => !after.contains(change.path.as_slice()),
            ChangeKind::Added if before.iter().any(|path| within(&change.path, path)) => {
                skipped += 1;
                false
            }
            ChangeKind::Added | ChangeKind::Modified => true,
        })
        .collect();
    (kept, skipped)
}

impl Turns {
    async fn end_root(&self, context: &Context, id: &str, started: &Started, deadline: Instant) -> Result<Ended> {
        let repo = Arc::clone(&started.repo);
        let end = self.capture_one(context, &repo, id, Slot::After, &started.below, Some(deadline)).await?;
        let lease = repo.lock().await?;
        let changes = repo.diff(context, &lease, &started.start.tree, &end.tree).await?;
        let (changes, skipped) = honest(changes, &started.start, &end);
        Ok(Ended { label: started.label.clone(), repo, before: started.start.tree.clone(), after: end.tree, changes, skipped })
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
        let mut out = match &taken {
            Some((pin, _)) => self.changes(session, turn, pin).await,
            None => failed(),
        };
        // Read after the end snapshot: a turn that started meanwhile met this one.
        out.metadata.overlapped = closing.0.end(session, turn);
        out
    }

    /// The changes, the scan and the baselines, all within one time cap.
    async fn changes(&self, session: &str, turn: &str, pin: &Pin) -> TurnEnd {
        let deadline = Instant::now() + self.store.limits().turn_cap;
        let Ok(Ok(context)) = timeout_at(deadline, self.store.context()).await else { return failed() };
        let id = pin.id.as_str();
        let context = &context;
        // Made before they are joined: a closure inside would not be `Send` for every lifetime.
        let jobs: Vec<_> = pin.roots.iter().map(|started| timeout_at(deadline, self.end_root(context, id, started, deadline))).collect();
        let mut missing = pin.missing;
        let mut roots = Vec::with_capacity(pin.roots.len());
        for root in join_all(jobs).await {
            match root {
                Ok(Ok(root)) => roots.push(root),
                _ => missing += 1,
            }
        }
        if roots.is_empty() {
            return failed();
        }
        let skipped = missing + roots.iter().map(|root| root.skipped).sum::<usize>();
        let groups = roots
            .iter()
            .map(|root| root.changes.iter().map(|change| Change { path: prefixed(&root.label, &change.path), ..change.clone() }).collect())
            .collect();
        let (metadata, content) = turn_diff_item(&shared_fairly(groups), skipped);
        let (notice, finished) = self.scan(context, &roots, deadline).await;
        self.keep_baselines(context, session, turn, &roots, deadline).await;
        TurnEnd { metadata, content, notice, scan_incomplete: !finished || skipped > 0 }
    }

    /// The secret scan of the added lines, with one byte budget for all directories. Says whether
    /// it covered them all.
    async fn scan(&self, context: &Context, roots: &[Ended], deadline: Instant) -> (Option<(NoticeMetadata, NoticeContent)>, bool) {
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
        let finished = matches!(timeout_at(deadline, work).await, Ok(Ok(())));
        let covered = finished && !scan.truncated;
        (collector.notice(scan, !finished), covered)
    }

    /// Copies the start-of-turn content of the changed files out of the trees before they are
    /// released. A read that fails or is late keeps nothing.
    async fn keep_baselines(&self, context: &Context, session: &str, turn: &str, roots: &[Ended], deadline: Instant) {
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
            self.baselines.put(session, entries);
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

/// What a turn records when nothing could be read.
fn failed() -> TurnEnd {
    TurnEnd { metadata: unavailable(), content: None, notice: None, scan_incomplete: true }
}

/// The directories as the overlap registry takes them.
impl AsRef<std::path::Path> for Root {
    fn as_ref(&self) -> &std::path::Path {
        &self.path
    }
}
