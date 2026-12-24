//! Text held back from a session's input while its first send is on the way (FUG-611): what is stored, kept and cleared.

use gpui::{AppContext, TestAppContext};

use super::retiring::{late_hand_off, restored, sends, written};
use super::{apply, linked, show, shown_composers, Linked, WINDOW};
use crate::composer::{ComposerEvent, ComposerStore};
use crate::composer_library::ComposerLibrary;
use crate::composer_tests::failure;
use crate::layout::MAIN_WINDOW_ID;
use crate::store::SessionStartedByDraft;
use crate::window_state::WindowState;

/// A pane for `n` that has its hand-off, its input empty and the first send on the way.
fn held(cx: &mut TestAppContext) -> Linked {
    let mut l = linked(cx);
    show(&l, &["n"], cx);
    shown_composers(&l, &["n"], cx);
    cx.update(|cx| l.store.update(cx, |s, cx| s.panes.hand_off(late_hand_off("n"), cx)));
    assert_eq!(sends(&mut l), 1);
    l
}

fn typed(l: &Linked, text: &str, cx: &mut TestAppContext) {
    cx.update(|cx| {
        let pane = l.store.read(cx).pane("n").cloned().unwrap_or_else(|| panic!("a pane"));
        pane.composer.update(cx, |c: &mut ComposerStore, cx| c.typed("n", text, cx));
    });
}

fn stored(cx: &mut TestAppContext) -> String {
    cx.update(|cx| ComposerLibrary::global(cx).read(cx).draft("n").unwrap_or_default().to_owned())
}

#[gpui::test]
fn an_empty_input_report_keeps_the_stored_copy_until_the_host_answers(cx: &mut TestAppContext) {
    let l = held(cx);
    typed(&l, "", cx);
    assert_eq!(stored(cx), "first");
    apply(&l, written("n", Ok(())), cx);
    assert_eq!(stored(cx), "");
}

#[gpui::test]
fn the_same_text_typed_again_survives_the_held_sends_success(cx: &mut TestAppContext) {
    let l = held(cx);
    typed(&l, "first", cx);
    let cleared = std::rc::Rc::new(std::cell::Cell::new(false));
    let seen = cleared.clone();
    cx.update(|cx| {
        let composer = l.store.read(cx).pane("n").map(|pane| pane.composer.clone()).unwrap_or_else(|| panic!("a pane"));
        cx.subscribe(&composer, move |_, event: &ComposerEvent, _| {
            seen.set(seen.get() || matches!(event, ComposerEvent::Clear { .. }));
        })
        .detach();
    });
    apply(&l, written("n", Ok(())), cx);
    assert!(!cleared.get());
    assert_eq!(stored(cx), "first");
}

#[gpui::test]
fn the_same_text_typed_again_in_a_dropped_pane_stays_kept(cx: &mut TestAppContext) {
    let l = held(cx);
    show(&l, &["b"], cx);
    cx.update(|cx| l.store.update(cx, |s, _| s.keep_session_text("n", "first".into())));
    show(&l, &["n"], cx);
    apply(&l, written("n", Ok(())), cx);
    assert_eq!(restored(&l, "n", cx).0.as_deref(), Some("first"));
}

#[gpui::test]
fn kept_text_is_not_taken_for_the_text_of_an_empty_hand_off(cx: &mut TestAppContext) {
    let l = linked(cx);
    let mut handoff = late_hand_off("n");
    handoff.text = String::new();
    cx.update(|cx| l.store.update(cx, |s, cx| s.panes.hand_off(handoff, cx)));
    cx.update(|cx| l.store.update(cx, |s, _| s.keep_session_text("n", "more".into())));
    show(&l, &["n"], cx);
    let sent = cx.update(|cx| {
        let pane = l.store.read(cx).pane("n").cloned().unwrap_or_else(|| panic!("a pane"));
        pane.composer.read(cx).state().sent_text("n").map(str::to_owned)
    });
    assert_ne!(sent.as_deref(), Some("more"));
    assert_eq!(restored(&l, "n", cx).0.as_deref(), Some("more"));
}

/// The app opens a started session at once or not at all (the grid is full): opened later, its pane does not send the
/// first prompt again by itself.
#[gpui::test]
fn a_first_send_not_placed_at_once_is_not_repeated_when_the_session_opens_later(cx: &mut TestAppContext) {
    for placed in [true, false] {
        let mut l = linked(cx);
        let window = cx.update(|cx| cx.new(|cx| WindowState::new(MAIN_WINDOW_ID, l.store.clone(), cx)));
        if placed {
            let store = l.store.clone();
            cx.update(|cx| {
                cx.subscribe(&window, move |_, _: &SessionStartedByDraft, cx| {
                    store.update(cx, |s, cx| s.show_sessions(WINDOW, &["n".to_owned()], cx)).ok();
                })
                .detach();
            });
        }
        cx.update(|cx| {
            let draft = window.read(cx).draft_composer().clone();
            draft.update(cx, |_, cx| {
                cx.emit(ComposerEvent::Handoff(Box::new(late_hand_off("n"))));
                cx.emit(ComposerEvent::Open("n".into()));
            });
        });
        assert_eq!(sends(&mut l), usize::from(placed), "placed {placed}");
        show(&l, &["n"], cx);
        assert_eq!(sends(&mut l), 0, "placed {placed}");
    }
}

/// The send fails while no pane shows the session: the sent text and what was typed since both come back.
#[gpui::test]
fn text_held_back_from_a_dropped_pane_survives_a_failure_that_arrives_unshown(cx: &mut TestAppContext) {
    let l = held(cx);
    show(&l, &["b"], cx);
    cx.update(|cx| l.store.update(cx, |s, _| s.keep_session_text("n", "second".into())));
    apply(&l, written("n", Err(failure("unavailable"))), cx);
    show(&l, &["n"], cx);
    assert_eq!(restored(&l, "n", cx).0.as_deref(), Some("second\nfirst"));
}
