//! The marks of a read: whose baseline is given, to whom, and when a client is answered again.

use std::sync::atomic::{AtomicBool, Ordering};

use fugue_snapshot::{BaselineStatus, BaselineView};
use futures::FutureExt;

use super::super::marks::BUDGET;
use super::super::{MarkSource, Still};
use super::*;

/// What a session keeps of the file, in the order the sessions are listed: latest turn first.
struct Kept {
    session: &'static str,
    workspace: String,
    turn: &'static str,
    content: &'static str,
}

#[derive(Default)]
struct Held {
    kept: Mutex<Vec<Kept>>,
    locked: AtomicBool,
    /// The vault locks while the file is compared.
    locks_meanwhile: AtomicBool,
}

impl Held {
    fn serve(self: &Arc<Self>, fx: &Fixture) {
        let held = Arc::clone(self);
        fx.host.serve_baselines(Arc::new(move |session, _| {
            let kept = held.kept.lock().unwrap();
            let mut view =
                BaselineView { status: BaselineStatus::None, turn_id: String::new(), content: String::new(), file_existed: false };
            if let Some(found) = kept.iter().find(|kept| kept.session == session) {
                (view.status, view.file_existed) = (BaselineStatus::Available, true);
                (view.turn_id, view.content) = (found.turn.to_owned(), found.content.to_owned());
            }
            view
        }));
        let (holders, owners, vault) = (Arc::clone(self), Arc::clone(self), Arc::clone(self));
        fx.host.serve_marks(MarkSource {
            holders: Box::new(move |_| holders.kept.lock().unwrap().iter().map(|kept| kept.session.to_owned()).collect()),
            workspace_of: Box::new(move |session| {
                let found = owners.kept.lock().unwrap().iter().find(|kept| kept.session == session).map(|kept| kept.workspace.clone());
                async move { found }.boxed()
            }),
            unlocked: Box::new(move || {
                let vault = Arc::clone(&vault);
                (!vault.locked.load(Ordering::Relaxed)).then(|| Box::new(move || !vault.locks_meanwhile.load(Ordering::Relaxed)) as Still)
            }),
        });
    }

    fn keep(&self, session: &'static str, workspace: &str, turn: &'static str, content: &'static str) {
        self.kept.lock().unwrap().push(Kept { session, workspace: workspace.to_owned(), turn, content });
    }
}

struct Case {
    fx: Fixture,
    caller: super::super::Caller,
    workspace: pb::Workspace,
    held: Arc<Held>,
}

/// A workspace whose root holds `a`, two lines of which the second is new.
async fn case(name: &str) -> Case {
    let fx = Fixture::new(name);
    let caller = fx.connect(1);
    let workspace = fx.with_repo(caller).await;
    fs::write(fx.repo().join("a"), "one\ntwo\n").unwrap();
    let held = Arc::new(Held::default());
    held.serve(&fx);
    Case { fx, caller, workspace, held }
}

impl Case {
    fn request(&self, session: &str) -> pb::ReadLocalFileRequest {
        pb::ReadLocalFileRequest {
            workspace_id: self.workspace.id.clone(),
            root_name: "repo".to_owned(),
            path: "a".to_owned(),
            marks: true,
            marks_session_id: session.to_owned(),
            ..Default::default()
        }
    }

    async fn read(&self, request: pb::ReadLocalFileRequest) -> pb::ReadLocalFileResponse {
        Arc::clone(&self.fx.host).read_local_file(self.caller, request).await.unwrap()
    }

    /// The status of the marks and the session they are of.
    async fn marked(&self, session: &str) -> (String, String) {
        let marks = self.read(self.request(session)).await.marks;
        let marks = marks.as_option().unwrap();
        (marks.status.clone(), marks.session_id.clone())
    }
}

fn says(status: &str, session: &str) -> (String, String) {
    (status.to_owned(), session.to_owned())
}

#[tokio::test]
async fn marks_are_of_the_session_asked_for_or_else_the_latest_of_the_workspace() {
    let case = case("marks-session").await;
    // The latest is of another workspace, which has the same directory.
    case.held.keep("theirs", "another", "t9", "secret");
    case.held.keep("new", &case.workspace.id, "t2", "one");
    case.held.keep("old", &case.workspace.id, "t1", "zero\ntwo");
    let read = case.read(case.request("")).await;
    let marks = read.marks.as_option().unwrap();
    assert_eq!((marks.status.as_str(), marks.session_id.as_str(), marks.turn_id.as_str()), ("ready", "new", "t2"));
    assert_eq!((marks.added_lines, marks.removed_lines, marks.changes.len()), (1, 0, 1));
    assert_eq!((marks.changes[0].kind.as_str(), marks.changes[0].start_line), ("added", 2));
    assert_eq!(case.marked("old").await, says("ready", "old"));
    assert_eq!(case.marked("theirs").await, says("none", ""));
    assert_eq!(case.marked("unknown").await, says("none", ""));
}

#[tokio::test]
async fn a_locked_vault_gives_the_file_and_no_old_text() {
    let case = case("marks-locked").await;
    case.held.keep("s", &case.workspace.id, "t1", "gone\ntwo");
    for switch in [&case.held.locked, &case.held.locks_meanwhile] {
        switch.store(true, Ordering::Relaxed);
        let read = case.read(case.request("s")).await;
        let marks = read.marks.as_option().unwrap();
        assert_eq!((read.content.as_str(), marks.status.as_str(), marks.changes.len()), ("one\ntwo", "locked", 0));
        assert!(read.stamp.ends_with("#marks:locked"), "{}", read.stamp);
        switch.store(false, Ordering::Relaxed);
    }
    assert_eq!(case.marked("s").await, says("ready", "s"));
}

#[tokio::test]
async fn a_file_is_unchanged_only_against_the_same_baseline() {
    let case = case("marks-stamp").await;
    case.held.keep("s", &case.workspace.id, "t1", "one");
    let first = case.read(case.request("s")).await;
    let again = |stamp: &str| pb::ReadLocalFileRequest { known_stamp: stamp.to_owned(), ..case.request("s") };
    let same = case.read(again(&first.stamp)).await;
    assert_eq!((same.kind.as_str(), same.marks.as_option(), same.stamp.as_str()), ("unchanged", None, first.stamp.as_str()));
    // The next turn: the same file, other marks.
    case.held.kept.lock().unwrap()[0].turn = "t2";
    let next = case.read(again(&first.stamp)).await;
    assert_eq!((next.kind.as_str(), next.marks.as_option().unwrap().turn_id.as_str()), ("text", "t2"));
    // One change asked for in full is read again.
    let full = pb::ReadLocalFileRequest { marks_full_old_line: 1, ..again(&next.stamp) };
    assert_eq!(case.read(full).await.kind, "text");
    // A stamp of a read without marks says nothing of them.
    let plain = case.read(pb::ReadLocalFileRequest { marks: false, ..case.request("s") }).await;
    assert!(plain.marks.as_option().is_none() && !plain.stamp.contains('#'));
    assert_eq!(case.read(again(&plain.stamp)).await.kind, "text");
}

#[tokio::test]
async fn only_a_whole_text_file_in_a_root_is_marked() {
    let case = case("marks-which").await;
    case.held.keep("s", &case.workspace.id, "t1", "one");
    let lines = pb::ReadLocalFileRequest { start_line: 1, end_line: 1, ..case.request("s") };
    assert!(case.read(lines).await.marks.as_option().is_none());
    let outside = case.fx.dir.join("outside");
    fs::write(&outside, "x").unwrap();
    let request = pb::ReadLocalFileRequest { path: outside.to_string_lossy().into_owned(), root_name: String::new(), ..case.request("s") };
    let read = case.read(request).await;
    assert_eq!((read.content.as_str(), read.marks.as_option().unwrap().status.as_str()), ("x", "none"));
}

#[tokio::test]
async fn a_file_other_than_the_one_looked_up_is_not_marked_by_its_baseline() {
    let case = case("marks-moved").await;
    case.held.keep("s", &case.workspace.id, "t1", "one");
    let basis = case.fx.host.marks_basis(&case.workspace.id, "repo", "a", "s").await.unwrap();
    let model = &case.fx.host.model;
    let stored = case.fx.host.current(case.workspace.id.clone()).await.unwrap();
    // What a link swapped between the look and the read would give.
    fs::write(case.fx.repo().join("b"), "other\n").unwrap();
    let moved = model.read_local_file_since(&stored, "repo", "b", (0, 0), None).unwrap();
    let (marks, stamp) = basis.marks(&moved, 0, BUDGET);
    assert_eq!(marks.unwrap().status, "none");
    assert!(stamp.ends_with("#marks:none"), "{stamp}");
}

#[tokio::test]
async fn a_turn_baseline_is_given_to_its_workspace_and_only_while_unlocked() {
    let case = case("baseline-checks").await;
    case.held.keep("theirs", "another", "t9", "secret");
    case.held.keep("s", &case.workspace.id, "t1", "one");
    let ask = |session: &str| {
        let request = pb::ReadTurnBaselineRequest {
            session_id: session.to_owned(),
            workspace_id: case.workspace.id.clone(),
            root_name: "repo".to_owned(),
            path: "a".to_owned(),
            ..Default::default()
        };
        Arc::clone(&case.fx.host).turn_baseline(case.caller, request)
    };
    let answer = |of: pb::ReadTurnBaselineResponse| (of.status, of.content);
    assert_eq!(answer(ask("s").await.unwrap()), says("available", "one"));
    assert_eq!(answer(ask("theirs").await.unwrap()), says("none", ""));
    assert_eq!(answer(ask("unknown").await.unwrap()), says("none", ""));
    for switch in [&case.held.locked, &case.held.locks_meanwhile] {
        switch.store(true, Ordering::Relaxed);
        assert_eq!(answer(ask("s").await.unwrap()), says("locked", ""));
        switch.store(false, Ordering::Relaxed);
    }
}
