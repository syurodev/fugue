//! The session runtime's way to the engine. Nothing here fails a turn: what cannot be recorded
//! is logged by its code, and the turn's item says partial or unavailable.

use std::path::Path;
use std::sync::Arc;

use fugue_snapshot::{NestedBounds, Root, TurnEnd, Turns};
use fugue_transcript::TURN_DIFF_UNAVAILABLE;
use futures::future::BoxFuture;
use futures::FutureExt;
use tokio_util::sync::CancellationToken;

use super::{Snapshots, Warming, TURN_CAP};
use crate::config::LogLevel;
use crate::services::vendor::TurnSnapshots;

/// The session's directory and the repositories inside it, each a directory of its own, named in
/// the changes by its place below. A search that fails or is late leaves the one directory; the
/// engine then counts what it cannot see into, and the item says partial.
async fn roots(turns: &Turns, cwd: &Path) -> Vec<Root> {
    let mut roots = vec![Root::single(cwd)];
    let search = turns.nested_repositories(cwd, NestedBounds::default());
    let found = tokio::time::timeout(TURN_CAP / 4, search).await;
    for path in found.ok().and_then(Result::ok).map(|found| found.paths).unwrap_or_default() {
        let Ok(below) = path.strip_prefix(cwd) else { continue };
        let label = below.to_string_lossy().into_owned();
        roots.push(Root { label, path });
    }
    roots
}

impl TurnSnapshots for Snapshots {
    /// Primes the directory in the background, so that the first turn's start is incremental.
    fn attach(&self, session: &str, cwd: &Path) {
        let done = CancellationToken::new();
        // Dropped with the task, also with one that is never started.
        let finished = done.clone().drop_guard();
        let (turns, logger, cwd) = (Arc::clone(&self.turns), Arc::clone(&self.logger), cwd.to_owned());
        let task = self.supervisor.spawn("snapshots.warm", move |stop| async move {
            let _finished = finished;
            let prime = async {
                let roots = roots(&turns, &cwd).await;
                turns.warm(&roots).await
            };
            tokio::select! {
                () = stop.cancelled() => {}
                primed = prime => {
                    if let Err(err) = primed {
                        logger.log(LogLevel::Warn, &format!("the snapshot priming failed error_code={}", err.code()));
                    }
                }
            }
            Ok(())
        });
        self.warming().insert(session.to_owned(), Warming { task: task.ok(), done });
    }

    fn begin<'a>(&'a self, session: &'a str, cwd: &'a Path) -> BoxFuture<'a, Option<String>> {
        async move {
            // A turn that starts during the priming waits for it, under the caller's cap: the two
            // never read the same cold directory side by side.
            let warmed = self.warming().get(session).map(|warming| warming.done.clone());
            if let Some(warmed) = warmed {
                warmed.cancelled().await;
            }
            let roots = roots(&self.turns, cwd).await;
            match self.turns.begin(session, &roots).await {
                Ok(id) => {
                    for left in self.turns.left_out(&id) {
                        // The reason names no path; the label would.
                        let line = format!("the turn snapshot left a directory out session_id={session}: {}", left.reason);
                        self.logger.log(LogLevel::Warn, &line);
                    }
                    Some(id)
                }
                Err(err) => {
                    let line = format!("the turn start snapshot failed session_id={session} error_code={}", err.code());
                    self.logger.log(LogLevel::Warn, &line);
                    None
                }
            }
        }
        .boxed()
    }

    fn discard<'a>(&'a self, _session: &'a str, baseline: Option<String>) -> BoxFuture<'a, ()> {
        if let Some(id) = baseline {
            self.turns.discard(&id);
        }
        async {}.boxed()
    }

    fn track(&self, session: &str, turn: &str, cwd: &Path) {
        self.turns.track(session, turn, &[cwd]);
    }

    fn end<'a>(&'a self, session: &'a str, turn: &'a str, baseline: Option<String>) -> BoxFuture<'a, TurnEnd> {
        async move {
            let ended = self.turns.end(session, turn, baseline.as_deref()).await;
            // Without a baseline the start already said why.
            if baseline.is_some() {
                if ended.metadata.status == TURN_DIFF_UNAVAILABLE {
                    self.logger.log(LogLevel::Warn, &format!("the turn end snapshot failed session_id={session}"));
                } else if ended.scan_incomplete {
                    let line = format!("the secret scan did not cover all the turn added session_id={session} turn_id={turn}");
                    self.logger.log(LogLevel::Info, &line);
                }
            }
            ended
        }
        .boxed()
    }

    fn release(&self, session: &str) {
        let warming = self.warming().remove(session);
        if let Some(task) = warming.and_then(|warming| warming.task) {
            task.stop();
        }
        self.turns.release_session(session);
    }
}
