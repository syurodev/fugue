//! What the composer reads of a session: how long it waits for the vendor, and that model names
//! leave the host masked or not at all.

use std::borrow::Cow;
use std::future::Future;
use std::task::Poll;

use fugue_platform::errcode::Code;
use fugue_proto::generated::fugue::vendors::v1 as pb;
use fugue_transcript::Redactor;
use fugue_vendor_contract::composer::AttachmentCandidate;
use fugue_vendor_contract::{CheckOutcome, LoginState, Model, Probe};
use futures::future::BoxFuture;
use futures::FutureExt;
use tokio::sync::Notify;

use super::super::composer::VendorChecks;
use super::super::released_through;
use super::checkout::Nothing;
use super::*;
use crate::services::accounts::Checked;
use crate::services::transcript::tests::calls::behind_slow_commits;
use crate::services::transcript::Masker;

/// How long a composer read waits for the vendor.
const WAIT: Duration = Duration::from_secs(4);
/// Comfortably past the granularity of a timer.
const MARGIN: Duration = Duration::from_millis(5);

/// A check of the vendor that ends at once, or never.
#[derive(Default)]
pub(super) struct Check {
    hangs: bool,
    asked: Notify,
}

impl VendorChecks for Check {
    fn checked<'a>(&'a self, _vendor: &'a str) -> BoxFuture<'a, Checked> {
        async move {
            self.asked.notify_one();
            if self.hangs {
                std::future::pending::<()>().await;
            }
            let probe = Probe { login: LoginState::LoggedIn, capability: fugue_claude::capability(), ..Probe::default() };
            Checked { outcome: CheckOutcome::Ok, probe: Some(probe) }
        }
        .boxed()
    }
}

/// What `call` comes to with the clock where it is.
async fn settled<F: Future + Unpin>(call: &mut F) -> F::Output {
    let began = std::time::Instant::now();
    loop {
        if let Poll::Ready(out) = futures::poll!(&mut *call) {
            return out;
        }
        assert!(began.elapsed() < Duration::from_secs(20), "the call did not end");
        tokio::task::yield_now().await;
    }
}

/// Runs `call` until `asked`, checks that it still waits just before [`WAIT`] and returns what it
/// comes to just after. Time is frozen, so nothing else moves it.
async fn after_the_wait<T>(call: impl Future<Output = T>, asked: &Notify) -> T {
    let mut call = Box::pin(call);
    tokio::select! {
        biased;
        () = asked.notified() => {}
        _ = &mut call => panic!("the call ended before the vendor was asked"),
    }
    tokio::time::advance(WAIT - MARGIN).await;
    assert!(futures::poll!(&mut call).is_pending(), "the call gave up early");
    tokio::time::advance(MARGIN + MARGIN).await;
    settled(&mut call).await
}

fn draft_of(host: &Host) -> pb::GetDraftComposerRequest {
    pb::GetDraftComposerRequest { workspace_id: host.data.workspace.clone(), ..Default::default() }
}

// One thread: the paused clock needs it.
#[tokio::test]
async fn a_check_that_hangs_holds_no_composer_read_past_the_wait() {
    let host = Host::start().await;
    let session = host.session().await;
    let frozen = freeze_time();
    let check = Check { hangs: true, ..Check::default() };

    let draft = after_the_wait(host.service.draft_composer(&check, draft_of(&host)), &check.asked).await.unwrap();
    assert!(draft.takes_file_references);
    let claude = &draft.groups[0];
    assert!(claude.loading && claude.reason.is_empty(), "{claude:?}");
    let unserved = draft.groups[1..].iter().map(|group| (group.reason.as_str(), group.rows.len())).collect::<Vec<_>>();
    assert_eq!(unserved, [("Not served by this host yet", 0); 2], "{draft:?}");

    // The others answer as after a failed check.
    let state = after_the_wait(host.service.composer_state(&check, &session, None), &check.asked).await.unwrap();
    assert!(state.takes_file_references);
    assert!(state.effort_options.is_empty() && state.permission_options.is_empty(), "{state:?}");
    let image = AttachmentCandidate { name: "a.png".to_owned(), media_type: "image/png".to_owned(), size: 1 };
    let checked = after_the_wait(host.service.attachments(&check, "claude", vec![image]), &check.asked).await.unwrap();
    assert!(!checked.verdicts[0].error.is_empty(), "{checked:?}");

    drop(frozen);
    tokio::time::resume();
    host.stop().await;
}

// One thread: the paused clock needs it.
#[tokio::test]
async fn a_listing_that_hangs_leaves_a_loading_group_and_an_old_one_says_it_is_refreshed() {
    let host = Host::start().await;
    let frozen = freeze_time();
    host.vendor.listing_gate.hold();
    let check = Check::default();
    let call = host.service.draft_composer(&check, draft_of(&host));
    let draft = after_the_wait(call, &host.vendor.listing_gate.entered).await.unwrap();
    assert!(draft.groups[0].loading, "{:?}", draft.groups[0]);

    // The listing ends and is kept; past its time it answers while the next one runs.
    host.vendor.listing_gate.release();
    let fresh = host.service.listing_for("default", WAIT).await.unwrap();
    assert!(!fresh.refreshing);
    host.vendor.listing_gate.hold();
    tokio::time::advance(Duration::from_secs(601)).await;
    let old = host.service.listing_for("default", Duration::ZERO).await.unwrap();
    assert!(old.refreshing);

    host.vendor.listing_gate.release();
    drop(frozen);
    tokio::time::resume();
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_draft_offers_no_root_that_is_not_on_disk() {
    let host = Host::start().await;
    let check = Check::default();
    let draft = host.service.draft_composer(&check, draft_of(&host)).await.unwrap();
    assert_eq!(draft.usable_root_names, ["repo"]);
    // The sidebar's New session says the same as the draft, and nothing while one can start.
    let request = pb::ListSessionTreeRequest { workspace_id: host.data.workspace.clone(), ..Default::default() };
    let tree = host.service.session_tree(&Nothing, request.clone()).await.unwrap();
    assert_eq!(tree.new_session_blocked, "");
    fs::remove_dir(host.data.dir.join("repo")).unwrap();
    let draft = host.service.draft_composer(&check, draft_of(&host)).await.unwrap();
    assert!(draft.usable_root_names.is_empty() && draft.send_blocked, "{draft:?}");
    let tree = host.service.session_tree(&Nothing, request).await.unwrap();
    assert_eq!(tree.new_session_blocked, draft.send_hint);
    host.stop().await;
}

/// The sidebar's tree reads nothing of a workspace's files: it answers while they do not.
#[tokio::test(flavor = "multi_thread")]
async fn the_tree_does_not_wait_on_a_workspace_that_does_not_answer() {
    let host = Host::start().await;
    host.vendor.reads.hang.store(true, Ordering::SeqCst);
    let request = pb::ListSessionTreeRequest { workspace_id: host.data.workspace.clone(), ..Default::default() };
    // The limit only ends a failing run: an answer that waits would never come.
    let read = tokio::time::timeout(Duration::from_secs(60), host.service.session_tree(&Nothing, request));
    let tree = read.await.map_err(|_| "the tree waited for the workspace").unwrap().unwrap();
    assert_eq!(tree.new_session_blocked, "", "one never read is left to the draft to report");
    host.stop().await;
}

/// A button disabled for a missing folder frees itself: a tree that says blocked has the
/// workspace read again behind it, and the clients are told when the answer moved.
#[tokio::test(flavor = "multi_thread")]
async fn a_folder_that_is_back_frees_the_sidebars_new_session() {
    let host = Host::start().await;
    let check = Check::default();
    let request = pb::ListSessionTreeRequest { workspace_id: host.data.workspace.clone(), ..Default::default() };
    let root = host.data.dir.join("repo");
    fs::remove_dir(&root).unwrap();
    host.service.draft_composer(&check, draft_of(&host)).await.unwrap();
    fs::create_dir(&root).unwrap();

    let mut topic = host.hub.subscribe("vendor-sessions", None).await.unwrap();
    let tree = host.service.session_tree(&Nothing, request.clone()).await.unwrap();
    assert_ne!(tree.new_session_blocked, "", "this answer is still by what was seen");
    let told = async {
        loop {
            let event = topic.next().await.unwrap();
            if event.kind == "vendor_session.tree_changed" {
                break String::from_utf8(event.payload.to_vec()).unwrap();
            }
        }
    };
    // The limit only ends a failing run.
    let told = tokio::time::timeout(Duration::from_secs(60), told).await.map_err(|_| "nobody was told").unwrap();
    assert_eq!(told, format!(r#"{{"workspace_id":"{}"}}"#, host.data.workspace));
    assert_eq!(host.service.session_tree(&Nothing, request).await.unwrap().new_session_blocked, "");
    host.stop().await;
}

/// The read behind a blocked tree holds up no answer, and one that hangs is not joined by more.
#[tokio::test(flavor = "multi_thread")]
async fn a_blocked_workspace_that_hangs_holds_nothing_up_and_is_read_once() {
    let host = Host::start().await;
    let request = pb::ListSessionTreeRequest { workspace_id: host.data.workspace.clone(), ..Default::default() };
    fs::remove_dir(host.data.dir.join("repo")).unwrap();
    host.service.draft_composer(&Check::default(), draft_of(&host)).await.unwrap();
    host.vendor.reads.hang.store(true, Ordering::SeqCst);
    let asked = host.vendor.reads.asked.load(Ordering::SeqCst);
    for _ in 0..3 {
        let read = tokio::time::timeout(Duration::from_secs(60), host.service.session_tree(&Nothing, request.clone()));
        let tree = read.await.map_err(|_| "the tree waited for the workspace").unwrap().unwrap();
        assert_ne!(tree.new_session_blocked, "");
    }
    waits_for("no read was started", || host.vendor.reads.asked.load(Ordering::SeqCst) > asked).await;
    assert_eq!(host.vendor.reads.asked.load(Ordering::SeqCst), asked + 1);
    host.stop().await;
}

async fn waits_for(what: &str, ready: impl Fn() -> bool) {
    let polled = async {
        while !ready() {
            tokio::task::yield_now().await;
        }
    };
    assert!(tokio::time::timeout(Duration::from_secs(60), polled).await.is_ok(), "{what}");
}

/// A model name is the vendor's or the client's text: a value protected after it was listed or
/// recorded must not come back in it.
#[tokio::test(flavor = "multi_thread")]
async fn a_model_name_leaves_the_host_masked_or_not_at_all() {
    let host = Host::asking().await;
    let model = |id: &str, label: &str, is_default: bool, efforts: &[&str]| Model {
        id: id.to_owned(),
        label: label.to_owned(),
        is_default,
        efforts: efforts.iter().map(|effort| (*effort).to_owned()).collect(),
        efforts_known: true,
    };
    let listed = vec![model("plain", &format!("uses {SECRET}"), true, &["high"]), model(SECRET, "second", false, &["low"])];
    *host.vendor.models.lock().unwrap() = listed;
    let session = host.session().await;
    host.service.set_effort_command("e1", &session, "high").await.unwrap();
    // The note of the reset names the model.
    host.service.set_model_command("m1", &session, SECRET).await.unwrap();

    let check = Check::default();
    for locked in [false, true] {
        if locked {
            host.data.vault.lock();
        }
        let draft = host.service.draft_composer(&check, draft_of(&host)).await.unwrap();
        let state = host.service.composer_state(&check, &session, None).await.unwrap();
        let (views, _) = host.service.list().await.unwrap();
        let request = pb::ListSessionTreeRequest { workspace_id: host.data.workspace.clone(), ..Default::default() };
        let tree = host.service.session_tree(host.approvals().as_ref(), request).await.unwrap();
        // Also a model that may not be named is offered its own levels.
        let offered: Vec<&str> = state.effort_options.iter().map(|option| option.id.as_str()).collect();
        assert_eq!(offered, ["", "low"], "locked={locked}");
        // A draft that names it: the choice goes back as it came, and nothing else does.
        let choice = pb::DraftChoice { model: SECRET.to_owned(), effort: "high".to_owned(), ..Default::default() };
        let picked = pb::GetDraftComposerRequest { choice: choice.into(), ..draft_of(&host) };
        let mut picked = host.service.draft_composer(&check, picked).await.unwrap();
        assert_eq!(picked.choice.take().map(|choice| choice.model).as_deref(), Some(SECRET), "locked={locked}");
        let offered: Vec<&str> = picked.effort_options.iter().map(|option| option.id.as_str()).collect();
        assert_eq!(offered, ["", "low"], "locked={locked}: {picked:?}");
        assert_eq!(picked.effort_reset_note.is_empty(), locked, "{}", picked.effort_reset_note);
        assert!(!format!("{picked:?}").contains(SECRET), "locked={locked}: {picked:?}");
        let said = format!("{draft:?}{state:?}{}{tree:?}", views[0].model);
        assert!(!said.contains(SECRET), "locked={locked}: {said}");
        // Unlocked, the names are there, masked; locked, none is.
        assert_eq!(said.contains("uses "), !locked, "{said}");
        assert_eq!(state.effort_reset_note.is_empty(), locked, "{}", state.effort_reset_note);
    }
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    host.stop().await;
}

/// The words are the workspace service's own.
#[test]
fn a_workspace_that_did_not_answer_in_time_is_a_deadline_to_the_client() {
    let late = failure::unread(&Unread::Late);
    assert_eq!((late.code, late.message()), (Code::DeadlineExceeded, "the files of the workspace did not answer in time"));
}

/// Locks and unlocks while it masks, and masks nothing, as a mask does under a lock.
struct Relocks(Vault);

impl Redactor for Relocks {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        self.0.lock();
        let password = Secret::new(PASSWORD.as_bytes().to_vec());
        tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(self.0.unlock(password))).unwrap();
        Cow::Borrowed(text)
    }
}

impl Masker for Relocks {
    fn generation(&self) -> u64 {
        0
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lock_that_ends_while_a_text_is_masked_releases_nothing() {
    let host = Host::start().await;
    let vault = host.data.vault.clone();
    assert_eq!(released_through(&vault, host.transcripts.mask().as_ref(), "a name").await, "a name");
    assert_eq!(released_through(&vault, &Relocks(vault.clone()), "a name").await, "");
    host.stop().await;
}

/// A model without effort has no menu and no chip, and still says why the level went back.
#[tokio::test(flavor = "multi_thread")]
async fn a_model_without_effort_says_why_until_the_default_is_chosen() {
    let host = Host::start().await;
    let model = |id: &str, is_default: bool, efforts: &[&str]| Model {
        id: id.to_owned(),
        label: id.to_owned(),
        is_default,
        efforts: efforts.iter().map(|effort| (*effort).to_owned()).collect(),
        efforts_known: true,
    };
    *host.vendor.models.lock().unwrap() = vec![model("plain", true, &["high"]), model("flat", false, &[])];
    let session = host.session().await;
    host.service.set_effort_command("e1", &session, "high").await.unwrap();
    host.service.set_model_command("m1", &session, "flat").await.unwrap();

    let check = Check::default();
    let state = host.service.composer_state(&check, &session, None).await.unwrap();
    assert!(state.effort_options.is_empty() && state.effort_chip.is_unset(), "{state:?}");
    assert!(!state.effort_reset_note.is_empty(), "{state:?}");

    // The level stands; the note that goes is still news to every reader.
    let last = host.journal(&session).await.last().map_or(0, |event| event.sequence);
    host.service.set_effort_command("e2", &session, "").await.unwrap();
    let told = host.journal(&session).await.iter().any(|event| event.sequence > last && event.kind == "VendorSessionStateChanged");
    assert!(told, "no event tells that the note is gone");
    let state = host.service.composer_state(&check, &session, None).await.unwrap();
    assert!(state.effort_reset_note.is_empty(), "{state:?}");
    host.stop().await;
}

/// A workspace service that did not answer started nothing, so the command id is not used up.
#[tokio::test(flavor = "multi_thread")]
async fn a_start_the_workspace_service_left_unanswered_may_be_sent_again() {
    let host = Host::start().await;
    host.vendor.directory_late.store(true, std::sync::atomic::Ordering::SeqCst);
    let late = host.service.start_command("start-1", "claude", host.target()).await.unwrap_err();
    assert_eq!(late.code, Code::DeadlineExceeded);
    assert!(!host.session().await.is_empty());
    host.stop().await;
}

/// A reset sets the line before the level it speaks of is recorded: a read in between has the old
/// level, and no line.
#[tokio::test(flavor = "multi_thread")]
async fn a_note_about_another_level_is_not_shown() {
    let host = Host::start().await;
    let session = host.session().await;
    host.service.set_effort_command("e1", &session, "high").await.unwrap();
    let check = Check::default();
    host.service.activity.set_effort_note(&session, "", "effort reset to the default.".to_owned());
    let state = host.service.composer_state(&check, &session, None).await.unwrap();
    assert!(state.effort_reset_note.is_empty(), "{state:?}");
    host.service.activity.set_effort_note(&session, "high", "about high".to_owned());
    let state = host.service.composer_state(&check, &session, None).await.unwrap();
    assert_eq!(state.effort_reset_note, "about high");
    host.stop().await;
}

/// A composer read waits behind one commit of the running sessions, not one for each of its parts.
#[tokio::test]
async fn a_composer_read_is_one_store_call() {
    let host = Host::start().await;
    let session = host.session().await;
    host.report_handle(&session).await;
    let title = "UPDATE vendor_sessions SET title_payload_id='none'";
    host.data.store.call(move |conn| Ok(conn.execute(title, []).unwrap())).await.unwrap();
    host.service.close_command("close-1", &session).await.unwrap();
    let check = Check::default();
    // The first read starts the listing, which is kept for the next.
    host.service.composer_state(&check, &session, None).await.unwrap();
    let read = host.service.composer_state(&check, &session, None);
    let (state, waited) = behind_slow_commits(&host.data.store, read, |_| {}).await;
    // Stopped, with a title: the row, the title and the last turn are all asked for.
    assert!(state.unwrap().stopped);
    assert_eq!(waited, 1);
    host.stop().await;
}
