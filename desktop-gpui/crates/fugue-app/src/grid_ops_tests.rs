use std::time::Instant;

use fugue_store::{GridModel, SessionStore, Split};
use gpui::prelude::*;
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};
use gpui_component::Root;

use super::*;
use crate::frame::FrameInit;
use crate::{grid_keys, palette_commands, sample_data, shortcuts};

/// The demo's frame with the caret in the composer of its first slot, which was then split: the new slot is the active
/// one and the caret has not moved.
fn split_beside_the_caret(cx: &mut TestAppContext) -> (Entity<AppFrame>, SlotId, &mut VisualTestContext) {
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
    let frame = frame.unwrap();
    cx.run_until_parked();
    let writing = frame.update_in(cx, |frame, window, cx| {
        frame.focus_active_slot(window, cx);
        frame.grid.active()
    });
    cx.run_until_parked();
    frame.update(cx, |frame, cx| frame.split_slot(writing, Split::Right, cx));
    cx.run_until_parked();
    assert!(holds_focus(&frame, writing, cx), "the split moved the caret");
    assert_ne!(frame.read_with(cx, |frame, _| frame.grid.active()), writing);
    (frame, writing, cx)
}

fn holds_focus(frame: &Entity<AppFrame>, id: SlotId, cx: &mut VisualTestContext) -> bool {
    frame.update_in(cx, |frame, window, cx| frame.slot_holds_focus(id, window, cx))
}

fn maximized(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> Option<SlotId> {
    frame.read_with(cx, |frame, _| frame.grid.maximized())
}

#[gpui::test]
fn the_maximize_key_restores_the_grid_after_it_hid_the_caret(cx: &mut TestAppContext) {
    let (frame, _, cx) = split_beside_the_caret(cx);
    let active = frame.read_with(cx, |frame, _| frame.grid.active());
    cx.simulate_keystrokes(shortcuts::MAXIMIZE.keys);
    assert_eq!(maximized(&frame, cx), Some(active));
    assert!(holds_focus(&frame, active, cx), "the focus did not follow into the maximized slot");
    cx.simulate_keystrokes(shortcuts::MAXIMIZE.keys);
    assert_eq!(maximized(&frame, cx), None);
}

#[gpui::test]
fn the_palette_command_moves_a_hidden_caret_too(cx: &mut TestAppContext) {
    let (frame, _, cx) = split_beside_the_caret(cx);
    let command = palette_commands::COMMANDS.iter().find(|c| c.id == "toggle-maximize").unwrap();
    frame.update(cx, |frame, cx| (command.run)(frame, cx));
    cx.run_until_parked();
    let active = frame.read_with(cx, |frame, _| frame.grid.active());
    assert!(holds_focus(&frame, active, cx));
}

#[gpui::test]
fn a_maximize_with_the_pointer_moves_a_hidden_caret_too(cx: &mut TestAppContext) {
    let (frame, _, cx) = split_beside_the_caret(cx);
    let active = frame.update_in(cx, |frame, window, cx| {
        let active = frame.grid.active();
        frame.travel(true, active, window, cx, |frame, cx| frame.toggle_maximize(active, cx));
        assert!(frame.slot_motion.is_some(), "the slots do not move");
        active
    });
    cx.run_until_parked();
    assert!(holds_focus(&frame, active, cx));
}

#[gpui::test]
fn a_field_outside_the_slots_keeps_the_focus(cx: &mut TestAppContext) {
    let (frame, _, cx) = split_beside_the_caret(cx);
    let filter = frame.read_with(cx, |frame, cx| frame.filter.read(cx).focus_handle(cx));
    cx.update(|window, cx| filter.focus(window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes(shortcuts::MAXIMIZE.keys);
    assert!(maximized(&frame, cx).is_some());
    assert!(cx.update(|window, _| filter.is_focused(window)));
}

#[test]
fn only_a_slot_behind_the_maximized_one_is_hidden() {
    let mut grid = GridModel::new();
    let first = grid.active();
    let second = grid.split(first, Split::Right).unwrap();
    assert!(!hides(&grid, |_| true), "nothing is hidden while no slot is maximized");
    grid.toggle_maximize(second);
    assert!(hides(&grid, |id| id == first));
    assert!(!hides(&grid, |id| id == second), "the maximized slot is drawn");
    assert!(!hides(&grid, |_| false), "the focus is outside the slots");
}
