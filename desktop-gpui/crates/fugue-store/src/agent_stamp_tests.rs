//! The vault stamp of a request (FUG-520), over the scripted link of the store's tests.

use fugue_hostlink::{VaultCommand, VaultFailure};

use super::super::stamp::MAX_AHEAD;
use super::*;

/// The host says `state` at `revision` of the incarnation `run`.
fn status(rig: &mut Rig, run: &str, revision: u64, state: &str, cx: &mut TestAppContext) {
    rig.vault_seq += 1;
    let seq = rig.vault_seq;
    let status = VaultStatus { state: state.into(), revision, incarnation: run.into(), ..Default::default() };
    rig.store.update(cx, |store, cx| store.apply(Update::Vault(VaultUpdate::Status { seq, result: Ok(status) }), cx));
    cx.run_until_parked();
}

fn read_failed(rig: &mut Rig, cx: &mut TestAppContext) {
    rig.vault_seq += 1;
    let seq = rig.vault_seq;
    let result = Err(VaultFailure { code: "unavailable".into(), retry_after_seconds: 0 });
    rig.store.update(cx, |store, cx| store.apply(Update::Vault(VaultUpdate::Status { seq, result }), cx));
    cx.run_until_parked();
}

fn stamped(id: &str, run: &str, revision: u64) -> Box<AgentRequest> {
    let mut request = request(id, "ws-a", 9_000);
    request.vault = (run.to_owned(), revision);
    request
}

/// True when the status was asked for since the last look.
fn asked_status(rig: &mut Rig) -> bool {
    let mut asked = false;
    while let Ok(command) = rig.sent.try_recv() {
        asked |= matches!(command, Command::Vault(VaultCommand::Status));
    }
    asked
}

/// What the window's frame is told.
fn listen(window: &Window, cx: &mut TestAppContext) -> Entity<Vec<String>> {
    let said = cx.new(|_| Vec::new());
    said.update(cx, |_, cx| {
        cx.subscribe(&window.agent, |said: &mut Vec<String>, _, event: &AgentEvent, _| said.push(format!("{event:?}"))).detach();
    });
    cx.run_until_parked();
    said
}

/// The host's answer to a card the user pressed.
fn got(rig: &Rig, window: &Window, request: Box<AgentRequest>, asked_in: VaultEpoch, cx: &mut TestAppContext) {
    let request_id = request.request_id.clone();
    let update = Update::Agent(AgentUpdate::Got { owner: window.owner, request_id, asked_in, result: Ok(request) });
    rig.store.update(cx, |store, cx| store.apply(update, cx));
    cx.run_until_parked();
}

/// A store whose vault is open in the run `one` at revision 5, with one window on `ws-a`.
fn opened(cx: &mut TestAppContext) -> (Rig, Window) {
    let mut rig = rig(cx);
    status(&mut rig, "one", 5, "unlocked", cx);
    let window = window(&rig, 0, cx);
    watch(&window, Some("ws-a"), cx);
    asked_status(&mut rig);
    (rig, window)
}

#[gpui::test]
fn a_stamp_of_another_run_or_an_earlier_state_is_dropped(cx: &mut TestAppContext) {
    let (mut rig, window) = opened(cx);
    arrive(&rig, &window, stamped("other", "two", 5), cx);
    arrive(&rig, &window, stamped("earlier", "one", 4), cx);
    assert!(held(&window, cx).is_empty());
    assert!(!asked_status(&mut rig), "nothing is read for one that is dropped");
    arrive(&rig, &window, stamped("now", "one", 5), cx);
    arrive(&rig, &window, request("older-host", "ws-a", 9_000), cx);
    assert_eq!(held(&window, cx), ["now", "older-host"]);
}

#[gpui::test]
fn a_stamp_ahead_of_the_status_waits_for_its_read(cx: &mut TestAppContext) {
    let (mut rig, window) = opened(cx);
    arrive(&rig, &window, stamped("ahead", "one", 7), cx);
    assert!(held(&window, cx).is_empty() && asked_status(&mut rig), "the status is read first");
    // A read that was served before the change says nothing yet.
    status(&mut rig, "one", 6, "unlocked", cx);
    assert!(held(&window, cx).is_empty());
    status(&mut rig, "one", 7, "unlocked", cx);
    assert_eq!(held(&window, cx), ["ahead"]);
}

#[gpui::test]
fn a_stamp_ahead_goes_with_a_read_that_does_not_open_it(cx: &mut TestAppContext) {
    let (mut rig, window) = opened(cx);
    arrive(&rig, &window, stamped("failed", "one", 7), cx);
    read_failed(&mut rig, cx);
    status(&mut rig, "one", 7, "unlocked", cx);
    assert!(held(&window, cx).is_empty(), "the read failed");
    arrive(&rig, &window, stamped("locked", "one", 9), cx);
    status(&mut rig, "one", 9, "locked", cx);
    status(&mut rig, "one", 9, "unlocked", cx);
    assert!(held(&window, cx).is_empty(), "the state it was made in is a locked one");
    arrive(&rig, &window, stamped("passed", "one", 10), cx);
    status(&mut rig, "one", 11, "unlocked", cx);
    assert!(held(&window, cx).is_empty(), "the vault has moved past it");
    arrive(&rig, &window, stamped("moved", "one", 12), cx);
    watch(&window, Some("ws-b"), cx);
    watch(&window, Some("ws-a"), cx);
    status(&mut rig, "one", 12, "unlocked", cx);
    assert!(held(&window, cx).is_empty(), "the window left its workspace while it waited");
}

#[gpui::test]
fn a_change_of_the_vault_keeps_only_what_was_made_after_it(cx: &mut TestAppContext) {
    let (rig, window) = opened(cx);
    arrive(&rig, &window, stamped("now", "one", 5), cx);
    arrive(&rig, &window, request("unstamped", "ws-a", 9_000), cx);
    window.agent.update(cx, |agent, cx| agent.vault_changed(cx));
    assert_eq!(held(&window, cx), ["now"]);
}

#[gpui::test]
fn a_card_is_judged_by_its_stamp_too(cx: &mut TestAppContext) {
    let (mut rig, window) = opened(cx);
    let said = listen(&window, cx);
    let asked_in = vault_epoch(&rig, cx);
    got(&rig, &window, stamped("stale", "one", 4), asked_in.clone(), cx);
    got(&rig, &window, stamped("ahead", "one", 6), asked_in, cx);
    assert!(held(&window, cx).is_empty() && asked_status(&mut rig));
    assert_eq!(said.read_with(cx, |said, _| said.clone()), [r#"Unread { request_id: "stale" }"#]);
    // The user asked for it: it stays though the window has moved on meanwhile.
    watch(&window, Some("ws-b"), cx);
    status(&mut rig, "one", 6, "unlocked", cx);
    assert_eq!(held(&window, cx), ["ahead"]);
}

#[gpui::test]
fn one_status_read_at_a_time_and_one_more_for_what_came_meanwhile(cx: &mut TestAppContext) {
    let (mut rig, window) = opened(cx);
    arrive(&rig, &window, stamped("first", "one", 7), cx);
    assert!(asked_status(&mut rig));
    arrive(&rig, &window, stamped("second", "one", 8), cx);
    assert!(!asked_status(&mut rig), "a read is out");
    status(&mut rig, "one", 7, "unlocked", cx);
    assert!(asked_status(&mut rig), "the one that came meanwhile is read for");
    status(&mut rig, "one", 7, "unlocked", cx);
    assert!(!asked_status(&mut rig), "nothing came since that read, so no loop");
    status(&mut rig, "one", 8, "unlocked", cx);
    assert!(held(&window, cx).contains(&"second".to_owned()));
}

#[gpui::test]
fn one_that_waits_for_the_status_runs_out_and_one_pushed_out_is_said(cx: &mut TestAppContext) {
    let (mut rig, window) = opened(cx);
    let said = listen(&window, cx);
    window.agent.update(cx, |agent, cx| agent.on_test_clock(1_000, cx));
    let asked_in = vault_epoch(&rig, cx);
    for at in 0..=MAX_AHEAD {
        got(&rig, &window, stamped(&format!("card-{at}"), "one", 9), asked_in.clone(), cx);
    }
    assert_eq!(said.read_with(cx, |said, _| said.clone()), [r#"Unread { request_id: "card-0" }"#]);
    cx.executor().advance_clock(Duration::from_secs(9));
    cx.run_until_parked();
    assert_eq!(said.read_with(cx, |said, _| said.len()), MAX_AHEAD + 1, "each that ran out is said");
    status(&mut rig, "one", 9, "unlocked", cx);
    assert!(held(&window, cx).is_empty());
}

#[gpui::test]
fn a_status_that_cannot_be_asked_drops_what_waits(cx: &mut TestAppContext) {
    let (mut rig, window) = opened(cx);
    let said = listen(&window, cx);
    let asked_in = vault_epoch(&rig, cx);
    // The link is gone: nothing can be sent.
    rig.sent.close();
    got(&rig, &window, stamped("card", "one", 9), asked_in, cx);
    assert_eq!(said.read_with(cx, |said, _| said.clone()), [r#"Unread { request_id: "card" }"#]);
    status(&mut rig, "one", 9, "unlocked", cx);
    assert!(held(&window, cx).is_empty());
}
