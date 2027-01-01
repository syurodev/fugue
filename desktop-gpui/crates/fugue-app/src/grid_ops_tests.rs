use std::time::Instant;

use fugue_store::{GridModel, Preset, SessionStore, SlotKind, Split};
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
    // The test platform opens a window behind, where nothing moves.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    let frame = frame.unwrap();
    cx.run_until_parked();
    let writing = frame.update(cx, |frame, cx| {
        let writing = frame.grid.active();
        assert!(frame.grid.set_session(writing, sample_data::ACTIVE_SESSION_ID));
        frame.grid_changed(cx);
        writing
    });
    cx.run_until_parked();
    frame.update_in(cx, |frame, window, cx| frame.focus_active_slot(window, cx));
    cx.run_until_parked();
    let composer = frame.read_with(cx, |frame, cx| frame.slot_composer(writing).unwrap().read(cx).input_focus(cx));
    assert!(cx.update(|window, _| composer.is_focused(window)), "the caret is not in the composer");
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

/// What closing the slot with the caret leaves behind: the maximize key still reaches the frame, from the active slot.
fn assert_the_keys_reach_the_active_slot(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) {
    let active = frame.read_with(cx, |frame, _| frame.grid.active());
    cx.simulate_keystrokes(shortcuts::MAXIMIZE.keys);
    assert_eq!(maximized(frame, cx), Some(active), "the grid key reached nothing");
    assert!(holds_focus(frame, active, cx), "the focus is not in the active slot");
}

/// The frame of `split_beside_the_caret` with a third slot, so a close leaves two to maximize between.
fn three_slots(cx: &mut TestAppContext) -> (Entity<AppFrame>, SlotId, &mut VisualTestContext) {
    let (frame, writing, cx) = split_beside_the_caret(cx);
    let active = frame.read_with(cx, |frame, _| frame.grid.active());
    frame.update(cx, |frame, cx| frame.split_slot(active, Split::Down, cx));
    cx.run_until_parked();
    assert!(holds_focus(&frame, writing, cx), "the split moved the caret");
    (frame, writing, cx)
}

#[gpui::test]
fn closing_the_slot_with_the_caret_moves_it_to_the_active_one(cx: &mut TestAppContext) {
    let (frame, writing, cx) = three_slots(cx);
    frame.update(cx, |frame, cx| frame.close_slot(writing, cx));
    cx.run_until_parked();
    assert_the_keys_reach_the_active_slot(&frame, cx);
}

#[gpui::test]
fn a_close_with_the_pointer_moves_the_caret_while_the_slot_folds(cx: &mut TestAppContext) {
    let (frame, writing, cx) = three_slots(cx);
    let closed = frame.read_with(cx, |frame, cx| frame.slot_composer(writing).unwrap().read(cx).input_focus(cx));
    frame.update_in(cx, |frame, window, cx| {
        frame.travel(true, writing, window, cx, |frame, cx| frame.close_slot(writing, cx));
        assert!(frame.slot_motion.is_some(), "the slots do not move");
    });
    cx.run_until_parked();
    assert!(frame.read_with(cx, |frame, _| frame.slot_motion.is_some()), "the slot is not folding any more");
    // The folding slot still draws its composer, which must not take the keyboard back. Only an active window tells a
    // slot that focus came into it.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    cx.update(|window, cx| closed.focus(window, cx));
    cx.run_until_parked();
    assert!(!cx.update(|window, _| closed.is_focused(window)));
    assert_the_keys_reach_the_active_slot(&frame, cx);
}

#[gpui::test]
fn the_palette_close_moves_the_caret_too(cx: &mut TestAppContext) {
    let (frame, _, cx) = three_slots(cx);
    // The palette closes the active slot, so the caret goes into that one first.
    frame.update(cx, |frame, cx| frame.focus_nth(2, cx));
    cx.run_until_parked();
    let writing = frame.read_with(cx, |frame, _| frame.grid.active());
    assert!(holds_focus(&frame, writing, cx));
    frame.update_in(cx, |frame, window, cx| frame.open_palette(crate::palette_list::Mode::Commands, window, cx));
    cx.run_until_parked();
    cx.simulate_input("close slot");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(frame.read_with(cx, |frame, _| frame.grid.slot(writing).is_none()), "the palette did not close the slot");
    assert_the_keys_reach_the_active_slot(&frame, cx);
}

#[gpui::test]
fn a_preset_that_drops_the_slot_with_the_caret_moves_it(cx: &mut TestAppContext) {
    let (frame, writing, cx) = split_beside_the_caret(cx);
    // A preset keeps the active slot when it shows a module, so the one with the caret is cut.
    frame.update(cx, |frame, cx| {
        frame.grid.open_kind(frame.grid.active(), SlotKind::Inbox);
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
    assert!(holds_focus(&frame, writing, cx), "opening a module moved the caret");
    frame.update(cx, |frame, cx| frame.apply_preset(Preset::OneUp, cx));
    cx.run_until_parked();
    assert!(frame.read_with(cx, |frame, _| frame.grid.slot(writing).is_none()));
    let active = frame.read_with(cx, |frame, _| frame.grid.active());
    cx.simulate_keystrokes(focus_first_slot());
    assert!(holds_focus(&frame, active, cx));
}

#[gpui::test]
fn closing_the_only_slot_keeps_the_keys_working(cx: &mut TestAppContext) {
    let (frame, writing, cx) = split_beside_the_caret(cx);
    let other = frame.read_with(cx, |frame, _| frame.grid.active());
    frame.update(cx, |frame, cx| frame.close_slot(other, cx));
    cx.run_until_parked();
    assert!(holds_focus(&frame, writing, cx));
    frame.update(cx, |frame, cx| frame.close_slot(writing, cx));
    cx.run_until_parked();
    assert!(holds_focus(&frame, writing, cx), "the focus left the empty slot");
}

#[gpui::test]
fn a_session_the_host_drops_leaves_the_focus_in_its_slot(cx: &mut TestAppContext) {
    let (frame, writing, cx) = split_beside_the_caret(cx);
    frame.update(cx, |frame, cx| frame.focus_nth(0, cx));
    cx.run_until_parked();
    frame.update(cx, |frame, cx| frame.sessions_gone(&[sample_data::ACTIVE_SESSION_ID.to_owned()], cx));
    cx.run_until_parked();
    assert!(holds_focus(&frame, writing, cx));
}

#[gpui::test]
fn a_field_outside_the_slots_keeps_the_focus_through_a_close(cx: &mut TestAppContext) {
    let (frame, writing, cx) = three_slots(cx);
    let filter = frame.read_with(cx, |frame, cx| frame.filter.read(cx).focus_handle(cx));
    cx.update(|window, cx| filter.focus(window, cx));
    cx.run_until_parked();
    frame.update(cx, |frame, cx| frame.close_slot(writing, cx));
    cx.run_until_parked();
    assert!(cx.update(|window, _| filter.is_focused(window)));
}

#[gpui::test]
fn a_dialog_that_is_up_keeps_the_keyboard(cx: &mut TestAppContext) {
    let (frame, _, cx) = split_beside_the_caret(cx);
    frame.update_in(cx, |frame, window, cx| frame.open_palette(crate::palette_list::Mode::Commands, window, cx));
    cx.run_until_parked();
    cx.update(|window, cx| window.blur(cx));
    cx.run_until_parked();
    let slots: Vec<SlotId> = frame.read_with(cx, |frame, _| frame.grid.slots().iter().map(|slot| slot.id).collect());
    assert!(slots.into_iter().all(|id| !holds_focus(&frame, id, cx)), "a slot took the keyboard from the dialog");
    assert!(cx.update(|window, cx| window.has_active_dialog(cx) && window.focused(cx).is_some()));
    cx.simulate_keystrokes("escape");
}

fn focus_first_slot() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd-1"
    } else {
        "ctrl-1"
    }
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

/// Presses the element marked `selector` with the pointer.
fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let at = cx.debug_bounds(selector).unwrap().center();
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
}

/// The frame of `split_beside_the_caret` in an active window, with the caret in the sidebar's filter and text in it.
fn typing_in_the_filter(cx: &mut TestAppContext) -> (Entity<AppFrame>, gpui::FocusHandle, &mut VisualTestContext) {
    let (frame, _, cx) = split_beside_the_caret(cx);
    // Only an active window tells the sidebar that focus came into it.
    cx.update(|window, _| window.activate_window());
    let filter = frame.read_with(cx, |frame, cx| frame.filter.read(cx).focus_handle(cx));
    cx.update(|window, cx| filter.focus(window, cx));
    cx.run_until_parked();
    cx.simulate_input("fug");
    cx.run_until_parked();
    (frame, filter, cx)
}

fn sidebar(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> (bool, bool) {
    frame.read_with(cx, |frame, _| (frame.sidebar_open, frame.slot_motion.is_some()))
}

#[gpui::test]
fn a_press_slides_the_sidebar_away_and_the_caret_leaves_its_filter_for_good(cx: &mut TestAppContext) {
    for button in ["sidebar-toggle", "rail-sessions"] {
        let (frame, filter, cx) = typing_in_the_filter(cx);
        // The rail hides the sidebar only while the Session is the active module, which the new slot takes on here.
        frame.update(cx, |frame, cx| frame.open_kind(SlotKind::Session, cx));
        cx.update(|window, cx| filter.focus(window, cx));
        cx.run_until_parked();
        click(button, cx);
        assert_eq!(sidebar(&frame, cx), (false, true), "{button}");
        assert!(!cx.update(|window, _| filter.is_focused(window)), "{button}: the leaving sidebar kept the caret");
        let active = frame.read_with(cx, |frame, _| frame.grid.active());
        assert!(holds_focus(&frame, active, cx), "{button}: the caret did not go to the active slot");
        cx.update(|window, cx| filter.focus(window, cx));
        cx.run_until_parked();
        assert!(!cx.update(|window, _| filter.is_focused(window)), "{button}: the leaving sidebar took the caret back");
    }
}

#[gpui::test]
fn a_second_press_turns_the_sidebar_round_and_keeps_its_filter(cx: &mut TestAppContext) {
    let (frame, _, cx) = typing_in_the_filter(cx);
    click("sidebar-toggle", cx);
    let drawn = frame.read_with(cx, |frame, _| frame.slot_motion.as_ref().unwrap().side_drawn);
    click("sidebar-toggle", cx);
    assert_eq!(sidebar(&frame, cx), (true, true));
    frame.read_with(cx, |frame, cx| {
        let back = frame.slot_motion.as_ref().unwrap();
        assert_eq!(back.side(0.0, 0.0), drawn, "it did not go on from where it was drawn");
        assert_eq!(frame.filter.read(cx).value(), "fug");
    });
}

#[gpui::test]
fn the_sidebar_is_instant_from_the_keyboard_and_the_palette(cx: &mut TestAppContext) {
    let (frame, _, cx) = typing_in_the_filter(cx);
    click("sidebar-toggle", cx);
    let command = palette_commands::COMMANDS.iter().find(|c| c.id == "toggle-sidebar").unwrap();
    // Over a movement on its way, too: the command ends it.
    frame.update(cx, |frame, cx| (command.run)(frame, cx));
    cx.run_until_parked();
    assert_eq!(sidebar(&frame, cx), (true, false), "the palette");
    cx.simulate_keystrokes("right");
    frame.update_in(cx, |frame, window, cx| frame.travel_press(window, cx, |frame, cx| frame.toggle_sidebar(cx)));
    cx.run_until_parked();
    assert_eq!(sidebar(&frame, cx), (false, false), "a button worked with the keyboard");
}

#[gpui::test]
fn under_reduced_motion_the_sidebar_does_not_travel(cx: &mut TestAppContext) {
    let (frame, filter, cx) = typing_in_the_filter(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    click("sidebar-toggle", cx);
    assert_eq!(sidebar(&frame, cx), (false, false));
    assert!(!cx.update(|window, _| filter.is_focused(window)));
    let active = frame.read_with(cx, |frame, _| frame.grid.active());
    assert!(holds_focus(&frame, active, cx));
}

#[gpui::test]
fn the_movement_ends_where_the_layout_at_rest_stands(cx: &mut TestAppContext) {
    let (frame, _, cx) = split_beside_the_caret(cx);
    for open in [false, true] {
        click("sidebar-toggle", cx);
        let aimed = frame.update_in(cx, |frame, window, _| {
            assert_eq!(frame.sidebar_open, open);
            let aimed = frame.stand(window);
            // Ended here, as arriving does, so that the flex layout is what gets measured next.
            frame.slot_motion = None;
            aimed
        });
        frame.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        frame.read_with(cx, |frame, _| {
            let (area, grid) = (frame.area_bounds.get(), frame.grid_bounds.get());
            assert_eq!(f32::from(grid.origin.x - area.origin.x), aimed.left, "open: {open}");
            assert_eq!(f32::from(grid.size.width + grid.origin.x - area.origin.x), f32::from(area.size.width), "open: {open}");
        });
    }
}
