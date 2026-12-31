//! A request is read again after the session moves it (FUG-717).

use std::time::SystemTime;

use fugue_proto::generated::fugue::pulls::v1 as pb;
use fugue_proto::generated::fugue::vendors::v1::SessionPullState;
use fugue_transcript::{Content, Item, Kind, Metadata, NoticeContent, NoticeMetadata};

use super::super::created::moves_state;
use super::observer::tool;
use super::pulls::{read, view, CREATE, URL_7, VIEW_7};
use super::Rig;

fn notice(id: &str, code: &str) -> Item {
    Item {
        id: id.to_owned(),
        session_id: "s-1".to_owned(),
        turn_id: "t".to_owned(),
        kind: Kind::Notice,
        created_at: Some(SystemTime::now()),
        updated_at: Some(SystemTime::now()),
        metadata: Some(Metadata::Notice(NoticeMetadata { level: "info".to_owned(), code: code.to_owned(), ..Default::default() })),
        content: Some(Content::Notice(NoticeContent::default())),
        ..Item::default()
    }
}

fn state(card: &pb::ListSessionPullsResponse) -> Option<SessionPullState> {
    card.pulls[0].state.as_known()
}

#[tokio::test]
async fn a_merge_or_a_code_change_notice_reads_the_request_once_more() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    rig.answers("view-7.json", &view("OPEN", "one"));
    rig.ran("s-1", "a", "succeeded", CREATE, URL_7).await;
    assert_eq!(state(&rig.card("s-1", false).await), Some(SessionPullState::SESSION_PULL_STATE_OPEN));
    let before = rig.calls().len();

    // Read a moment ago, and none of these moves it.
    rig.ran("s-1", "b", "succeeded", r#"{"command":"gh pr view 7"}"#, "").await;
    rig.ran("s-1", "c", "failed", r#"{"command":"gh pr merge 7"}"#, "").await;
    rig.commit(notice("n0", "compacted")).await;
    read(&rig.host.work_items).await;
    assert_eq!(rig.calls().len(), before);

    rig.answers("view-7.json", &view("CLOSED", "one"));
    rig.ran("s-1", "d", "succeeded", r#"{"command":"gh pr close 7"}"#, "").await;
    assert_eq!(rig.calls()[before..], [VIEW_7.to_owned()]);
    assert_eq!(state(&rig.card("s-1", false).await), Some(SessionPullState::SESSION_PULL_STATE_CLOSED));

    // By a script, say: only the vendor's notice tells of it.
    rig.answers("view-7.json", &view("MERGED", "one"));
    rig.commit(notice("n1", "code_change_published")).await;
    read(&rig.host.work_items).await;
    assert_eq!(state(&rig.card("s-1", false).await), Some(SessionPullState::SESSION_PULL_STATE_MERGED));

    // A merged one cannot move.
    let merged = rig.calls().len();
    rig.commit(notice("n2", "code_change_published")).await;
    read(&rig.host.work_items).await;
    assert_eq!(rig.calls().len(), merged);
    rig.stop().await;
}

#[tokio::test]
async fn nothing_is_read_for_a_change_while_the_vault_is_locked() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    rig.answers("view-7.json", &view("OPEN", "one"));
    rig.ran("s-1", "a", "succeeded", CREATE, URL_7).await;
    let before = rig.calls().len();
    rig.host.core.vault.lock();
    // The store takes no item while locked: told straight, as one that was stored a moment before the lock.
    let call = tool("s-1", "b", ("Bash", "succeeded"), r#"{"command":"gh pr merge 7"}"#, "");
    let pulls = &rig.host.work_items.pulls;
    for item in [call, notice("n1", "code_change_published")] {
        pulls.committed("s-1", &item);
    }
    assert!(pulls.idle(), "nothing is in line");
    assert_eq!(rig.calls().len(), before);
    rig.stop().await;
}

#[tokio::test]
async fn a_request_that_failed_a_moment_ago_waits_though_the_session_moved_it() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    rig.answers("view-7.json", &view("OPEN", "one"));
    rig.ran("s-1", "a", "succeeded", CREATE, URL_7).await;
    rig.answers("broken", "");
    let before = rig.calls().len();
    for id in ["b", "c"] {
        rig.ran("s-1", id, "succeeded", r#"{"command":"gh pr ready 7"}"#, "").await;
    }
    assert_eq!(rig.calls()[before..], [VIEW_7.to_owned()]);
    rig.stop().await;
}

#[test]
fn only_a_finished_shell_call_that_names_one_of_the_words_moves_a_state() {
    let ran = |name: &str, status: &str, command: &str| {
        moves_state(&tool("s-1", "a", (name, status), &format!(r#"{{"command":"{command}"}}"#), ""))
    };
    for words in ["merge", "close", "reopen", "ready"] {
        assert!(ran("Bash", "succeeded", &format!("git push && gh pr {words} 7")), "{words}");
    }
    assert!(!ran("Bash", "succeeded", "gh pr view 7"));
    assert!(!ran("Bash", "failed", "gh pr merge 7"));
    assert!(!ran("Read", "succeeded", "gh pr merge 7"));
}
