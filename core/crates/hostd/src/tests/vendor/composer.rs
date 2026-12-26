//! What the composer reads of a session: how long it waits for the vendor, and that vendor text
//! leaves the host masked or not at all.

use std::borrow::Cow;
use std::future::Future;
use std::task::Poll;

use fugue_platform::errcode::Code;
use fugue_proto::generated::fugue::vendors::v1 as pb;
use fugue_transcript::Redactor;
use fugue_vendor_contract::composer::AttachmentCandidate;
use fugue_vendor_contract::{CheckOutcome, Init, LoginState, Model, Observation, Probe, SlashCommand};
use futures::future::BoxFuture;
use futures::FutureExt;
use tokio::sync::Notify;

use super::super::composer::VendorChecks;
use super::super::released_through;
use super::*;
use crate::services::accounts::Checked;
use crate::services::transcript::Masker;

/// How long a composer read waits for the vendor.
const WAIT: Duration = Duration::from_secs(4);
/// Comfortably past the granularity of a timer.
const MARGIN: Duration = Duration::from_millis(5);

/// A check of the vendor that ends at once, or never.
#[derive(Default)]
struct Check {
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
    let claude = &draft.groups[0];
    assert!(claude.loading && claude.reason.is_empty(), "{claude:?}");

    // The others answer as after a failed check.
    let state = after_the_wait(host.service.composer_state(&check, &session, None), &check.asked).await.unwrap();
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
    let (listings, adapter, logger) = (&host.service.listings, &host.service.adapter, &host.service.logger);
    let fresh = listings.within(adapter, logger, WAIT).await.unwrap();
    assert!(!fresh.refreshing);
    host.vendor.listing_gate.hold();
    tokio::time::advance(Duration::from_secs(601)).await;
    let old = listings.within(adapter, logger, Duration::ZERO).await.unwrap();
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
    fs::remove_dir(host.data.dir.join("repo")).unwrap();
    let draft = host.service.draft_composer(&check, draft_of(&host)).await.unwrap();
    assert!(draft.usable_root_names.is_empty() && draft.send_blocked, "{draft:?}");
    host.stop().await;
}

/// A model name is the vendor's or the client's text: a value protected after it was listed or
/// recorded must not come back in it.
#[tokio::test(flavor = "multi_thread")]
async fn a_model_name_leaves_the_host_masked_or_not_at_all() {
    let host = Host::start().await;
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
        let tree = host.service.session_tree(&super::super::tree::NoRequests, request).await.unwrap();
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

fn command(name: &str, description: &str) -> SlashCommand {
    SlashCommand { name: name.to_owned(), description: description.to_owned() }
}

fn texts(menu: &pb::GetCommandMenuResponse) -> String {
    let rows = menu.groups.iter().flat_map(|group| &group.rows);
    rows.map(|row| format!("{} {} {};", row.key, row.name, row.description)).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_list_leaves_the_host_masked_or_not_at_all() {
    let host = Host::start().await;
    let session = host.session().await;
    let listed = vec![command("review", &format!("uses {SECRET}")), command(SECRET, "")];
    host.vendor.commands.lock().unwrap().clone_from(&listed);
    emit_and_wait(&host, &session, initialised(listed)).await;
    let live = pb::GetCommandMenuRequest { session_id: session.clone(), ..Default::default() };
    let draft = pb::GetCommandMenuRequest { workspace_id: host.data.workspace.clone(), root_name: "repo".to_owned(), ..Default::default() };
    for request in [&live, &draft] {
        let menu = host.service.command_menu(request.clone()).await.unwrap();
        let text = texts(&menu);
        assert!(text.contains("review") && !text.contains(SECRET), "{text}");
    }
    // A lock drops the values to mask with, and the lists are still in memory: no name leaves.
    host.data.vault.lock();
    for request in [&live, &draft] {
        let menu = host.service.command_menu(request.clone()).await.unwrap();
        let text = texts(&menu);
        assert!(!text.contains("review") && !text.contains(SECRET), "{text}");
    }
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    host.stop().await;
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

/// Emits `observation` and waits for a state event newer than those already there.
async fn emit_and_wait(host: &Host, session: &str, observation: Observation) {
    let last = host.journal(session).await.last().map_or(0, |event| event.sequence);
    host.vendor.emit(observation);
    host.until(session, |event| event.sequence > last && event.kind == "VendorSessionStateChanged").await;
}

fn initialised(listed: Vec<SlashCommand>) -> Observation {
    Observation { init: Some(Init { slash_commands: listed, ..Init::default() }), ..Observation::default() }
}

async fn draft_menu(host: &Host) -> pb::GetCommandMenuResponse {
    let request =
        pb::GetCommandMenuRequest { workspace_id: host.data.workspace.clone(), root_name: "repo".to_owned(), ..Default::default() };
    host.service.command_menu(request).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_taken_off_the_list_leaves_the_draft_at_once() {
    let host = Host::start().await;
    let session = host.session().await;
    let both = vec![command("review", ""), command("gone", "")];
    host.vendor.commands.lock().unwrap().clone_from(&both);
    emit_and_wait(&host, &session, initialised(both)).await;
    let kept = vec![command("review", "")];
    host.vendor.commands.lock().unwrap().clone_from(&kept);
    // No `init` follows: the report of the change is all there is.
    emit_and_wait(&host, &session, Observation { commands: Some(kept), ..Observation::default() }).await;
    let text = texts(&draft_menu(&host).await);
    assert!(text.contains("review") && !text.contains("gone"), "{text}");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_first_report_of_no_commands_is_remembered_and_told_when_it_replaces_a_list() {
    let states = |events: Vec<RecordedEvent>| events.iter().filter(|event| event.kind == "VendorSessionStateChanged").count();

    // Nothing was remembered: the empty list is, and no event tells of it, as on the Go host.
    let host = Host::start().await;
    let session = host.session().await;
    let none = draft_menu(&host).await;
    let before = states(host.journal(&session).await);
    host.vendor.emit(initialised(Vec::new()));
    // The handle is the one event, and shows that the report before it was taken.
    host.report_handle(&session).await;
    assert_eq!(states(host.journal(&session).await), before + 1);
    assert_ne!(draft_menu(&host).await.note, none.note);
    host.stop().await;

    // A list from an earlier session is replaced by a new session that reports none.
    let host = Host::start().await;
    let first = host.session().await;
    let old = vec![command("old", "")];
    host.vendor.commands.lock().unwrap().clone_from(&old);
    emit_and_wait(&host, &first, initialised(old)).await;
    assert!(texts(&draft_menu(&host).await).contains("old"));
    // The fake vendor has one output: the first session ends before the second takes it.
    host.service.close_command("close-1", &first).await.unwrap();
    let second = host.service.start_command("start-2", "claude", host.target()).await.unwrap().session_id;
    host.vendor.commands.lock().unwrap().clear();
    let before = states(host.journal(&second).await);
    host.vendor.emit(initialised(Vec::new()));
    host.report_handle(&second).await;
    let text = texts(&draft_menu(&host).await);
    assert!(!text.contains("old"), "{text}");
    assert_eq!(states(host.journal(&second).await), before + 2);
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
