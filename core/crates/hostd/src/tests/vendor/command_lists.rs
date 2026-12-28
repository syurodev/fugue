//! The command list of a composer: what a session and a draft show of it, and when a change is
//! told.

use fugue_proto::generated::fugue::vendors::v1 as pb;
use fugue_vendor_contract::{Init, Observation, SlashCommand};

use super::*;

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
    let before = host.transcripts.records().snapshot(&session).await.unwrap().updated_at;
    // No `init` follows: the report of the change is all there is.
    emit_and_wait(&host, &session, Observation { commands: Some(kept), ..Observation::default() }).await;
    // To tell the readers of a new list is no activity.
    assert_eq!(host.transcripts.records().snapshot(&session).await.unwrap().updated_at, before);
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

/// Two sessions of one root share the list a draft shows: the latest report stands there.
#[tokio::test(flavor = "multi_thread")]
async fn a_list_reported_again_takes_back_the_shared_place() {
    let host = Host::start().await;
    let session = host.session().await;
    let mine = vec![command("mine", "")];
    host.vendor.commands.lock().unwrap().clone_from(&mine);
    emit_and_wait(&host, &session, initialised(mine.clone())).await;
    let revision = draft_menu(&host).await.seen_revision;
    // Another session of the same workspace and root reports its own.
    host.service.seen.put("claude", &host.data.workspace, "repo", vec![command("theirs", "")]);
    assert!(texts(&draft_menu(&host).await).contains("theirs"));
    emit_and_wait(&host, &session, initialised(mine.clone())).await;
    let menu = draft_menu(&host).await;
    assert!(texts(&menu).contains("mine") && !texts(&menu).contains("theirs"), "{menu:?}");
    assert!(menu.seen_revision > revision);
    // Said once more with nothing in between, it moves nothing and tells nobody: the one new
    // event is that of the handle, reported after it.
    let before = host.journal(&session).await.len();
    host.vendor.emit(initialised(mine.clone()));
    let handled = Init { session_id: HANDLE.to_owned(), slash_commands: mine, ..Init::default() };
    emit_and_wait(&host, &session, Observation { init: Some(handled), ..Observation::default() }).await;
    assert_eq!(host.journal(&session).await.len(), before + 1);
    assert_eq!(draft_menu(&host).await.seen_revision, menu.seen_revision);
    host.stop().await;
}
