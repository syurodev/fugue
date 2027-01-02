//! What is kept of a request that was shown, the answers to one that asked, and what a lock, a reconnect and a second
//! window do.

use fugue_store::{LinkState, Split, WINDOW_IDS};
use gpui::{AppContext as _, TestAppContext};

use super::rig::*;
use super::*;

use SlotKind::{Accounts, Session};

const UNSAVED: AskReason = AskReason { unsaved: true, saved_item: false, elsewhere: false };

#[gpui::test]
fn one_view_draws_two_screens_and_no_id_is_registered_twice(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.arrive(request("a", "ws-hostd"));
    rig.arrive(AgentRequest { screen: "example.list".into(), ..request("b", "ws-hostd") });
    assert_eq!((rig.kinds(), rig.shown()), (vec![Session, Accounts], vec!["a".to_owned(), "b".to_owned()]));
    let screens = rig.editor.read_with(rig.cx, |editor, _| editor.shown.iter().map(|each| each.screen.clone()).collect::<Vec<_>>());
    assert_eq!(screens, ["example.editor", "example.list"]);

    let editor = rig.editor.clone();
    assert_eq!(twice(&[screen(&editor), screen(&editor)]), Some("example.editor"));
    let registered = rig.frame.read_with(rig.cx, |frame, _| twice(&table(frame)));
    assert_eq!(registered, None, "two lines of the table register one id");
}

#[gpui::test]
fn a_banner_has_the_whole_request_of_the_page_in_view(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    assert_eq!(rig.banner_id(Accounts), None);
    rig.arrive(draft("a", "ws-hostd", Some("7"), true));
    let shown = rig.banner(Accounts).unwrap();
    assert_eq!((shown.request_id.as_str(), shown.session_label.as_str(), shown.draft.len()), ("a", "claude", 1));
    // The form is filled and not saved, and the old value of its field is still to be had.
    let old = rig.frame.read_with(rig.cx, |frame, cx| frame.agent_saved(&shown, "name", cx));
    assert_eq!(old, Some("the saved name of 7".into()));
    // A maximized slot hides the page; it does not give it up.
    rig.change(|frame, cx| {
        let other = frame.grid.active();
        frame.toggle_maximize(other, cx);
    });
    assert_eq!(rig.banner_id(Accounts).as_deref(), Some("a"));
}

#[gpui::test]
fn a_dismissed_banner_keeps_the_request_until_the_page_lets_go(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.arrive(draft("a", "ws-hostd", Some("7"), true));
    let dismissed = |rig: &mut Rig<'_>| rig.requests.read_with(rig.cx, |requests, _| requests.dismissed("a"));
    assert!(!dismissed(&mut rig));
    rig.requests.update(rig.cx, |requests, cx| requests.dismiss("a", cx));
    rig.cx.run_until_parked();
    // The form is still filled and unsaved: the old values are still to be compared with it.
    let shown = rig.banner(Accounts).unwrap();
    let old = rig.frame.read_with(rig.cx, |frame, cx| frame.agent_saved(&shown, "name", cx));
    assert_eq!((dismissed(&mut rig), old), (true, Some("the saved name of 7".into())));
    rig.leave_page();
    assert_eq!((rig.banner_id(Accounts), rig.kept("a"), dismissed(&mut rig)), (None, false, false));
}

#[gpui::test]
fn what_no_page_holds_any_more_is_forgotten(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.arrive(draft("a", "ws-hostd", None, false));
    // Saved: the values go with it.
    rig.leave_page();
    assert_eq!((rig.banner_id(Accounts), rig.kept("a")), (None, false));
    // Another screen of the same view takes the page.
    rig.arrive(request("b", "ws-hostd"));
    rig.arrive(AgentRequest { screen: "example.list".into(), ..request("c", "ws-hostd") });
    assert_eq!((rig.banner_id(Accounts).as_deref(), rig.kept("b")), (Some("c"), false));
}

#[gpui::test]
fn a_page_kept_with_its_slot_closed_still_says_who_asked_when_it_opens_again(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.arrive(draft("a", "ws-hostd", None, false));
    rig.change(|frame, cx| {
        let slot = frame.grid.slots().into_iter().find(|slot| slot.kind == Accounts).unwrap().id;
        frame.close_slot(slot, cx);
    });
    assert_eq!((rig.kinds(), rig.kept("a")), (vec![Session], true));
    rig.change(|frame, cx| frame.split_slot(frame.grid.active(), Split::Right, cx));
    rig.change(|frame, cx| frame.open_kind(Accounts, cx));
    assert_eq!(rig.banner_id(Accounts).as_deref(), Some("a"));
    // The view lets the page go.
    rig.leave_page();
    assert_eq!((rig.banner_id(Accounts), rig.kept("a")), (None, false));
}

#[gpui::test]
fn a_yes_shows_it_as_any_other_and_a_no_drops_it(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.arrive(draft("yes", "ws-hostd", Some("7"), false));
    rig.arrive(draft("no", "ws-hostd", Some("8"), false));
    rig.answer("no", false);
    assert_eq!((rig.held(), rig.shown()), (1, Vec::new()));
    // Closed after the question: a yes opens it again.
    rig.change(|frame, cx| {
        let slot = frame.grid.slots().into_iter().find(|slot| slot.kind == Accounts).unwrap().id;
        frame.close_slot(slot, cx);
    });
    rig.answer("yes", true);
    assert_eq!((rig.kinds(), rig.shown()), (vec![Session, Accounts], vec!["yes".to_owned()]));
    assert_eq!(rig.banner_id(Accounts), Some("yes".to_owned()));
}

#[gpui::test]
fn a_yes_to_a_saved_item_does_not_cover_edits_made_since(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.arrive(draft("a", "ws-hostd", Some("7"), false));
    rig.unsaved(true);
    rig.answer("a", true);
    assert_eq!((rig.shown(), rig.asking()), (Vec::new(), vec![("a".to_owned(), UNSAVED)]));
    rig.answer("a", true);
    assert_eq!(rig.shown(), ["a"]);
}

#[gpui::test]
fn one_question_names_both_reasons_and_one_yes_answers_both(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.unsaved(true);
    rig.arrive(draft("a", "ws-hostd", Some("7"), false));
    assert_eq!(
        (rig.shown(), rig.asking()),
        (Vec::new(), vec![("a".to_owned(), AskReason { unsaved: true, saved_item: true, elsewhere: false })])
    );
    rig.answer("a", true);
    assert_eq!((rig.shown(), rig.asking()), (vec!["a".to_owned()], Vec::new()));
}

#[gpui::test]
fn the_old_value_of_a_field_comes_from_the_module(cx: &mut TestAppContext) {
    let store = demo(cx);
    let rig = open_window(&store, "main", cx);
    let request = draft("a", "ws-hostd", Some("7"), false);
    let old = rig.frame.read_with(rig.cx, |frame, cx| (frame.agent_saved(&request, "name", cx), frame.agent_saved(&request, "port", cx)));
    assert_eq!(old, (Some("the saved name of 7".into()), None));
}

#[gpui::test]
fn a_lock_and_unlock_that_no_frame_drew_empties_the_screens(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.store.update(rig.cx, |store, cx| {
        store.gate_demo(cx);
        store.report_vault("unlocked", cx);
    });
    rig.cx.run_until_parked();
    rig.arrive(request("a", "ws-hostd"));
    assert_eq!(rig.shown(), ["a"]);
    rig.store.update(rig.cx, |store, cx| {
        store.report_vault("locked", cx);
        store.report_vault("unlocked", cx);
    });
    rig.cx.run_until_parked();
    assert_eq!(rig.editor.read_with(rig.cx, |editor, _| (editor.locked, editor.shown.len())), (1, 0));
    assert_eq!((rig.banner_id(Accounts), rig.kept("a"), rig.held()), (None, false, 0));
}

#[gpui::test]
fn a_reconnect_with_the_vault_unchanged_empties_nothing_and_watches_once_the_vault_is_read(cx: &mut TestAppContext) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    rig.store.update(rig.cx, |store, cx| {
        store.gate_demo(cx);
        store.report_link(LinkState::Connected { host_version: String::new() }, cx);
        store.report_vault("unlocked", cx);
    });
    rig.cx.run_until_parked();
    rig.arrive(request("a", "ws-hostd"));
    for link in [LinkState::Disconnected, LinkState::Connected { host_version: String::new() }] {
        rig.store.update(rig.cx, |store, cx| store.report_link(link, cx));
        rig.cx.run_until_parked();
    }
    assert_eq!(rig.watched(), None, "the vault of the new connection is not read yet");
    rig.store.update(rig.cx, |store, cx| store.report_vault_again("unlocked", cx));
    rig.cx.run_until_parked();
    assert_eq!(rig.watched().as_deref(), Some("ws-hostd"));
    assert_eq!(rig.editor.read_with(rig.cx, |editor, _| (editor.locked, editor.shown.len())), (0, 1));
    assert_eq!(rig.banner_id(Accounts).as_deref(), Some("a"));
}

#[gpui::test]
fn two_windows_on_one_workspace_show_only_what_each_was_given_and_none_is_raised(cx: &mut TestAppContext) {
    let store = demo(cx);
    let (first, first_requests, first_handle) = {
        let mut rig = open_window(&store, "main", cx);
        rig.on_session("sess-claude-host");
        let handle = rig.cx.update(|window, _| window.window_handle());
        (rig.frame.clone(), rig.requests.clone(), handle)
    };
    let mut other = open_window(&store, WINDOW_IDS[1], cx);
    other.on_session("sess-claude-host");
    assert_eq!(other.workspace_shown(), "ws-hostd");
    assert_eq!(first_requests.read_with(other.cx, |requests, _| requests.watched().map(str::to_owned)), other.watched());
    other.cx.update_window(first_handle, |_, window, _| window.activate_window()).unwrap();
    other.cx.run_until_parked();
    // The host picks one of the two; the other is told nothing.
    other.arrive(request("b", "ws-hostd"));
    assert_eq!((other.shown(), other.kinds()), (vec!["b".to_owned()], vec![Session, Accounts]));
    assert_eq!(first.read_with(other.cx, |frame, _| frame.grid.slots().len()), 1);
    assert!(!other.cx.update(|window, _| window.is_window_active()), "the window in the back was raised");
}
