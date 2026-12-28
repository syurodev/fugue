//! A workspace read behind the tree's back. The tree says why no session can start by what was
//! last read of the workspace; while that says blocked, the workspace is read again without the
//! tree waiting for it, so that a folder that is back frees the button.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::time::Instant;

use super::VendorSessions;

/// The least time between two such reads of one workspace.
const GAP: Duration = Duration::from_secs(3);

/// By workspace: when its last read started, and whether it still runs.
#[derive(Default)]
pub(in crate::services::vendor) struct Rereads(Mutex<HashMap<String, (Instant, bool)>>);

impl Rereads {
    /// Whether a read of `workspace` may start at `now`, which then counts as started.
    fn begin(&self, workspace: &str, now: Instant) -> bool {
        let mut reads = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let held = reads.get(workspace).is_some_and(|(at, running)| *running || now.duration_since(*at) < GAP);
        if !held {
            reads.insert(workspace.to_owned(), (now, true));
        }
        !held
    }

    fn end(&self, workspace: &str) {
        let mut reads = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, running)) = reads.get_mut(workspace) {
            *running = false;
        }
    }
}

impl VendorSessions {
    /// Reads a workspace that was last seen as `blocked`, and tells the clients to read the tree
    /// again if that is no longer so.
    pub(super) fn read_again(self: &Arc<Self>, workspace: String, blocked: &'static str) {
        if !self.rereads.begin(&workspace, Instant::now()) {
            return;
        }
        let service = Arc::clone(self);
        tokio::spawn(async move {
            // A read that fails or is late leaves what was seen, and the next tree asks again.
            let _ = Arc::clone(&service.workspaces).workspace(workspace.clone()).await;
            service.rereads.end(&workspace);
            if service.start_blocked(&workspace) != Some(blocked) {
                if let Some(topic) = service.topic.get() {
                    topic.publish_tree(&workspace);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_read_of_a_workspace_at_a_time_and_a_few_seconds_apart() {
        let (reads, start) = (Rereads::default(), Instant::now());
        assert!(reads.begin("a", start));
        assert!(!reads.begin("a", start + GAP * 2), "the first one still runs");
        assert!(reads.begin("b", start), "another workspace is not held back");
        reads.end("a");
        assert!(!reads.begin("a", start + GAP - Duration::from_millis(1)));
        assert!(reads.begin("a", start + GAP));
    }
}
