//! A lock during the last read of a card, a call written with escapes or cut off at the close, a
//! request of another checkout, and a card that hears how signing in went (FUG-685).

use std::future::Future;
use std::pin::pin;
use std::task::Poll;
use std::time::Duration;

use super::super::refresh::AUTH_TTL;
use super::observer::tool;
use super::pulls::{head, numbers, read, view, CREATE, RAN_AT, URL_7};
use super::{Rig, WAIT};

#[tokio::test]
async fn a_lock_during_the_last_read_of_a_card_gives_the_locked_answer() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    {
        let mut answer = pin!(rig.host.work_items.pulls.list("s-1", true));
        // The session, its links and what is not decided: each is one job of the store's thread,
        // held until the card waits for it, so that no step is skipped.
        for _ in 0..3 {
            let (release, held) = std::sync::mpsc::channel::<()>();
            let mut blocked = pin!(rig.host.core.store.call(move |_| {
                let _ = held.recv_timeout(Duration::from_secs(60));
                Ok(())
            }));
            assert!(std::future::poll_fn(|cx| Poll::Ready(blocked.as_mut().poll(cx).is_pending())).await);
            assert!(std::future::poll_fn(|cx| Poll::Ready(answer.as_mut().poll(cx).is_pending())).await);
            release.send(()).unwrap();
            blocked.await.unwrap();
            rig.host.core.store.call(|_| Ok(())).await.unwrap();
        }
        rig.host.core.vault.lock();
        assert!(answer.await.unwrap().vault_locked);
    }
    rig.stop().await;
}

#[tokio::test]
async fn a_command_written_with_escapes_is_still_a_call() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    rig.answers("view-7.json", &view("OPEN", "seven"));
    rig.ran("s-1", "a", "succeeded", r#"{"command":"gh pr\u0020create --fill"}"#, URL_7).await;
    assert_eq!(numbers(&rig.card("s-1", false).await), [7]);
    rig.stop().await;
}

/// The call is out of the queue and waits for the store when the close gives up on it.
#[tokio::test]
async fn a_call_cut_off_by_the_close_leaves_its_session_to_be_read_again() {
    let rig = Rig::new().await;
    rig.host.work_items.pulls.close(WAIT).await;
    rig.session("s-1").await;
    let records = rig.host.core.transcripts.records();
    let (work, _clock) = rig.service(WAIT, &[]);
    records.mark_scanned("s-1").await.unwrap();
    {
        let (release, held) = std::sync::mpsc::channel::<()>();
        let mut blocked = pin!(rig.host.core.store.call(move |_| {
            let _ = held.recv_timeout(Duration::from_secs(60));
            Ok(())
        }));
        assert!(std::future::poll_fn(|cx| Poll::Ready(blocked.as_mut().poll(cx).is_pending())).await);
        work.pulls.committed("s-1", &tool("s-1", "a", ("Bash", "succeeded"), CREATE, URL_7));
        let released = async {
            tokio::time::sleep(Duration::from_secs(1)).await;
            release.send(()).unwrap();
        };
        tokio::join!(work.pulls.close(Duration::from_millis(10)), released);
        blocked.await.unwrap();
    }
    assert_eq!(records.unscanned_sessions(10).await.unwrap(), ["s-1"]);
    work.close(WAIT).await;
    rig.stop().await;
}

/// A session in the shared checkout created it; one with a worktree of its own has its branch.
#[tokio::test]
async fn a_request_another_checkout_created_is_not_taken_by_its_branch() {
    for created_first in [true, false] {
        let rig = Rig::new().await;
        rig.answers("head-feat_x.json", &format!("[{}]", head(7, RAN_AT, false)));
        rig.answers("view-7.json", &view("OPEN", "seven"));
        rig.on_checkout("shared", "main", "").await;
        rig.on_branch("own", "feat/x").await;
        let born = "UPDATE vendor_sessions SET created_at='2020-01-01T00:00:00Z'";
        rig.host.core.store.call(move |conn| conn.execute(born, []).map_err(|err| fugue_storage::db_error("date", err))).await.unwrap();
        if created_first {
            rig.ran("shared", "a", "succeeded", CREATE, URL_7).await;
        }
        rig.card("own", true).await;
        read(&rig.host.work_items).await;
        if !created_first {
            assert_eq!(numbers(&rig.card("own", false).await), [7]);
            rig.ran("shared", "a", "succeeded", CREATE, URL_7).await;
        }
        assert_eq!(numbers(&rig.card("shared", false).await), [7]);
        assert!(rig.card("own", false).await.pulls.is_empty(), "created first: {created_first}");
        rig.stop().await;
    }
}

/// Signed out, then in: the card that was told to sign in hears of it when another read finds out,
/// and finds out itself when it has nothing else to read.
#[tokio::test]
async fn a_card_told_to_sign_in_hears_when_that_changes() {
    for asks_itself in [false, true] {
        let rig = Rig::new().await;
        rig.answers("logged-out", "");
        rig.answers("view-7.json", &view("OPEN", "seven"));
        rig.session("hinted").await;
        rig.session("other").await;
        let records = rig.host.core.transcripts.records();
        records.link_pulls(&rig.host.core.vault.snapshot(), "other", vec![("acme/app".to_owned(), 7)]).await.unwrap();
        let (work, clock) = rig.service(WAIT, &[]);
        work.pulls.list("other", true).await.unwrap();
        read(&work).await;
        assert!(!work.pulls.list("hinted", false).await.unwrap().reader_hint.is_empty());
        let mut events = rig.host.core.hub.subscribe("vendor-sessions", None).await.unwrap();
        events.take_snapshot().unwrap();
        rig.forget("logged-out");
        clock.advance(AUTH_TTL + Duration::from_secs(1));
        work.pulls.list(if asks_itself { "hinted" } else { "other" }, true).await.unwrap();
        read(&work).await;
        let told = async {
            loop {
                let event = events.next().await.unwrap();
                let payload = String::from_utf8(event.payload.to_vec()).unwrap();
                if event.kind == "vendor_session.pulls_changed" && payload.contains("\"hinted\"") {
                    break;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(10), told).await.unwrap();
        assert!(work.pulls.list("hinted", false).await.unwrap().reader_hint.is_empty());
        work.close(WAIT).await;
        rig.stop().await;
    }
}
