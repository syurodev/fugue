//! The panes of the shown sessions: the set the link is told, the cap, routing by session id, what happens to an
//! update for a session nobody shows, the fan-out to every pane and the hand-off from a draft. Run on the GPUI test context.

use fugue_hostlink::{
    Command, ComposerCommand, ComposerUpdate, Handle, LinkState, Live, RowsCommand, TreeUpdate, Update, Write, MAX_FOLLOWED,
};
use gpui::{AppContext as _, Entity, TestAppContext};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::composer::ComposerEvent;
use crate::composer_model::{Handoff, Target};
use crate::composer_tests::{failure, host_in};
use crate::store::SessionStore;

struct Linked {
    store: Entity<SessionStore>,
    sent: UnboundedReceiver<Command>,
}

fn linked(cx: &mut TestAppContext) -> Linked {
    let (handle, sent) = Handle::watched();
    let store = cx.new(|cx| SessionStore::linked(handle, None, cx));
    Linked { store, sent }
}

fn ids(of: &[&str]) -> Vec<String> {
    of.iter().map(|s| (*s).to_owned()).collect()
}

fn show(l: &Linked, of: &[&str], cx: &mut TestAppContext) {
    let set = ids(of);
    cx.update(|cx| l.store.update(cx, |s, cx| s.show_sessions(&set, cx)));
}

fn apply(l: &Linked, update: Update, cx: &mut TestAppContext) {
    cx.update(|cx| l.store.update(cx, |s, cx| s.apply(update, cx)));
}

/// The sets of every `Follow` sent since the last call.
fn follows(l: &mut Linked) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    while let Ok(command) = l.sent.try_recv() {
        if let Command::Follow(set) = command {
            out.push(set);
        }
    }
    out
}

fn pane_ids(l: &Linked, cx: &mut TestAppContext) -> Vec<String> {
    cx.update(|cx| l.store.read(cx).pane_ids())
}

fn locked(l: &Linked, id: &str, cx: &mut TestAppContext) -> Option<bool> {
    cx.update(|cx| l.store.read(cx).pane(id).map(|pane| pane.transcript.read(cx).locked()))
}

#[gpui::test]
fn the_link_is_told_each_new_set_and_only_when_the_set_changes(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["a"], cx);
    show(&l, &["a", "b"], cx);
    show(&l, &["b", "a"], cx);
    show(&l, &["b"], cx);
    show(&l, &["b"], cx);
    assert_eq!(follows(&mut l), [ids(&["a"]), ids(&["a", "b"]), ids(&["b"])]);
    assert_eq!(pane_ids(&l, cx), ids(&["b"]));
}

#[gpui::test]
fn empty_ids_and_repeats_make_no_pane(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["", "a", "a", ""], cx);
    assert_eq!(follows(&mut l), [ids(&["a"])]);
    assert_eq!(pane_ids(&l, cx), ids(&["a"]));
    show(&l, &[], cx);
    assert_eq!(follows(&mut l), [Vec::<String>::new()]);
    assert!(pane_ids(&l, cx).is_empty());
}

#[gpui::test]
fn a_set_over_the_cap_is_refused_whole_and_the_store_can_see_it(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["a"], cx);
    follows(&mut l);
    let many: Vec<String> = (0..=MAX_FOLLOWED).map(|n| format!("s{n}")).collect();
    let refs: Vec<&str> = many.iter().map(String::as_str).collect();
    show(&l, &refs, cx);
    assert!(follows(&mut l).is_empty(), "nothing is sent for a refused set");
    assert_eq!(pane_ids(&l, cx), ids(&["a"]), "no pane is dropped or made");
    let refused = cx.update(|cx| l.store.read(cx).follow_refused().cloned());
    assert_eq!(refused.map(|r| (r.requested, r.max)), Some((MAX_FOLLOWED + 1, MAX_FOLLOWED)));
    show(&l, &["a", "b"], cx);
    assert!(cx.update(|cx| l.store.read(cx).follow_refused().is_none()), "a set that is taken clears it");
    // The same refusal can come back from the link thread.
    apply(&l, Update::FollowRefused(fugue_hostlink::FollowRefused { requested: 9, max: 6 }), cx);
    assert!(cx.update(|cx| l.store.read(cx).follow_refused().is_some()));
}

#[gpui::test]
fn a_live_update_reaches_the_pane_of_its_session_only_and_one_for_an_unshown_session_is_dropped(cx: &mut TestAppContext) {
    let l = linked(cx);
    show(&l, &["a", "b"], cx);
    let snapshot = || Live::Snapshot { entries: Vec::new(), content_locked: true };
    apply(&l, Update::Live { session_id: "a".into(), live: snapshot() }, cx);
    assert_eq!((locked(&l, "a", cx), locked(&l, "b", cx)), (Some(true), Some(false)));
    apply(&l, Update::Live { session_id: "z".into(), live: snapshot() }, cx);
    assert_eq!((locked(&l, "z", cx), locked(&l, "b", cx)), (None, Some(false)), "nothing was made for z and b did not move");
    // A dropped pane stops taking updates.
    show(&l, &["b"], cx);
    apply(&l, Update::Live { session_id: "a".into(), live: snapshot() }, cx);
    assert_eq!(pane_ids(&l, cx), ids(&["b"]));
    assert_eq!(locked(&l, "b", cx), Some(false));
}

/// Makes each pane's composer show its session, as its view does, and answers its read.
fn shown_composers(l: &Linked, of: &[&str], cx: &mut TestAppContext) {
    for id in of {
        cx.update(|cx| {
            let pane = l.store.read(cx).pane(id).cloned().unwrap_or_else(|| panic!("a pane"));
            pane.composer.update(cx, |c, cx| {
                c.sync(None, "", cx);
            });
        });
    }
}

fn can_act(l: &Linked, id: &str, cx: &mut TestAppContext) -> Option<bool> {
    cx.update(|cx| l.store.read(cx).pane(id).map(|pane| pane.composer.read(cx).state().info().is_some()))
}

#[gpui::test]
fn a_composer_answer_goes_to_the_pane_of_its_session_and_a_model_menu_to_the_session_that_asked(cx: &mut TestAppContext) {
    let l = linked(cx);
    show(&l, &["a", "b"], cx);
    shown_composers(&l, &["a", "b"], cx);
    let state = |id: &str| ComposerUpdate::State { seq: 1, session_id: id.into(), result: Ok(Box::new(host_in("ready", ""))) };
    apply(&l, Update::Composer(state("a")), cx);
    assert_eq!((can_act(&l, "a", cx), can_act(&l, "b", cx)), (Some(true), Some(false)));
    apply(&l, Update::Composer(state("z")), cx);
    assert_eq!(pane_ids(&l, cx), ids(&["a", "b"]));
    apply(&l, Update::Composer(state("b")), cx);
    // Both sessions are in workspace w1; the menu read for `a` is not b's.
    let menu = |seq| ComposerUpdate::Draft {
        seq,
        workspace_id: "w1".into(),
        session_id: Some("a".into()),
        result: Ok(Box::new(crate::composer_tests::draft(false))),
    };
    apply(&l, Update::Composer(menu(5)), cx);
    let has_menu = |id: &str, cx: &mut TestAppContext| {
        cx.update(|cx| l.store.read(cx).pane(id).map(|p| p.composer.read(cx).state().models().is_some()))
    };
    assert_eq!((has_menu("a", cx), has_menu("b", cx)), (Some(true), Some(false)));
}

fn reads_of_sessions(l: &mut Linked) -> Vec<String> {
    let mut out = Vec::new();
    while let Ok(command) = l.sent.try_recv() {
        if let Command::Composer(ComposerCommand::ReadSession { session_id }) = command {
            out.push(session_id);
        }
    }
    out.sort();
    out
}

#[gpui::test]
fn a_signal_and_a_reconnect_reach_every_pane(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["a", "b"], cx);
    shown_composers(&l, &["a", "b"], cx);
    assert_eq!(reads_of_sessions(&mut l), ids(&["a", "b"]));
    let signal = || Update::Tree(TreeUpdate::Signal { workspaces: false, interaction: false });
    // A read of each is still waiting, so the signal only marks them dirty.
    apply(&l, signal(), cx);
    assert!(reads_of_sessions(&mut l).is_empty());
    // After a reconnect nothing sent before it will answer: the next signal reads again.
    apply(&l, Update::Link(LinkState::Connected { host_version: "1".into() }), cx);
    apply(&l, signal(), cx);
    assert_eq!(reads_of_sessions(&mut l), ids(&["a", "b"]));
}

#[gpui::test]
fn what_a_draft_hands_on_waits_for_the_pane_of_the_new_session(cx: &mut TestAppContext) {
    let l = linked(cx);
    let handoff =
        Handoff { session_id: "n".into(), text: "first prompt".into(), error: Some(("n".into(), "unavailable".into())), retry: None };
    cx.update(|cx| l.store.update(cx, |s, cx| s.panes.hand_off(handoff, cx)));
    show(&l, &["n"], cx);
    let (text, error) = cx.update(|cx| {
        let pane = l.store.read(cx).pane("n").cloned().unwrap_or_else(|| panic!("a pane"));
        let text = pane.composer.update(cx, |c, cx| c.sync(None, "", cx));
        (text, pane.composer.read(cx).state().error().map(str::to_owned))
    });
    assert_eq!((text.as_deref(), error.as_deref()), (Some("first prompt"), Some("unavailable")));
    assert_eq!(
        cx.update(|cx| l.store.read(cx).pane("n").map(|p| p.composer.read(cx).state().target().clone())),
        Some(Target::Session("n".into()))
    );
}

#[gpui::test]
fn text_kept_for_a_dropped_pane_comes_back_with_the_next_one(cx: &mut TestAppContext) {
    let l = linked(cx);
    show(&l, &["a"], cx);
    show(&l, &["b"], cx);
    cx.update(|cx| l.store.update(cx, |s, _| s.keep_session_text("a", "half a thought".into())));
    show(&l, &["a"], cx);
    let text = cx.update(|cx| {
        let pane = l.store.read(cx).pane("a").cloned().unwrap_or_else(|| panic!("a pane"));
        pane.composer.update(cx, |c, cx| c.sync(None, "", cx))
    });
    assert_eq!(text.as_deref(), Some("half a thought"));
}

/// Shows the composer of `id`, answers its read as ready, sends `text` and returns the command id of the send.
fn send_in(l: &mut Linked, id: &str, text: &str, cx: &mut TestAppContext) -> String {
    shown_composers(l, &[id], cx);
    let ready = ComposerUpdate::State { seq: 1, session_id: id.into(), result: Ok(Box::new(host_in("ready", ""))) };
    apply(l, Update::Composer(ready), cx);
    while l.sent.try_recv().is_ok() {}
    let sent = cx.update(|cx| {
        let pane = l.store.read(cx).pane(id).cloned().unwrap_or_else(|| panic!("a pane"));
        pane.composer.update(cx, |c, cx| c.submit(text, cx))
    });
    assert!(sent);
    let mut command_id = String::new();
    while let Ok(command) = l.sent.try_recv() {
        if let Command::Composer(ComposerCommand::Send { command_id: sent, .. }) = command {
            command_id = sent;
        }
    }
    command_id
}

fn restored(l: &Linked, id: &str, cx: &mut TestAppContext) -> (Option<String>, Option<String>) {
    cx.update(|cx| {
        let pane = l.store.read(cx).pane(id).cloned().unwrap_or_else(|| panic!("a pane"));
        let text = pane.composer.update(cx, |c, cx| c.sync(None, "", cx));
        (text, pane.composer.read(cx).state().error().map(str::to_owned))
    })
}

fn written(id: &str, result: Result<(), fugue_hostlink::RpcFailure>) -> Update {
    Update::Composer(ComposerUpdate::Written { op: Write::Send, session_id: id.into(), result })
}

#[gpui::test]
fn a_send_accepted_after_its_pane_was_dropped_is_not_given_back_as_text(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["a"], cx);
    send_in(&mut l, "a", "hi", cx);
    show(&l, &["b"], cx);
    cx.update(|cx| l.store.update(cx, |s, _| s.keep_session_text("a", "hi".into())));
    apply(&l, written("a", Ok(())), cx);
    show(&l, &["a"], cx);
    assert_eq!(restored(&l, "a", cx), (Some(String::new()), None));
}

#[gpui::test]
fn a_send_that_failed_after_its_pane_was_dropped_shows_the_failure_and_repeats_under_its_id(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["a"], cx);
    let first = send_in(&mut l, "a", "hi", cx);
    show(&l, &["b"], cx);
    cx.update(|cx| l.store.update(cx, |s, _| s.keep_session_text("a", "hi".into())));
    apply(&l, written("a", Err(failure("unavailable"))), cx);
    show(&l, &["a"], cx);
    assert_eq!(restored(&l, "a", cx), (Some("hi".to_owned()), Some("unavailable".to_owned())));
    let again = send_in(&mut l, "a", "hi", cx);
    assert_eq!(again, first, "the retry record came back with the pane");
}

#[gpui::test]
fn a_session_shown_again_while_its_write_is_in_flight_takes_its_composer_back(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["a"], cx);
    send_in(&mut l, "a", "hi", cx);
    let before = cx.update(|cx| l.store.read(cx).pane("a").map(|p| p.composer.entity_id()));
    show(&l, &["b"], cx);
    show(&l, &["a"], cx);
    let after = cx.update(|cx| l.store.read(cx).pane("a").map(|p| p.composer.entity_id()));
    assert_eq!(before, after);
    assert!(cx.update(|cx| l.store.read(cx).pane("a").is_some_and(|p| p.composer.read(cx).writing())));
    apply(&l, written("a", Ok(())), cx);
    assert!(cx.update(|cx| l.store.read(cx).pane("a").is_some_and(|p| !p.composer.read(cx).writing())));
}

fn tags(l: &mut Linked) -> Vec<u64> {
    let mut out = Vec::new();
    while let Ok(command) = l.sent.try_recv() {
        if let Command::Rows(RowsCommand::Read { tag, .. }) = command {
            out.push(tag);
        }
    }
    out
}

#[gpui::test]
fn a_pane_made_again_for_a_session_never_reuses_the_tag_of_an_older_read(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["a"], cx);
    let first = tags(&mut l);
    show(&l, &["b"], cx);
    show(&l, &["a"], cx);
    let again = tags(&mut l);
    assert!(!first.is_empty() && again.len() >= 2);
    assert!(again.iter().all(|tag| !first.contains(tag)));
}

#[gpui::test]
fn text_handed_to_a_composer_that_shows_the_session_reaches_its_input_as_an_event(cx: &mut TestAppContext) {
    let l = linked(cx);
    show(&l, &["n"], cx);
    shown_composers(&l, &["n"], cx);
    let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let pane = cx.update(|cx| l.store.read(cx).pane("n").cloned().unwrap_or_else(|| panic!("a pane")));
    let seen = events.clone();
    cx.update(|cx| cx.subscribe(&pane.composer, move |_, event: &ComposerEvent, _| seen.borrow_mut().push(event.clone())).detach());
    let handoff = Handoff { session_id: "n".into(), text: "again".into(), error: None, retry: None };
    cx.update(|cx| l.store.update(cx, |s, cx| s.panes.hand_off(handoff, cx)));
    assert_eq!(events.borrow().as_slice(), [ComposerEvent::Restore { key: "n".into(), text: "again".into() }]);
}

#[gpui::test]
fn kept_text_is_bounded_and_empty_text_forgets_the_entry(cx: &mut TestAppContext) {
    let l = linked(cx);
    cx.update(|cx| {
        l.store.update(cx, |s, _| {
            for n in 0..40 {
                s.keep_session_text(&format!("s{n}"), "text".into());
            }
            s.keep_session_text("s39", String::new());
        })
    });
    show(&l, &["s0"], cx);
    assert_eq!(restored(&l, "s0", cx).0.as_deref(), Some(""), "the oldest entry was let go");
    show(&l, &["s20", "s39"], cx);
    assert_eq!(restored(&l, "s39", cx).0.as_deref(), Some(""));
    assert_eq!(restored(&l, "s20", cx).0.as_deref(), Some("text"));
}
