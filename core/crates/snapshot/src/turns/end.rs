//! The end of a turn: the second snapshot, the difference, the secret scan of what was added and
//! the baselines of the changed files; then the pair is released.

use std::collections::HashSet;
use std::os::unix::ffi::OsStrExt;
use std::sync::Arc;

use fugue_transcript::{NoticeContent, NoticeMetadata, TurnDiffContent, TurnDiffMetadata};
use futures::stream::{self, StreamExt};
use tokio::time::{timeout_at, Instant};

use super::baselines::{records, FILES_PER_TURN};
use super::item::{turn_diff_item, unavailable};
use super::scan::Collector;
use super::{candidates, Overlaps, Pin, Root, Started, Turns, BASELINE_FILE_CAP};
use crate::added::AddedScan;
use crate::diff::{Change, ChangeKind};
use crate::error::{self, Result};
use crate::limits::{Skip, SkipReason};
use crate::repo::{Context, Repo, Slot};
use crate::text::go_lossy;

/// What the end of a turn records.
pub struct TurnEnd {
    pub metadata: TurnDiffMetadata,
    pub content: Option<TurnDiffContent>,
    /// The `notice(possible_secret)` of the added lines, when there is a hit.
    pub notice: Option<(NoticeMetadata, NoticeContent)>,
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

fn unrecorded(skips: &[Skip], also_unreadable: bool) -> HashSet<&[u8]> {
    let lost = |skip: &&Skip| skip.reason == SkipReason::TooLarge || (also_unreadable && skip.reason == SkipReason::Unreadable);
    skips.iter().filter(lost).map(|skip| skip.path.as_slice()).collect()
}

/// A file one snapshot could not hold was not deleted or created by the turn: its one-sided change
/// is left out and counted skipped.
fn honest(changes: Vec<Change>, start: &[Skip], end: &[Skip]) -> (Vec<Change>, usize) {
    let (before, after) = (unrecorded(start, true), unrecorded(end, false));
    let mut skipped = end.len();
    let kept = changes
        .into_iter()
        .filter(|change| match change.kind {
            ChangeKind::Deleted => !after.contains(change.path.as_slice()),
            ChangeKind::Added if before.contains(change.path.as_slice()) => {
                skipped += 1;
                false
            }
            ChangeKind::Added | ChangeKind::Modified => true,
        })
        .collect();
    (kept, skipped)
}

async fn end_root(context: &Context, id: &str, start: &Started) -> Result<Ended> {
    let repo = Arc::clone(&start.repo);
    // The directory must still be the one the start recorded.
    if std::fs::canonicalize(&repo.work_tree).ok().as_ref() != Some(&repo.work_tree) {
        return Err(error::unavailable("the project moved during the turn"));
    }
    let end = repo.capture(context, id, Slot::After).await?;
    let lease = repo.lock().await?;
    let changes = repo.diff(context, &lease, &start.tree, &end.tree).await?;
    let (changes, skipped) = honest(changes, &start.skipped, &end.skipped);
    Ok(Ended { label: start.label.clone(), repo, before: start.tree.clone(), after: end.tree, changes, skipped })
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
            None => TurnEnd { metadata: unavailable(), content: None, notice: None },
        };
        // Read after the end snapshot: a turn that started meanwhile met this one.
        out.metadata.overlapped = closing.0.end(session, turn);
        out
    }

    async fn changes(&self, session: &str, turn: &str, pin: &Pin) -> TurnEnd {
        let failed = TurnEnd { metadata: unavailable(), content: None, notice: None };
        let deadline = Instant::now() + self.store.limits().turn_cap;
        let Ok(Ok(context)) = timeout_at(deadline, self.store.context()).await else { return failed };
        let id = pin.id.as_str();
        let context = &context;
        // Made before the stream: a closure inside it would not be `Send` for every lifetime.
        let jobs: Vec<_> = pin.roots.iter().map(|start| timeout_at(deadline, end_root(context, id, start))).collect();
        let ended: Vec<_> = stream::iter(jobs).buffered(self.store.limits().concurrency).collect().await;
        let mut missing = pin.missing;
        let mut roots = Vec::with_capacity(ended.len());
        for root in ended {
            match root {
                Ok(Ok(root)) => roots.push(root),
                _ => missing += 1,
            }
        }
        if roots.is_empty() {
            return failed;
        }
        let skipped = missing + roots.iter().map(|root| root.skipped).sum::<usize>();
        let all: Vec<Change> = roots
            .iter()
            .flat_map(|root| root.changes.iter().map(|change| Change { path: prefixed(&root.label, &change.path), ..change.clone() }))
            .collect();
        let (metadata, content) = turn_diff_item(&all, skipped);
        let notice = self.scan(context, &roots).await;
        self.keep_baselines(context, session, turn, &roots).await;
        TurnEnd { metadata, content, notice }
    }

    /// The secret scan of the added lines, within its cap and one byte budget for all directories.
    async fn scan(&self, context: &Context, roots: &[Ended]) -> Option<(NoticeMetadata, NoticeContent)> {
        if !roots.iter().any(|root| root.changes.iter().any(|change| change.added != 0)) {
            return None;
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
        let finished = matches!(timeout_at(Instant::now() + limits.turn_cap, work).await, Ok(Ok(())));
        collector.notice(scan, !finished)
    }

    /// Copies the start-of-turn content of the changed files out of the trees before they are
    /// released. A read that fails or is late keeps nothing.
    async fn keep_baselines(&self, context: &Context, session: &str, turn: &str, roots: &[Ended]) {
        let limits = self.store.limits();
        let work = async {
            let mut entries = Vec::new();
            let mut left = FILES_PER_TURN;
            for root in roots {
                let kept: Vec<&Change> = candidates(&root.changes).take(left).collect();
                left -= kept.len();
                let changed: Vec<Vec<u8>> = kept.iter().filter(|c| c.kind == ChangeKind::Modified).map(|c| c.path.clone()).collect();
                let blobs = if changed.is_empty() {
                    Default::default()
                } else {
                    let lease = root.repo.lock().await?;
                    root.repo.blobs(context, &lease, &root.before, &changed, BASELINE_FILE_CAP).await?
                };
                let below = |path: Vec<u8>| root.repo.work_tree.join(std::ffi::OsStr::from_bytes(&path));
                entries.extend(records(turn, &kept, &blobs).into_iter().map(|(path, entry)| (below(path), entry)));
            }
            Ok::<_, error::Error>(entries)
        };
        if let Ok(Ok(entries)) = timeout_at(Instant::now() + limits.turn_cap, work).await {
            self.baselines.put(session, entries);
        }
    }
}

/// The directories as the overlap registry takes them.
impl AsRef<std::path::Path> for Root {
    fn as_ref(&self) -> &std::path::Path {
        &self.path
    }
}
