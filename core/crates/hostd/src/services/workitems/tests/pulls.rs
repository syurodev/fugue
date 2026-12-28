//! The pull requests of a session over a served host, with a fake `gh` (FUG-685).

use std::fs;
use std::time::Duration;

use fugue_proto::generated::fugue::pulls::v1 as pb;
use fugue_proto::generated::fugue::secrets::v1 as secretspb;
use fugue_proto::generated::fugue::vendors::v1::{ListSessionTreeRequest, SessionPullState};
use fugue_vendorstore::{Event as StoreEvent, Session};

use super::observer::tool;
use super::{Rig, WAIT};
use crate::services::served::until;
use crate::services::workitems::WorkItemHost;

pub(super) const AUTH: &str = "auth status --active";
pub(super) const VIEW_7: &str = "pr view 7 --repo=github.com/acme/app";
/// What is asked before a call's request is looked at: the repository, and who is signed in.
pub(super) const REPO: &str = "repo view";
pub(super) const USER: &str = "api --hostname=github.com user --jq=.login";
pub(super) const CREATE: &str = r#"{"command":"git push && gh pr create --fill"}"#;
pub(super) const URL_7: &str = "https://github.com/acme/app/pull/7\n";

/// The time the store stamps a call with in these tests.
pub(super) const RAN_AT: &str = "2026-11-02T10:00:00Z";

/// What `gh` says of a request the signed-in user made while a call ran.
pub(super) fn view(state: &str, title: &str) -> String {
    view_by(state, title, RAN_AT, "me")
}

pub(super) fn view_by(state: &str, title: &str, created: &str, author: &str) -> String {
    format!(
        r#"{{"state":"{state}","title":"{title}","isDraft":false,"additions":119,"deletions":75,
"createdAt":"{created}","author":{{"login":"{author}"}}}}"#
    )
}

pub(super) fn head(number: u32, created: &str, cross: bool) -> String {
    head_of("feat/x", number, created, cross)
}

pub(super) fn head_of(branch: &str, number: u32, created: &str, cross: bool) -> String {
    format!(
        r#"{{"url":"https://github.com/acme/app/pull/{number}","state":"OPEN","title":"head {number}","isDraft":true,
"isCrossRepository":{cross},"createdAt":"{created}","headRefName":"{branch}"}}"#
    )
}

impl Rig {
    /// A session on `branch` in a linked worktree of its own.
    pub(super) async fn on_branch(&self, id: &str, branch: &str) {
        self.on_checkout(id, branch, "/elsewhere/worktree").await;
    }

    pub(super) async fn on_checkout(&self, id: &str, branch: &str, worktree: &str) {
        let records = self.host.core.transcripts.records();
        let stored = Session {
            id: id.to_owned(),
            vendor: "claude".to_owned(),
            account_id: "account".to_owned(),
            role: "lead".to_owned(),
            state: "starting".to_owned(),
            workspace_id: self.workspace.clone(),
            workspace_root: "app".to_owned(),
            branch: branch.to_owned(),
            worktree_path: worktree.to_owned(),
            ..Session::default()
        };
        records.create_session(stored).await.unwrap();
        let turn = StoreEvent { turn_id: "t".to_owned(), ..StoreEvent::new("VendorTurnStarted") };
        let at = records.snapshot(id).await.unwrap().last_sequence;
        records.append(id, at, turn).await.unwrap();
    }

    /// Commits a shell call and waits for what the host does about it.
    pub(super) async fn ran(&self, session: &str, id: &str, status: &str, input: &str, output: &str) {
        self.commit(tool(session, id, ("Bash", status), input, output)).await;
        read(&self.host.work_items).await;
    }

    pub(super) async fn card(&self, session: &str, refresh: bool) -> pb::ListSessionPullsResponse {
        let request = pb::ListSessionPullsRequest { session_id: session.to_owned(), refresh, ..Default::default() };
        self.app.list_session_pulls(request).await.unwrap()
    }

    async fn rows(&self) -> Vec<(String, u32, SessionPullState)> {
        let request = ListSessionTreeRequest { workspace_id: self.workspace.clone(), ..Default::default() };
        let tree = self.app.list_session_tree(request).await.unwrap();
        let mut rows: Vec<_> = tree
            .open
            .iter()
            .filter_map(|node| node.session.as_option())
            .map(|row| (row.session_id.clone(), row.pull_count, row.pull_state.as_known().unwrap()))
            .collect();
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        rows
    }
}

pub(super) async fn read(work: &WorkItemHost) {
    until("the pull requests", || work.pulls.idle()).await;
}

pub(super) fn numbers(card: &pb::ListSessionPullsResponse) -> Vec<u32> {
    card.pulls.iter().map(|pull| pull.number).collect()
}

#[tokio::test]
async fn a_created_request_is_linked_read_once_and_shown_on_the_row() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    rig.session("s-2").await;
    rig.answers("view-7.json", &view("MERGED", "feat: the thing"));
    // None of these creates one, and none starts `gh`.
    rig.ran("s-1", "a", "succeeded", r#"{"command":"gh pr view 7 --json url -q .url"}"#, URL_7).await;
    rig.ran("s-1", "b", "succeeded", r#"{"command":"gh pr merge 7 --squash"}"#, URL_7).await;
    rig.ran("s-1", "c", "failed", CREATE, URL_7).await;
    assert_eq!(rig.calls(), Vec::<String>::new(), "an idle host starts no gh");
    assert!(rig.card("s-1", false).await.pulls.is_empty());

    rig.ran("s-1", "d", "succeeded", CREATE, URL_7).await;
    assert_eq!(rig.calls(), [AUTH, REPO, USER, VIEW_7]);
    let card = rig.card("s-1", true).await;
    let pull = &card.pulls[0];
    assert_eq!((numbers(&card), pull.repo.as_str(), pull.title.as_str()), (vec![7], "acme/app", "feat: the thing"));
    assert_eq!((pull.state.as_known(), pull.additions, pull.deletions), (Some(SessionPullState::SESSION_PULL_STATE_MERGED), 119, 75));
    assert_eq!(card.reader_hint, "");
    let merged = SessionPullState::SESSION_PULL_STATE_MERGED;
    let none = SessionPullState::SESSION_PULL_STATE_UNSPECIFIED;
    assert_eq!(rig.rows().await, [("s-1".to_owned(), 1, merged), ("s-2".to_owned(), 0, none)]);
    // Fresh: the card opened just now started nothing.
    assert_eq!(rig.calls().len(), 4);

    rig.host.core.vault.lock();
    let locked = rig.card("s-1", true).await;
    assert_eq!((locked.vault_locked, locked.pulls.len()), (true, 0));
    assert_eq!(rig.calls().len(), 4);
    rig.stop().await;
}

#[tokio::test]
async fn an_open_request_is_read_each_minute_a_merged_one_each_hour_and_a_failure_keeps_both() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    rig.answers("view-7.json", &view("OPEN", "first"));
    rig.ran("s-1", "d", "succeeded", CREATE, URL_7).await;
    // Made after the call was decided: its pass would else take it up too.
    let (work, clock) = rig.service(WAIT, &[]);
    fs::remove_file(rig.repo.join(".fake-gh/calls")).unwrap();
    let card = |refresh| {
        let work = &work;
        async move {
            work.pulls.list("s-1", refresh).await.unwrap();
            read(work).await;
            work.pulls.list("s-1", false).await.unwrap()
        }
    };
    assert_eq!(card(true).await.pulls[0].title, "first");
    assert_eq!(rig.calls(), [AUTH, VIEW_7]);
    clock.advance(Duration::from_secs(59));
    card(true).await;
    assert_eq!(rig.calls().len(), 2);
    clock.advance(Duration::from_secs(1));
    // A read that follows an event asks for nothing.
    card(false).await;
    assert_eq!(rig.calls().len(), 2);

    rig.answers("broken", "");
    let kept = card(true).await;
    assert_eq!(rig.calls().len(), 3);
    let open = Some(SessionPullState::SESSION_PULL_STATE_OPEN);
    assert_eq!((kept.pulls[0].title.as_str(), kept.pulls[0].state.as_known()), ("first", open));
    card(true).await;
    assert_eq!(rig.calls().len(), 3, "a failed read is not asked again at once");
    assert!(!rig.host.log().contains("ghp_leaked"), "nothing gh printed is logged");

    rig.forget("broken");
    rig.answers("view-7.json", &view("CLOSED", "second"));
    clock.advance(Duration::from_secs(30));
    assert_eq!(card(true).await.pulls[0].title, "second");
    let read_at = rig.calls().len();
    clock.advance(Duration::from_secs(59 * 60));
    card(true).await;
    assert_eq!(rig.calls().len(), read_at, "a closed request is read less");
    clock.advance(Duration::from_secs(60));
    card(true).await;
    assert_eq!(rig.calls()[read_at..], [AUTH.to_owned(), VIEW_7.to_owned()]);

    // Signed out: the link and what was last known stay, with the hint.
    rig.answers("logged-out", "");
    clock.advance(Duration::from_secs(61 * 60));
    let out = card(true).await;
    assert_eq!((numbers(&out), out.reader_hint.starts_with("Run 'gh auth login'")), (vec![7], true));
    assert_eq!(out.pulls[0].state.as_known(), Some(SessionPullState::SESSION_PULL_STATE_CLOSED));
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn a_branch_gives_the_requests_opened_since_the_session_and_the_default_branch_none() {
    let rig = Rig::new().await;
    let heads = [head(11, "2099-01-01T00:00:00Z", false), head(12, "2001-01-01T00:00:00Z", false), head(13, "2099-01-01T00:00:00Z", true)];
    rig.answers("head-feat_x.json", &format!("[{}]", heads.join(",")));
    rig.answers("head-trunk.json", &format!("[{}]", head_of("trunk", 20, "2099-01-01T00:00:00Z", false)));
    rig.answers("view-11.json", &view("OPEN", "later"));
    rig.on_branch("own", "feat/x").await;
    rig.on_branch("default", "trunk").await;
    for session in ["own", "default"] {
        rig.card(session, true).await;
        read(&rig.host.work_items).await;
    }
    let card = rig.card("own", false).await;
    assert_eq!(numbers(&card), [11], "not the one of before the session, though its branch has this name, nor a fork's");
    assert_eq!(card.pulls[0].title, "head 11");
    assert!(rig.card("default", false).await.pulls.is_empty());
    let listed = rig.calls().iter().filter(|call| call.starts_with("pr list")).count();
    assert_eq!(listed, 1, "the default branch is not listed");
    rig.stop().await;
}

#[tokio::test]
async fn sessions_stored_before_are_looked_through_once() {
    let rig = Rig::new().await;
    // As a host that did not watch yet: the calls are stored and not looked at.
    rig.host.work_items.pulls.close(WAIT).await;
    rig.session("old").await;
    rig.commit(tool("old", "a", ("Bash", "succeeded"), CREATE, "https://github.com/acme/app/pull/3\n")).await;
    rig.commit(tool("old", "b", ("Bash", "succeeded"), CREATE, URL_7)).await;
    let records = rig.host.core.transcripts.records();
    assert!(records.session_pulls("old").await.unwrap().is_empty());

    rig.answers("view-7.json", &view("OPEN", "seven"));
    rig.answers("view-3.json", &view("MERGED", "three"));
    let (work, _clock) = rig.service(WAIT, &[]);
    until_scanned(&rig).await;
    until_decided(&rig).await;
    read(&work).await;
    let card = work.pulls.list("old", false).await.unwrap();
    assert_eq!(numbers(&card), [7, 3], "the last made first");
    assert_eq!(card.pulls[1].title, "three");
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn a_protected_value_is_masked_in_a_title_and_keeps_a_repository_from_being_written() {
    let rig = Rig::new().await;
    let secret = "plum-orchard-seven";
    let put = secretspb::PutSecretRequest {
        command_id: "p1".to_owned(),
        scope_kind: secretspb::SecretScopeKind::SECRET_SCOPE_KIND_GLOBAL.into(),
        name: "token".to_owned(),
        value: secret.as_bytes().to_vec(),
        ..Default::default()
    };
    rig.app.put_secret(put).await.unwrap();
    rig.session("s-1").await;
    rig.answers("view-7.json", &view("OPEN", &format!("rm \\u001b\\u0007{secret}")));
    rig.ran("s-1", "a", "succeeded", CREATE, &format!("https://github.com/acme/{secret}/pull/1\n")).await;
    rig.ran("s-1", "b", "succeeded", CREATE, URL_7).await;
    let records = rig.host.core.transcripts.records();
    let stored = records.session_pulls("s-1").await.unwrap();
    assert_eq!(stored.iter().map(|pull| pull.repo.as_str()).collect::<Vec<_>>(), ["acme/app"], "the value is not written");

    // The branch rule, the same.
    let later = "2099-01-01T00:00:00Z";
    let hidden = head(1, later, false).replace("acme/app", &format!("acme/{secret}"));
    rig.answers("head-feat_x.json", &format!("[{},{}]", hidden, head(9, later, false)));
    rig.on_branch("own", "feat/x").await;
    rig.card("own", true).await;
    read(&rig.host.work_items).await;
    let stored = records.session_pulls("own").await.unwrap();
    assert_eq!(stored.iter().map(|pull| pull.repo.as_str()).collect::<Vec<_>>(), ["acme/app"], "the value is not written");

    // One linked before its repository's name was protected is counted as hidden.
    records.link_pulls("s-1", vec![(format!("acme/{secret}"), 2)]).await.unwrap();
    let card = rig.card("s-1", false).await;
    assert_eq!((numbers(&card), card.hidden), (vec![7], 1));
    let title = &card.pulls[0].title;
    assert!(title.starts_with("rm ") && !title.contains(secret) && !title.chars().any(char::is_control), "{title:?}");
    rig.stop().await;
}

pub(super) async fn until_scanned(rig: &Rig) {
    let records = rig.host.core.transcripts.records();
    let passed = async {
        while !records.unscanned_sessions(1).await.unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), passed).await.unwrap();
}

/// Until nothing a call may have created waits for GitHub.
pub(super) async fn until_decided(rig: &Rig) {
    let records = rig.host.core.transcripts.records();
    let decided = async {
        while !records.candidate_sessions(1).await.unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), decided).await.unwrap();
}
