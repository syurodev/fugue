//! The preferences store's events and its refusals. Run on the GPUI test context.

use std::cell::RefCell;
use std::rc::Rc;

use fugue_hostlink::{
    Command, PreferenceChange, Preferences, PreferencesCommand, PreferencesUpdate, RpcFailure, ThemeMode, PREFERENCES_CONFLICT,
};
use gpui::{AppContext as _, TestAppContext};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::preferences::{PreferencesEvent, PreferencesStore};

type Sent = UnboundedReceiver<Command>;

/// A store whose commands wait in the receiver, or, with no host, go nowhere.
fn watch(host: bool, cx: &mut TestAppContext) -> (gpui::Entity<PreferencesStore>, Rc<RefCell<Vec<PreferencesEvent>>>, Option<Sent>) {
    let (handle, sent) = if host {
        let (handle, sent) = fugue_hostlink::Handle::watched();
        (Some(handle), Some(sent))
    } else {
        (None, None)
    };
    let store = cx.new(|_| PreferencesStore::new(handle));
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    cx.update(|cx| cx.subscribe(&store, move |_, event: &PreferencesEvent, _| seen.borrow_mut().push(*event)).detach());
    (store, events, sent)
}

fn loaded(seq: u64, json: &str) -> PreferencesUpdate {
    PreferencesUpdate::Loaded { seq, result: Ok(Preferences::decode(4, json.as_bytes())) }
}

fn apply(store: &gpui::Entity<PreferencesStore>, update: PreferencesUpdate, cx: &mut TestAppContext) {
    cx.update(|cx| store.update(cx, |s, cx| s.apply(update, cx)));
}

fn set(store: &gpui::Entity<PreferencesStore>, mode: ThemeMode, cx: &mut TestAppContext) -> bool {
    cx.update(|cx| store.update(cx, |s, cx| s.set_theme(mode, cx)))
}

#[gpui::test]
fn a_write_that_cannot_leave_the_app_fails_and_frees_the_slot(cx: &mut TestAppContext) {
    let (store, _, _) = watch(false, cx);
    apply(&store, loaded(1, r#"{"theme_mode":"light"}"#), cx);
    assert!(!set(&store, ThemeMode::Dark, cx));
    cx.update(|cx| {
        let state = store.read(cx).state();
        assert!(state.failure.is_some() && state.can_write() && state.theme_mode() == Some(ThemeMode::Light));
    });
}

#[gpui::test]
fn a_write_that_left_the_app_waits_for_its_answer_and_reports_it(cx: &mut TestAppContext) {
    let (store, events, sent) = watch(true, cx);
    let mut sent = sent.unwrap();
    apply(&store, loaded(1, r#"{"theme_mode":"light"}"#), cx);
    assert!(set(&store, ThemeMode::Dark, cx));
    // The write names the revision of the document the choice was made on.
    assert!(matches!(
        sent.try_recv(),
        Ok(Command::Preferences(PreferencesCommand::Set { base, change: PreferenceChange::Theme(ThemeMode::Dark), .. })) if base.revision == 4
    ));
    assert!(!set(&store, ThemeMode::System, cx), "one write at a time");
    apply(&store, PreferencesUpdate::Saved { result: Ok(5) }, cx);
    assert_eq!(events.borrow().as_slice(), [PreferencesEvent::Settled { ok: true }]);
    assert!(matches!(sent.try_recv(), Ok(Command::Preferences(PreferencesCommand::Load))), "the stored document is read back");
    cx.update(|cx| assert_eq!(store.read(cx).state().theme_mode(), Some(ThemeMode::Dark)));
}

#[gpui::test]
fn a_conflict_is_reported_as_a_refusal_and_keeps_the_stored_choice(cx: &mut TestAppContext) {
    let (store, events, sent) = watch(true, cx);
    let mut sent = sent.unwrap();
    apply(&store, loaded(1, r#"{"theme_mode":"light"}"#), cx);
    assert!(set(&store, ThemeMode::Dark, cx));
    sent.try_recv().unwrap();
    apply(&store, PreferencesUpdate::Saved { result: Err(RpcFailure { code: PREFERENCES_CONFLICT.into() }) }, cx);
    assert_eq!(events.borrow().as_slice(), [PreferencesEvent::Settled { ok: false }]);
    assert!(matches!(sent.try_recv(), Ok(Command::Preferences(PreferencesCommand::Load))), "the winning document is read, not overwritten");
    cx.update(|cx| {
        let state = store.read(cx).state();
        assert_eq!(state.theme_mode(), Some(ThemeMode::Light));
        assert!(state.failure.as_deref().is_some_and(|m| m.contains("changed somewhere else")));
    });
}

#[gpui::test]
fn a_newer_document_is_never_written(cx: &mut TestAppContext) {
    let (store, events, sent) = watch(true, cx);
    let mut sent = sent.unwrap();
    apply(&store, loaded(1, r#"{"schema_version":2,"theme_mode":"dark"}"#), cx);
    assert!(!set(&store, ThemeMode::Light, cx));
    assert!(events.borrow().is_empty() && sent.try_recv().is_err(), "nothing is sent");
    cx.update(|cx| assert!(store.read(cx).state().higher_schema()));
}

#[gpui::test]
fn a_write_in_flight_over_a_reconnect_is_freed_by_its_own_answer(cx: &mut TestAppContext) {
    let (store, events, _sent) = watch(true, cx);
    apply(&store, loaded(1, r#"{"theme_mode":"light"}"#), cx);
    assert!(set(&store, ThemeMode::Dark, cx));
    cx.update(|cx| store.update(cx, |s, cx| s.connected(cx)));
    cx.update(|cx| assert!(store.read(cx).state().is_saving(), "no second write on a document that may have moved"));
    apply(&store, PreferencesUpdate::Saved { result: Err(RpcFailure { code: "unavailable".into() }) }, cx);
    assert_eq!(events.borrow().as_slice(), [PreferencesEvent::Settled { ok: false }]);
    cx.update(|cx| assert!(store.read(cx).state().can_write()));
}

#[gpui::test]
fn the_link_coming_up_reads_the_document_without_a_view_asking(cx: &mut TestAppContext) {
    let (store, _, sent) = watch(true, cx);
    let mut sent = sent.unwrap();
    cx.update(|cx| store.update(cx, |s, cx| s.connected(cx)));
    assert!(matches!(sent.try_recv(), Ok(Command::Preferences(PreferencesCommand::Load))));
}

fn zoom(store: &gpui::Entity<PreferencesStore>, scale: f32, cx: &mut TestAppContext) {
    cx.update(|cx| store.update(cx, |s, cx| s.set_ui_scale(scale, cx)));
}

fn shown_scale(store: &gpui::Entity<PreferencesStore>, cx: &mut TestAppContext) -> Option<f32> {
    cx.update(|cx| store.read(cx).state().ui_scale())
}

#[gpui::test]
fn zooming_shows_at_once_and_the_latest_size_is_written_after_the_write_in_flight(cx: &mut TestAppContext) {
    let (store, _, sent) = watch(true, cx);
    let mut sent = sent.unwrap();
    apply(&store, loaded(1, r#"{"ui_scale":1.0}"#), cx);
    zoom(&store, 1.1, cx);
    zoom(&store, 1.25, cx);
    assert_eq!(shown_scale(&store, cx), Some(1.25));
    let first = sent.try_recv();
    assert!(matches!(first, Ok(Command::Preferences(PreferencesCommand::Set { change: PreferenceChange::UiScale(s), .. })) if s == 1.1));
    assert!(sent.try_recv().is_err(), "one write at a time");
    apply(&store, PreferencesUpdate::Saved { result: Ok(5) }, cx);
    let second = sent.try_recv();
    assert!(matches!(second, Ok(Command::Preferences(PreferencesCommand::Set { base, change: PreferenceChange::UiScale(s), .. }))
        if s == 1.25 && base.revision == 5 && base.ui_scale == 1.1));
    assert_eq!(shown_scale(&store, cx), Some(1.25));
}

#[gpui::test]
fn a_size_chosen_before_the_first_read_is_written_when_it_arrives(cx: &mut TestAppContext) {
    let (store, _, sent) = watch(true, cx);
    let mut sent = sent.unwrap();
    assert_eq!(shown_scale(&store, cx), None);
    zoom(&store, 1.5, cx);
    assert!(sent.try_recv().is_err());
    apply(&store, loaded(1, r#"{"ui_scale":0.9}"#), cx);
    assert_eq!(shown_scale(&store, cx), Some(1.5));
    assert!(matches!(sent.try_recv(), Ok(Command::Preferences(PreferencesCommand::Set { .. }))));
}

#[gpui::test]
fn a_read_only_or_hostless_document_still_zooms_and_is_not_written(cx: &mut TestAppContext) {
    let (store, _, sent) = watch(true, cx);
    let mut sent = sent.unwrap();
    apply(&store, loaded(1, r#"{"schema_version":2,"ui_scale":2.0}"#), cx);
    assert_eq!(shown_scale(&store, cx), None, "a newer document is not believed");
    zoom(&store, 1.5, cx);
    assert!(shown_scale(&store, cx) == Some(1.5) && sent.try_recv().is_err());
    let (demo, _, _) = watch(false, cx);
    zoom(&demo, 0.8, cx);
    assert_eq!(shown_scale(&demo, cx), Some(0.8));
    cx.update(|cx| assert!(demo.read(cx).state().failure.is_none()));
}
