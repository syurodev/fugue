//! A lock during a read, over before the read's write or its throttle: neither is made under the
//! later epoch (FUG-685).

use std::sync::atomic::{AtomicBool, Ordering};

use fugue_platform::redact::Secret;
use fugue_storage::db_error;

use super::observer::tool;
use super::pulls::{head, numbers, read, view, CREATE, RAN_AT, URL_7, VIEW_7};
use super::{Rig, WAIT};
use crate::services::served::{until, PASSWORD};

/// The vault is locked and unlocked again while the call waits for the time it ran at. The thread
/// of the test is the runtime's, so the call goes on only once both happened.
#[tokio::test]
async fn a_call_read_under_an_earlier_epoch_is_not_noted() {
    let rig = Rig::new().await;
    rig.host.work_items.pulls.close(WAIT).await;
    rig.answers("logged-out", "");
    rig.session("s-1").await;
    // The stored item is one the pass over the transcript does not take for a call.
    rig.commit(tool("s-1", "a", ("Bash", "failed"), CREATE, URL_7)).await;
    let (work, _clock) = rig.service(WAIT, &[]);
    let (release, held) = std::sync::mpsc::channel::<()>();
    let store = std::sync::Arc::clone(&rig.host.core.store);
    let blocked = tokio::spawn(async move {
        let wait = move |_: &mut _| {
            let _ = held.recv_timeout(std::time::Duration::from_secs(60));
            Ok(())
        };
        store.call(wait).await
    });
    tokio::task::yield_now().await;
    work.pulls.committed("s-1", &tool("s-1", "a", ("Bash", "succeeded"), CREATE, URL_7));
    // The linker asks for the item, and the ask waits behind the blocked job.
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
    let vault = rig.host.core.vault.clone();
    vault.lock();
    release.send(()).unwrap();
    std::thread::scope(|scope| {
        let unlock = || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            runtime.block_on(vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec()))).unwrap();
        };
        scope.spawn(unlock).join().unwrap();
    });
    blocked.await.unwrap().unwrap();
    until("the call is looked at", || work.pulls.noted_all()).await;
    assert!(rig.host.core.transcripts.records().candidates("s-1").await.unwrap().is_empty());
    work.close(WAIT).await;
    rig.stop().await;
}

/// The lock comes inside the write of the branch's links, which is then refused: after the unlock
/// a card asks for the branch again at once.
#[tokio::test]
async fn a_branch_whose_links_a_lock_refused_is_asked_about_again() {
    let rig = Rig::new().await;
    rig.host.work_items.pulls.close(WAIT).await;
    rig.answers("head-feat_x.json", &format!("[{}]", head(7, RAN_AT, false)));
    rig.answers("view-7.json", &view("OPEN", "seven"));
    rig.on_branch("own", "feat/x").await;
    let born = "UPDATE vendor_sessions SET created_at='2020-01-01T00:00:00Z'";
    rig.host.core.store.call(move |conn| conn.execute(born, []).map_err(|err| db_error("date", err))).await.unwrap();
    let (vault, once) = (rig.host.core.vault.clone(), AtomicBool::new(true));
    let hook = move |conn: &mut fugue_storage::rusqlite::Connection| {
        conn.update_hook(Some(move |_, _: &str, table: &str, _| {
            if table == "vendor_session_pulls" && once.swap(false, Ordering::SeqCst) {
                vault.lock();
            }
        }))
        .map_err(|err| db_error("hook", err))
    };
    rig.host.core.store.call(hook).await.unwrap();
    let (work, _clock) = rig.service(WAIT, &[]);
    work.pulls.list("own", true).await.unwrap();
    read(&work).await;
    assert!(rig.host.core.transcripts.records().session_pulls("own").await.unwrap().is_empty());
    rig.host.unlock(&rig.app).await;
    work.pulls.list("own", true).await.unwrap();
    read(&work).await;
    assert_eq!(numbers(&work.pulls.list("own", false).await.unwrap()), [7]);
    work.close(WAIT).await;
    rig.stop().await;
}

/// A `gh pr view` that fails after a lock holds nothing back once the vault is open again, for a
/// link and for what a call may have created.
#[tokio::test]
async fn a_view_that_failed_across_a_lock_is_asked_again() {
    for noted in [false, true] {
        let rig = Rig::new().await;
        rig.host.work_items.pulls.close(WAIT).await;
        rig.session("s-1").await;
        let records = rig.host.core.transcripts.records();
        let under = rig.host.core.vault.snapshot();
        if noted {
            let pulls = vec![("acme/app".to_owned(), 7)];
            records.add_candidates(&under, "s-1", pulls, RAN_AT.to_owned(), RAN_AT.to_owned()).await.unwrap();
        } else {
            records.link_pulls(&under, "s-1", vec![("acme/app".to_owned(), 7)]).await.unwrap();
        }
        // No answer for the view: it fails.
        rig.hold("pr-view");
        let (work, _clock) = rig.service(WAIT, &[]);
        let views = || rig.calls().iter().filter(|call| call.as_str() == VIEW_7).count();
        work.pulls.list("s-1", true).await.unwrap();
        until("the view", || views() == 1).await;
        rig.host.core.vault.lock();
        rig.release("pr-view");
        read(&work).await;
        rig.host.unlock(&rig.app).await;
        work.pulls.list("s-1", true).await.unwrap();
        read(&work).await;
        assert!(views() > 1, "noted: {noted}, {:?}", rig.calls());
        work.close(WAIT).await;
        rig.stop().await;
    }
}
