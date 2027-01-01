//! The windows' watches over a scripted link: what is sent, whose request is whose, and what drops them.

use std::collections::BTreeMap;
use std::time::Duration;

use fugue_hostlink::{AgentCommand, AgentLoad, AgentRequest, AgentUpdate, Command, Handle, RpcFailure, Update, VaultStatus, VaultUpdate};
use gpui::{AppContext as _, Entity, TestAppContext};
use tokio::sync::mpsc::UnboundedReceiver;

use super::*;
use crate::store::SessionStore;
use crate::window_state::WindowState;
use crate::WINDOW_IDS;

const SCREEN: &str = "example.editor";

struct Rig {
    store: Entity<SessionStore>,
    sent: UnboundedReceiver<Command>,
    vault_seq: u64,
}

struct Window {
    /// Dropping it closes the window.
    _state: Entity<WindowState>,
    agent: Entity<AgentStore>,
    owner: u64,
}

fn vault(rig: &mut Rig, state: &str, cx: &mut TestAppContext) {
    rig.vault_seq += 1;
    let seq = rig.vault_seq;
    let status = VaultStatus { state: state.into(), revision: seq, ..Default::default() };
    rig.store.update(cx, |store, cx| store.apply(Update::Vault(VaultUpdate::Status { seq, result: Ok(status) }), cx));
    cx.run_until_parked();
}

fn rig(cx: &mut TestAppContext) -> Rig {
    let (handle, sent) = Handle::watched();
    let store = cx.new(|cx| SessionStore::linked(handle, None, cx));
    let mut rig = Rig { store, sent, vault_seq: 0 };
    vault(&mut rig, "unlocked", cx);
    rig
}

fn window(rig: &Rig, n: usize, cx: &mut TestAppContext) -> Window {
    let state = cx.new(|cx| WindowState::new(WINDOW_IDS[n], rig.store.clone(), cx));
    let agent = state.read_with(cx, |state, _| state.agent().clone());
    agent.update(cx, |agent, cx| agent.on_test_clock(1_000, cx));
    let owner = agent.read_with(cx, |agent, _| agent.key().raw());
    Window { _state: state, agent, owner }
}

/// What the link was asked about agents, in words.
fn asked(rig: &mut Rig) -> Vec<String> {
    let mut asked = Vec::new();
    while let Ok(command) = rig.sent.try_recv() {
        let Command::Agent(command) = command else { continue };
        asked.push(match command {
            AgentCommand::Watch { owner, workspace_id, screens } => format!("watch {owner} {workspace_id} {}", screens.join(",")),
            AgentCommand::Unwatch { owner } => format!("unwatch {owner}"),
            AgentCommand::Get { owner, workspace_id, request_id } => format!("get {owner} {workspace_id} {request_id}"),
            AgentCommand::Mute { session_id, screen, target } => format!("mute {session_id} {screen} {target:?}"),
        });
    }
    asked
}

fn watch(window: &Window, workspace: Option<&str>, cx: &mut TestAppContext) {
    window.agent.update(cx, |agent, cx| agent.watch(workspace, &[SCREEN], cx));
    cx.run_until_parked();
}

fn request(id: &str, workspace: &str, expires_at_ms: i64) -> Box<AgentRequest> {
    Box::new(AgentRequest {
        request_id: id.into(),
        workspace_id: workspace.into(),
        session_id: "sess-1".into(),
        session_label: "claude".into(),
        screen: SCREEN.into(),
        title: String::new(),
        target: BTreeMap::from([("id".to_owned(), id.to_owned())]),
        view: None,
        load: AgentLoad::Auto,
        opened_by_session: true,
        expires_at_ms,
        draft: Vec::new(),
        action: None,
        result_id: None,
    })
}

fn arrive(rig: &Rig, window: &Window, request: Box<AgentRequest>, cx: &mut TestAppContext) {
    let update = Update::Agent(AgentUpdate::Request { owner: window.owner, request });
    rig.store.update(cx, |store, cx| store.apply(update, cx));
    cx.run_until_parked();
}

fn held(window: &Window, cx: &mut TestAppContext) -> Vec<String> {
    window.agent.read_with(cx, |agent, _| agent.held().map(|request| request.request_id.clone()).collect())
}

#[gpui::test]
fn two_windows_watch_their_own_workspaces_and_hold_their_own(cx: &mut TestAppContext) {
    let mut rig = rig(cx);
    let (one, two) = (window(&rig, 0, cx), window(&rig, 1, cx));
    asked(&mut rig);
    watch(&one, Some("ws-a"), cx);
    watch(&two, Some("ws-b"), cx);
    watch(&two, Some("ws-b"), cx);
    let expected = [format!("watch {} ws-a {SCREEN}", one.owner), format!("watch {} ws-b {SCREEN}", two.owner)];
    assert_eq!(asked(&mut rig), expected, "the same ask is sent once");
    arrive(&rig, &one, request("a", "ws-a", 9_000), cx);
    arrive(&rig, &two, request("b", "ws-b", 9_000), cx);
    assert_eq!((held(&one, cx), held(&two, cx)), (vec!["a".to_owned()], vec!["b".to_owned()]));
}

#[gpui::test]
fn a_workspace_change_drops_what_was_held_and_what_was_on_its_way(cx: &mut TestAppContext) {
    let mut rig = rig(cx);
    let window = window(&rig, 0, cx);
    watch(&window, Some("ws-a"), cx);
    arrive(&rig, &window, request("a", "ws-a", 9_000), cx);
    watch(&window, Some("ws-b"), cx);
    assert!(held(&window, cx).is_empty());
    arrive(&rig, &window, request("late", "ws-a", 9_000), cx);
    assert!(held(&window, cx).is_empty(), "a workspace that is not shown any more");
    asked(&mut rig);
    watch(&window, None, cx);
    assert_eq!(asked(&mut rig), [format!("unwatch {}", window.owner)]);
    arrive(&rig, &window, request("none", "ws-b", 9_000), cx);
    assert!(held(&window, cx).is_empty());
}

#[gpui::test]
fn a_request_runs_out_on_its_own(cx: &mut TestAppContext) {
    let rig = rig(cx);
    let window = window(&rig, 0, cx);
    watch(&window, Some("ws-a"), cx);
    arrive(&rig, &window, request("late", "ws-a", 1_000), cx);
    assert!(held(&window, cx).is_empty(), "ran out before it arrived");
    arrive(&rig, &window, request("a", "ws-a", 3_000), cx);
    arrive(&rig, &window, request("b", "ws-a", 5_000), cx);
    cx.executor().advance_clock(Duration::from_millis(1_999));
    assert_eq!(held(&window, cx).len(), 2);
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(held(&window, cx), ["b"]);
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert!(held(&window, cx).is_empty());
    assert!(window.agent.read_with(cx, |agent, _| agent.timer.is_none()), "nothing runs when nothing is held");
}

#[gpui::test]
fn a_vault_lock_drops_every_request_and_takes_none(cx: &mut TestAppContext) {
    let mut rig = rig(cx);
    let (one, two) = (window(&rig, 0, cx), window(&rig, 1, cx));
    watch(&one, Some("ws-a"), cx);
    watch(&two, Some("ws-b"), cx);
    arrive(&rig, &one, request("a", "ws-a", 9_000), cx);
    arrive(&rig, &two, request("b", "ws-b", 9_000), cx);
    vault(&mut rig, "locked", cx);
    assert!(held(&one, cx).is_empty() && held(&two, cx).is_empty());
    arrive(&rig, &one, request("c", "ws-a", 9_000), cx);
    assert!(held(&one, cx).is_empty(), "nothing arrives behind the vault");
    vault(&mut rig, "unlocked", cx);
    arrive(&rig, &one, request("d", "ws-a", 9_000), cx);
    assert_eq!(held(&one, cx), ["d"]);
}

#[gpui::test]
fn a_closed_window_ends_its_watch(cx: &mut TestAppContext) {
    let mut rig = rig(cx);
    let (one, two) = (window(&rig, 0, cx), window(&rig, 1, cx));
    watch(&one, Some("ws-a"), cx);
    watch(&two, Some("ws-a"), cx);
    asked(&mut rig);
    let owner = two.owner;
    drop(two);
    cx.update(|_| {});
    cx.run_until_parked();
    assert_eq!(asked(&mut rig), [format!("unwatch {owner}")]);
    assert_eq!(rig.store.read_with(cx, |store, _| store.agents.len()), 1);
    drop(one);
}

#[gpui::test]
fn a_card_is_read_by_its_id_and_one_that_is_gone_is_said(cx: &mut TestAppContext) {
    let mut rig = rig(cx);
    let window = window(&rig, 0, cx);
    watch(&window, Some("ws-a"), cx);
    asked(&mut rig);
    let said = cx.new(|_| Vec::new());
    said.update(cx, |_, cx| {
        cx.subscribe(&window.agent, |said: &mut Vec<String>, _, event: &AgentEvent, _| said.push(format!("{event:?}"))).detach();
    });
    // The subscription is live only after this cycle.
    cx.run_until_parked();
    window.agent.update(cx, |agent, _| agent.open_request("req-1", "ws-b"));
    assert_eq!(asked(&mut rig), [format!("get {} ws-b req-1", window.owner)]);
    let answer = |result: Result<Box<AgentRequest>, RpcFailure>, cx: &mut TestAppContext| {
        let update = Update::Agent(AgentUpdate::Got { owner: window.owner, request_id: "req-1".into(), result });
        rig.store.update(cx, |store, cx| store.apply(update, cx));
        cx.run_until_parked();
    };
    let failure = |code: &str| Err(RpcFailure { code: code.into() });
    answer(failure("not_found"), cx);
    answer(failure("unavailable"), cx);
    answer(Ok(request("old", "ws-b", 1_000)), cx);
    // Asked for by the user, so it is held though the window watches another workspace.
    answer(Ok(request("req-1", "ws-b", 9_000)), cx);
    let gone = r#"Gone { request_id: "req-1" }"#;
    assert_eq!(said.read_with(cx, |said, _| said.clone()), [gone, r#"Unread { request_id: "req-1" }"#, gone]);
    assert_eq!(held(&window, cx), ["req-1"]);
}

#[gpui::test]
fn a_no_takes_the_request_and_mutes_its_screen_and_target(cx: &mut TestAppContext) {
    let mut rig = rig(cx);
    let window = window(&rig, 0, cx);
    watch(&window, Some("ws-a"), cx);
    arrive(&rig, &window, request("a", "ws-a", 9_000), cx);
    asked(&mut rig);
    let held_now = window.agent.read_with(cx, |agent, _| agent.held().next().cloned());
    window.agent.update(cx, |agent, cx| held_now.iter().for_each(|request| agent.decline(request, cx)));
    assert!(held(&window, cx).is_empty());
    assert_eq!(asked(&mut rig), [format!(r#"mute sess-1 {SCREEN} {{"id": "a"}}"#)]);
}
