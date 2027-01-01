//! Which workspace the Database slot is for, driven on the real frame (FUG-530).

use std::time::Instant;

use fugue_store::{SessionStore, Split};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use gpui_component::Root;

use super::*;
use crate::frame::FrameInit;
use crate::{grid_keys, sample_data};

fn demo(cx: &mut TestAppContext) -> (Entity<AppFrame>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        grid_keys::install(cx);
        fugue_module_session::install_composer(cx);
    });
    let mut frame = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let store = cx.new(|cx| SessionStore::demo(sample_data::workspaces(), sample_data::ACTIVE_SESSION_ID, cx));
        let init = FrameInit { launched: Instant::now(), store, starter: None, window_id: "main", demo: true };
        let built = cx.new(|cx| AppFrame::new(init, window, cx));
        frame = Some(built.clone());
        Root::new(built, window, cx)
    });
    cx.run_until_parked();
    (frame.unwrap(), cx)
}

/// The active slot shows this session, as after a click on it in the sidebar.
fn show(frame: &Entity<AppFrame>, session: &str, cx: &mut VisualTestContext) {
    frame.update(cx, |frame, cx| {
        let slot = frame.grid.active();
        assert!(frame.grid.set_session(slot, session));
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
}

fn press_database(cx: &mut VisualTestContext) {
    let at = cx.debug_bounds("rail-database").unwrap().center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}

fn workspace(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> String {
    frame.read_with(cx, |frame, cx| frame.database.read(cx).workspace_id().to_owned())
}

#[gpui::test]
fn the_slot_keeps_the_workspace_it_was_opened_from(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    // Not the first workspace, which is what is in view once no session is lit.
    show(&frame, "sess-claude-host", cx);
    press_database(cx);
    assert_eq!(workspace(&frame, cx), "ws-hostd");
    // Pressed again from inside the slot: no session to come from.
    press_database(cx);
    assert_eq!(workspace(&frame, cx), "ws-hostd");
}

#[gpui::test]
fn a_press_from_an_empty_slot_takes_the_session_focused_last(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    show(&frame, "sess-gemini-tokens", cx);
    frame.update(cx, |frame, cx| {
        let empty = frame.grid.split(frame.grid.active(), Split::Right).unwrap();
        assert!(frame.grid.focus(empty));
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
    press_database(cx);
    assert_eq!(workspace(&frame, cx), "ws-desktop");
}
