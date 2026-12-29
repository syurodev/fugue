//! A pane dropped while a write is in flight, the bounds on what is kept, and a draft that opened its session.

use std::cell::RefCell;
use std::rc::Rc;

use fugue_hostlink::{Command, ComposerCommand, ComposerUpdate, LinkState, RowsCommand, Update, Write};
use gpui::TestAppContext;

use super::{apply, linked, pane_ids, show, shown_composers, Linked};
use crate::composer::ComposerEvent;
use crate::composer_library::ComposerLibrary;
use crate::composer_model::Handoff;
use crate::composer_tests::{failure, host_in};

/// Shows the composer of `id`, answers its read as ready, sends `text` and returns the command id of the send.
pub(super) fn send_in(l: &mut Linked, id: &str, text: &str, cx: &mut TestAppContext) -> String {
    shown_composers(l, &[id], cx);
    let ready = ComposerUpdate::State { seq: 1, session_id: id.into(), result: Ok(Box::new(host_in("ready", ""))) };
    apply(l, Update::Composer(ready), cx);
    while l.sent.try_recv().is_ok() {}
    let sent = cx.update(|cx| {
        let pane = l.store.read(cx).pane(id).cloned().unwrap_or_else(|| panic!("a pane"));
        pane.composer.update(cx, |c, cx| c.submit(text, cx))
    });
    assert!(sent.is_some());
    let mut command_id = String::new();
    while let Ok(command) = l.sent.try_recv() {
        if let Command::Composer(ComposerCommand::Send { command_id: sent, .. }) = command {
            command_id = sent;
        }
    }
    command_id
}

pub(super) fn restored(l: &Linked, id: &str, cx: &mut TestAppContext) -> (Option<String>, Option<String>) {
    cx.update(|cx| {
        let pane = l.store.read(cx).pane(id).cloned().unwrap_or_else(|| panic!("a pane"));
        let text = pane.composer.update(cx, |c, cx| c.sync(None, "", cx));
        (text, pane.composer.read(cx).state().error().map(str::to_owned))
    })
}

pub(super) fn written(id: &str, result: Result<(), fugue_hostlink::RpcFailure>) -> Update {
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
    let handoff = Handoff {
        session_id: "n".into(),
        text: "again".into(),
        error: None,
        said: None,
        retry: None,
        files: Default::default(),
        delivery: None,
    };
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

/// Shows the composer of `id` for a running turn and starts a stop; returns once the stop is in flight.
fn stop_in(l: &mut Linked, id: &str, cx: &mut TestAppContext) {
    shown_composers(l, &[id], cx);
    let running = ComposerUpdate::State { seq: 1, session_id: id.into(), result: Ok(Box::new(host_in("running", ""))) };
    apply(l, Update::Composer(running), cx);
    cx.update(|cx| {
        let pane = l.store.read(cx).pane(id).cloned().unwrap_or_else(|| panic!("a pane"));
        pane.composer.update(cx, |c, cx| c.interrupt(cx));
    });
}

fn interrupted(id: &str, result: Result<(), fugue_hostlink::RpcFailure>) -> Update {
    Update::Composer(ComposerUpdate::Written { op: Write::Interrupt, session_id: id.into(), result })
}

#[gpui::test]
fn a_stop_accepted_after_the_drop_keeps_the_half_message_typed(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["a"], cx);
    stop_in(&mut l, "a", cx);
    show(&l, &["b"], cx);
    cx.update(|cx| l.store.update(cx, |s, _| s.keep_session_text("a", "half".into())));
    apply(&l, interrupted("a", Ok(())), cx);
    show(&l, &["a"], cx);
    assert_eq!(restored(&l, "a", cx), (Some("half".to_owned()), None));
}

#[gpui::test]
fn a_failed_stop_after_the_drop_shows_its_failure_and_keeps_the_text(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["a"], cx);
    stop_in(&mut l, "a", cx);
    show(&l, &["b"], cx);
    cx.update(|cx| l.store.update(cx, |s, _| s.keep_session_text("a", "half".into())));
    apply(&l, interrupted("a", Err(failure("unavailable"))), cx);
    show(&l, &["a"], cx);
    assert_eq!(restored(&l, "a", cx), (Some("half".to_owned()), Some("unavailable".to_owned())));
}

#[gpui::test]
fn text_typed_after_the_sent_message_survives_its_acceptance(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["a"], cx);
    send_in(&mut l, "a", "hi", cx);
    show(&l, &["b"], cx);
    cx.update(|cx| l.store.update(cx, |s, _| s.keep_session_text("a", "hi and more".into())));
    apply(&l, written("a", Ok(())), cx);
    show(&l, &["a"], cx);
    assert_eq!(restored(&l, "a", cx).0.as_deref(), Some("hi and more"));
}

#[gpui::test]
fn a_reconnect_during_a_retiring_send_keeps_the_text_and_the_retry(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["a"], cx);
    let first = send_in(&mut l, "a", "hi", cx);
    show(&l, &["b"], cx);
    cx.update(|cx| l.store.update(cx, |s, _| s.keep_session_text("a", "hi".into())));
    apply(&l, Update::Link(LinkState::Connected { host_version: "1".into() }), cx);
    show(&l, &["a"], cx);
    assert_eq!(restored(&l, "a", cx).0.as_deref(), Some("hi"));
    assert_eq!(send_in(&mut l, "a", "hi", cx), first);
}

#[gpui::test]
fn a_retiring_composer_the_host_never_answers_is_let_go_past_a_bound(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    for n in 0..14 {
        let id = format!("w{n}");
        show(&l, &[&id], cx);
        send_in(&mut l, &id, "hi", cx);
    }
    show(&l, &["z"], cx);
    let retiring = cx.update(|cx| l.store.update(cx, |s, _| s.panes.retiring_len()));
    assert!(retiring <= 12, "{retiring}");
}

#[gpui::test]
fn a_draft_that_opens_its_session_tells_the_app_which_one(cx: &mut TestAppContext) {
    let l = linked(cx);
    let window = gpui::AppContext::new(cx, |cx| crate::window_state::WindowState::new(crate::layout::MAIN_WINDOW_ID, l.store.clone(), cx));
    let told = std::rc::Rc::new(std::cell::RefCell::new(None));
    let seen = told.clone();
    cx.update(|cx| {
        cx.subscribe(&window, move |_, event: &crate::store::SessionStartedByDraft, _| *seen.borrow_mut() = Some(event.session_id.clone()))
            .detach()
    });
    cx.update(|cx| {
        let draft = window.read(cx).draft_composer().clone();
        draft.update(cx, |_, cx| cx.emit(ComposerEvent::Open("n".into())));
    });
    assert_eq!(told.borrow().as_deref(), Some("n"));
    // The app, not the store, decides which slot shows the session and then tells the store the set.
    assert_eq!(pane_ids(&l, cx), Vec::<String>::new());
    assert_eq!(cx.update(|cx| window.read(cx).draft().map(str::to_owned)), None);
}

#[gpui::test]
fn the_hand_off_bound_lets_go_of_entries_without_text_before_one_with_text_and_a_retry(cx: &mut TestAppContext) {
    let l = linked(cx);
    let held = |id: &str, text: &str, retry: bool| Handoff {
        session_id: id.into(),
        text: text.into(),
        error: Some((id.into(), "unavailable".into())),
        said: None,
        files: Default::default(),
        retry: retry.then(|| crate::composer_effect::Retry {
            files: Vec::new(),
            key: id.into(),
            op: crate::composer_model::Op::Send,
            text: text.into(),
            command_id: "c".into(),
            send_id: String::new(),
            send_now: None,
        }),
        delivery: None,
    };
    cx.update(|cx| {
        l.store.update(cx, |s, cx| {
            s.panes.hand_off(held("keep", "typed", true), cx);
            for n in 0..40 {
                s.panes.hand_off(held(&format!("e{n}"), "", false), cx);
            }
        })
    });
    show(&l, &["keep"], cx);
    assert_eq!(restored(&l, "keep", cx), (Some("typed".to_owned()), Some("unavailable".to_owned())));
}

/// The writes of sessions sent to the link since the last call.
pub(super) fn sends(l: &mut Linked) -> usize {
    std::iter::from_fn(|| l.sent.try_recv().ok()).filter(|c| matches!(c, Command::Composer(ComposerCommand::Send { .. }))).count()
}

#[gpui::test]
fn a_late_send_of_a_pane_that_was_dropped_is_still_repeated(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["a", "b"], cx);
    shown_composers(&l, &["a", "b"], cx);
    apply(&l, Update::Composer(ComposerUpdate::State { seq: 1, session_id: "a".into(), result: Ok(Box::new(host_in("ready", ""))) }), cx);
    let pane = cx.update(|cx| l.store.read(cx).pane("a").cloned().unwrap_or_else(|| panic!("a pane")));
    assert!(cx.update(|cx| pane.composer.update(cx, |c, cx| c.submit("hello", cx))).is_some());
    assert_eq!(sends(&mut l), 1);
    show(&l, &["b"], cx);
    apply(&l, written("a", Err(failure("deadline_exceeded"))), cx);
    assert_eq!(sends(&mut l), 1, "the pane the user left repeats");
}

/// What a draft hands on for `id` when its first send is still being delivered.
pub(super) fn late_hand_off(id: &str) -> Handoff {
    let mut draft = crate::composer_tests::open_draft(false);
    let command = draft.submit("first", "st1").unwrap_or_else(|| panic!("a start"));
    draft.remember(&command);
    let late = crate::composer_tests::started(id, "st1", Err(failure("deadline_exceeded")));
    draft.on_started("draft:w1", Ok(late)).handoff.unwrap_or_else(|| panic!("a hand-off"))
}

#[gpui::test]
fn a_composer_that_takes_a_late_first_send_posts_it_at_once(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["n"], cx);
    while l.sent.try_recv().is_ok() {}
    cx.update(|cx| l.store.update(cx, |s, cx| s.panes.hand_off(late_hand_off("n"), cx)));
    assert_eq!(sends(&mut l), 1);
}

#[gpui::test]
fn a_first_send_handed_on_to_a_pane_that_was_not_made_at_once_is_dropped(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    cx.update(|cx| l.store.update(cx, |s, cx| s.panes.hand_off(late_hand_off("n"), cx)));
    show(&l, &["a"], cx);
    show(&l, &["n"], cx);
    assert_eq!(sends(&mut l), 0);
    let waiting = cx.update(|cx| l.store.read(cx).pane("n").is_some_and(|p| p.composer.read(cx).writing()));
    assert!(!waiting);
}

#[gpui::test]
fn a_draft_closed_before_its_start_answered_still_repeats_it(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    let window = gpui::AppContext::new(cx, |cx| crate::window_state::WindowState::new(crate::layout::MAIN_WINDOW_ID, l.store.clone(), cx));
    let draft = cx.update(|cx| window.read(cx).draft_composer().clone());
    cx.update(|cx| {
        draft.update(cx, |c, cx| {
            c.want(crate::composer_model::Target::Draft("w1".into()), cx);
            c.sync(None, "", cx);
            let ready = crate::composer_tests::draft(false);
            c.apply(
                ComposerUpdate::Draft { seq: 1, workspace_id: "w1".into(), session_id: None, result: Ok(Box::new(ready)), requester: 0 },
                cx,
            );
            assert!(c.submit("first", cx).is_some());
        });
        window.update(cx, |w, cx| w.close_draft(cx));
    });
    while l.sent.try_recv().is_ok() {}
    cx.update(|cx| {
        draft.update(cx, |c, cx| {
            let result = Err(failure("deadline_exceeded"));
            c.apply(ComposerUpdate::Started { workspace_id: "w1".into(), result, requester: 0 }, cx);
        });
    });
    let starts = std::iter::from_fn(|| l.sent.try_recv().ok()).filter(|c| matches!(c, Command::Composer(ComposerCommand::Start { .. })));
    assert_eq!(starts.count(), 1);
}

#[gpui::test]
fn text_held_back_from_a_pane_that_is_dropped_comes_back_once(cx: &mut TestAppContext) {
    for (typed, result, back) in [
        ("", Err(failure("unavailable")), Some("first")),
        ("more", Err(failure("unavailable")), Some("first")),
        ("", Ok(()), None),
        ("more", Ok(()), None),
    ] {
        let mut l = linked(cx);
        show(&l, &["n"], cx);
        shown_composers(&l, &["n"], cx);
        cx.update(|cx| l.store.update(cx, |s, cx| s.panes.hand_off(late_hand_off("n"), cx)));
        assert_eq!(sends(&mut l), 1);
        show(&l, &["b"], cx);
        cx.update(|cx| l.store.update(cx, |s, _| s.keep_session_text("n", typed.into())));
        show(&l, &["n"], cx);
        assert_eq!(restored(&l, "n", cx).0.as_deref(), Some(typed), "{typed}");
        let restores = Rc::new(RefCell::new(Vec::new()));
        let seen = restores.clone();
        cx.update(|cx| {
            let composer = l.store.read(cx).pane("n").map(|pane| pane.composer.clone()).unwrap_or_else(|| panic!("a pane"));
            cx.subscribe(&composer, move |_, event: &ComposerEvent, _| {
                if let ComposerEvent::Restore { text, .. } = event {
                    seen.borrow_mut().push(text.clone());
                }
            })
            .detach();
        });
        apply(&l, written("n", result), cx);
        assert_eq!(restores.borrow().iter().map(String::as_str).collect::<Vec<_>>(), back.into_iter().collect::<Vec<_>>(), "{typed}");
    }
}

#[gpui::test]
fn text_kept_for_a_session_is_not_thrown_away_when_its_hand_off_has_text(cx: &mut TestAppContext) {
    let l = linked(cx);
    let mut handoff = late_hand_off("n");
    handoff.retry = None;
    cx.update(|cx| l.store.update(cx, |s, cx| s.panes.hand_off(handoff, cx)));
    cx.update(|cx| l.store.update(cx, |s, _| s.keep_session_text("n", "more".into())));
    show(&l, &["n"], cx);
    assert_eq!(restored(&l, "n", cx).0.as_deref(), Some("more\nfirst"));
}

#[gpui::test]
fn a_hand_off_does_not_overwrite_the_sessions_stored_draft(cx: &mut TestAppContext) {
    let l = linked(cx);
    cx.update(|cx| ComposerLibrary::global(cx).update(cx, |library, cx| library.set_draft("n", "typed before", cx)));
    show(&l, &["n"], cx);
    shown_composers(&l, &["n"], cx);
    cx.update(|cx| l.store.update(cx, |s, cx| s.panes.hand_off(late_hand_off("n"), cx)));
    let stored = cx.update(|cx| ComposerLibrary::global(cx).read(cx).draft("n").map(str::to_owned));
    assert_eq!(stored.as_deref(), Some("typed before"));
}
