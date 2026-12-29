//! The turn snapshots of the tests.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use fugue_snapshot::TurnEnd;
use fugue_transcript::{NoticeContent, NoticeMetadata};
use futures::future::BoxFuture;
use futures::FutureExt;

use super::fake::Gate;
use crate::services::vendor::TurnSnapshots;

/// Turn snapshots a test can hold, as a slow working directory would, and that note what they
/// were asked.
#[derive(Default)]
pub(super) struct HeldSnapshots {
    /// Holds a start.
    pub(super) gate: Gate,
    /// Holds an end.
    pub(super) end_gate: Gate,
    calls: Mutex<Vec<String>>,
    /// The baseline a start gives, none unless a test sets one.
    pub(super) baseline: Mutex<Option<String>>,
    /// An end reports a possible secret.
    pub(super) finds_secret: AtomicBool,
}

impl HeldSnapshots {
    fn note(&self, call: String) {
        self.calls.lock().unwrap().push(call);
    }

    pub(super) fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

fn directory(cwd: &Path) -> String {
    cwd.file_name().unwrap().to_string_lossy().into_owned()
}

impl TurnSnapshots for HeldSnapshots {
    fn attach(&self, session: &str, cwd: &Path) {
        self.note(format!("attach {session} {}", directory(cwd)));
    }

    fn begin<'a>(&'a self, _session: &'a str, _cwd: &'a Path) -> BoxFuture<'a, Option<String>> {
        async {
            self.note("begin".to_owned());
            self.gate.pass().await;
            self.baseline.lock().unwrap().clone()
        }
        .boxed()
    }

    fn discard<'a>(&'a self, _session: &'a str, baseline: Option<String>) -> BoxFuture<'a, ()> {
        self.note(format!("discard {}", baseline.unwrap_or_default()));
        async {}.boxed()
    }

    fn track(&self, _session: &str, turn: &str, cwd: &Path) {
        self.note(format!("track {turn} {}", directory(cwd)));
    }

    fn end<'a>(&'a self, _session: &'a str, turn: &'a str, _baseline: Option<String>) -> BoxFuture<'a, TurnEnd> {
        async move {
            self.note(format!("end {turn}"));
            self.end_gate.pass().await;
            let mut ended = TurnEnd::unavailable();
            "complete".clone_into(&mut ended.metadata.status);
            if self.finds_secret.load(Ordering::SeqCst) {
                let metadata = NoticeMetadata {
                    level: "warning".to_owned(),
                    code: "possible_secret".to_owned(),
                    findings: 1,
                    files: 1,
                    scan_incomplete: false,
                    run: String::new(),
                };
                let content = NoticeContent {
                    text: "a key was added".to_owned(),
                    hook: String::new(),
                    event: String::new(),
                    outcome: String::new(),
                    exit_code: None,
                    link: String::new(),
                    sender: String::new(),
                };
                ended.notice = Some((metadata, content));
            }
            ended
        }
        .boxed()
    }

    fn release(&self, session: &str) {
        self.note(format!("release {session}"));
    }
}
