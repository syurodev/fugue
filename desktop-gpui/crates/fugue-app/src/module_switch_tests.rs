//! A slot that changes module, driven on the real frame (FUG-638). The fade's time is the executor's clock, and the
//! test platform draws a frame only when `frames` asks for it.

use std::time::{Duration, Instant};

use fugue_store::{SessionStore, Split};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use gpui_component::Root;

use super::*;
use crate::frame::FrameInit;
use crate::{grid_keys, sample_data};

/// The demo's frame with one Session slot and its session, and the sidebar hidden so that nothing else moves.
fn demo(cx: &mut TestAppContext) -> (Entity<AppFrame>, SlotId, &mut VisualTestContext) {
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
    let slot = frame.update(cx, |frame, cx| {
        frame.sidebar_open = false;
        cx.notify();
        frame.grid.active()
    });
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    frame.update(cx, |frame, cx| {
        assert!(frame.grid.set_session(slot, sample_data::ACTIVE_SESSION_ID));
        frame.grid_changed(cx);
    });
    // The store's notice builds the session's views.
    frame.update_in(cx, |frame, window, cx| frame.sync_session_views(window, cx));
    cx.run_until_parked();
    frame.read_with(cx, |frame, _| assert!(frame.slot_views(slot).is_some(), "no transcript to leave"));
    (frame, slot, cx)
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let at = cx.debug_bounds(selector).unwrap().center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}

fn advance(ms: u64, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

fn frames(cx: &mut VisualTestContext) -> usize {
    let asked = cx.update(|window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
    asked
}

/// What the switch of `slot` brings in and what it still draws leaving.
fn switch(frame: &Entity<AppFrame>, slot: SlotId, cx: &mut VisualTestContext) -> Option<(SlotKind, Option<SlotKind>)> {
    frame.read_with(cx, |frame, _| {
        frame.switches.get(&slot).map(|switch| (switch.shows.kind, switch.leaving.as_ref().map(crate::kept::Kept::kind)))
    })
}

fn kind(frame: &Entity<AppFrame>, slot: SlotId, cx: &mut VisualTestContext) -> SlotKind {
    frame.read_with(cx, |frame, _| frame.grid.slot(slot).unwrap().kind)
}

fn shown(frame: &Entity<AppFrame>, slot: SlotId, cx: &mut VisualTestContext) -> Option<String> {
    frame.read_with(cx, |frame, _| frame.grid.session_in(slot).map(str::to_owned))
}

fn holds_focus(frame: &Entity<AppFrame>, slot: SlotId, cx: &mut VisualTestContext) -> bool {
    frame.update_in(cx, |frame, window, cx| frame.slot_holds_focus(slot, window, cx))
}

#[gpui::test]
fn a_rail_press_switches_the_module_and_then_asks_for_no_frame(cx: &mut TestAppContext) {
    let (frame, slot, cx) = demo(cx);
    click("rail-inbox", cx);
    assert_eq!(switch(&frame, slot, cx), Some((SlotKind::Inbox, Some(SlotKind::Session))));
    assert_eq!(kind(&frame, slot, cx), SlotKind::Inbox);
    assert!(holds_focus(&frame, slot, cx), "the new module has no focus on the first frame");
    advance(120, cx);
    assert!(frames(cx) > 0, "nothing moves");
    advance(150, cx);
    frames(cx);
    assert_eq!(switch(&frame, slot, cx), None);
    assert_eq!(frames(cx), 0, "frames are asked for after the end");
}

#[gpui::test]
fn a_window_that_draws_no_frame_drops_the_picture_from_a_timer(cx: &mut TestAppContext) {
    let (frame, slot, cx) = demo(cx);
    click("rail-vault", cx);
    click("rail-accounts", cx);
    advance(250, cx);
    assert_eq!(switch(&frame, slot, cx), None);
}

#[gpui::test]
fn back_to_a_transcript_the_old_module_still_leaves(cx: &mut TestAppContext) {
    let (frame, slot, cx) = demo(cx);
    click("rail-inbox", cx);
    advance(300, cx);
    frames(cx);
    // The module and the session it left (FUG-653) come at once.
    click("rail-sessions", cx);
    assert_eq!(shown(&frame, slot, cx).as_deref(), Some(sample_data::ACTIVE_SESSION_ID));
    // The session's views are built and the store tells of them while the fade runs: it goes on.
    frame.update_in(cx, |frame, window, cx| frame.sync_session_views(window, cx));
    frame.read_with(cx, |frame, _| frame.store.clone()).update(cx, |_, cx| cx.notify());
    advance(75, cx);
    frames(cx);
    assert_eq!(switch(&frame, slot, cx), Some((SlotKind::Session, Some(SlotKind::Inbox))));
    frame.read_with(cx, |frame, _| assert!(frame.slot_views(slot).is_some()));
    advance(200, cx);
    frames(cx);
    assert_eq!(switch(&frame, slot, cx), None);
}

#[gpui::test]
fn a_quick_second_switch_keeps_one_picture_at_most(cx: &mut TestAppContext) {
    for (second_after, back, leaving) in [
        // A, B, A: before B shows nothing else leaves, and after that B does.
        (45, true, None),
        (75, true, Some(SlotKind::Accounts)),
        // A, B, C: before B shows A goes on leaving.
        (45, false, Some(SlotKind::Inbox)),
        (150, false, Some(SlotKind::Accounts)),
    ] {
        let (frame, slot, cx) = demo(cx);
        click("rail-inbox", cx);
        advance(300, cx);
        click("rail-accounts", cx);
        advance(second_after, cx);
        frames(cx);
        let third = if back { ("rail-inbox", SlotKind::Inbox) } else { ("rail-vault", SlotKind::Vault) };
        click(third.0, cx);
        assert_eq!(switch(&frame, slot, cx), Some((third.1, leaving)), "after {second_after} ms");
        advance(300, cx);
        frames(cx);
        assert_eq!((switch(&frame, slot, cx), frames(cx)), (None, 0));
    }
}

#[gpui::test]
fn a_press_on_a_module_that_has_a_slot_only_focuses_it(cx: &mut TestAppContext) {
    let (frame, slot, cx) = demo(cx);
    let other = frame.update(cx, |frame, cx| {
        let other = frame.grid.split(slot, Split::Right).unwrap();
        frame.grid.open_kind(other, SlotKind::Inbox);
        frame.grid.focus(slot);
        frame.grid_changed(cx);
        other
    });
    cx.run_until_parked();
    click("rail-inbox", cx);
    frame.read_with(cx, |frame, _| assert_eq!((frame.grid.active(), frame.switches.len()), (other, 0)));
}

#[gpui::test]
fn the_keyboard_and_the_palette_are_instant(cx: &mut TestAppContext) {
    let (frame, slot, cx) = demo(cx);
    frame.update(cx, |frame, cx| frame.rail_pressed(SlotKind::Inbox, cx));
    cx.run_until_parked();
    assert_eq!(switch(&frame, slot, cx), None, "the palette's command");
    click("rail-accounts", cx);
    assert!(switch(&frame, slot, cx).is_some());
    cx.simulate_keystrokes("a");
    advance(20, cx);
    frames(cx);
    assert_eq!(switch(&frame, slot, cx), None, "a key ends the fade");
    frame.update_in(cx, |frame, window, cx| frame.travel_press(window, cx, |frame, cx| frame.rail_pressed(SlotKind::Vault, cx)));
    cx.run_until_parked();
    assert_eq!(switch(&frame, slot, cx), None, "a button worked with the keyboard");
    assert_eq!(kind(&frame, slot, cx), SlotKind::Vault);
}

#[gpui::test]
fn another_way_to_change_the_slot_ends_the_fade(cx: &mut TestAppContext) {
    let (frame, slot, cx) = demo(cx);
    click("rail-inbox", cx);
    frame.update(cx, |frame, cx| frame.rail_pressed(SlotKind::Accounts, cx));
    cx.run_until_parked();
    assert_eq!(switch(&frame, slot, cx), None);
}

#[gpui::test]
fn reduced_motion_still_fades(cx: &mut TestAppContext) {
    let (frame, slot, cx) = demo(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    click("rail-inbox", cx);
    assert!(switch(&frame, slot, cx).is_some());
    advance(200, cx);
    frames(cx);
    assert_eq!((switch(&frame, slot, cx), frames(cx)), (None, 0));
}

#[gpui::test]
fn a_switch_holds_through_a_slot_movement_and_the_close_of_its_slot(cx: &mut TestAppContext) {
    let (frame, slot, cx) = demo(cx);
    click("rail-inbox", cx);
    frame.update_in(cx, |frame, window, cx| {
        frame.travel(true, slot, window, cx, |frame, cx| frame.split_slot(slot, Split::Right, cx));
    });
    cx.run_until_parked();
    frames(cx);
    assert!(switch(&frame, slot, cx).is_some(), "a slot movement ended the fade");
    frame.update_in(cx, |frame, window, cx| {
        frame.travel(true, slot, window, cx, |frame, cx| frame.close_slot(slot, cx));
    });
    cx.run_until_parked();
    frames(cx);
    assert_eq!(switch(&frame, slot, cx), None);
}

#[gpui::test]
fn the_picture_takes_no_focus_and_the_wash_stands_on_its_items(cx: &mut TestAppContext) {
    let (frame, slot, cx) = demo(cx);
    let pitch = cx.update(|window, _| f32::from(ui_kit::px(ui_kit::ControlSize::Compact.height())) + f32::from(window.rem_size()) / 4.0);
    let top =
        |selector, cx: &mut VisualTestContext| f32::from(cx.debug_bounds(selector).unwrap_or_else(|| panic!("no {selector}")).origin.y);
    let first = top("rail-sessions", cx);
    for (place, selector) in [(1, "rail-code"), (2, "rail-inbox"), (3, "rail-accounts"), (4, "rail-vault")] {
        assert!((top(selector, cx) - first - pitch * place as f32).abs() <= 1.0, "{selector}");
    }
    let composer = frame.read_with(cx, |frame, cx| frame.slot_composer(slot).unwrap().read(cx).input_focus(cx));
    click("rail-inbox", cx);
    cx.update(|window, cx| composer.focus(window, cx));
    cx.run_until_parked();
    assert!(!cx.update(|window, _| composer.is_focused(window)), "the leaving composer took the keyboard");
}

#[gpui::test]
fn the_new_module_takes_clicks_from_the_first_frame(cx: &mut TestAppContext) {
    let (frame, slot, cx) = demo(cx);
    click("rail-inbox", cx);
    advance(300, cx);
    frames(cx);
    frame.update_in(cx, |frame, window, cx| {
        frame.travel(true, slot, window, cx, |frame, cx| {
            frame.grid.open_kind(slot, SlotKind::Session);
            assert!(frame.grid.set_session(slot, sample_data::ACTIVE_SESSION_ID));
            frame.grid_changed(cx);
        });
    });
    frame.update_in(cx, |frame, window, cx| frame.sync_session_views(window, cx));
    cx.run_until_parked();
    let composer = frame.read_with(cx, |frame, cx| frame.slot_composer(slot).unwrap().read(cx).input_focus(cx));
    cx.update(|window, cx| window.blur(cx));
    cx.run_until_parked();
    // Nothing of the new view is to be seen yet, and the old one is at full strength over the same room.
    assert!(switch(&frame, slot, cx).is_some_and(|(_, leaving)| leaving.is_some()));
    let grid = frame.read_with(cx, |frame, _| frame.grid_bounds.get());
    let composed = (1..40).map(|step| gpui::point(grid.center().x, grid.bottom() - ui_kit::screen_px(5.0 * step as f32))).any(|at| {
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
        cx.update(|window, _| composer.is_focused(window))
    });
    assert!(composed, "no click reached the new composer");
}

/// What the last frame of `slot`'s switch drew of its header, checked to move and fade with the body; and whether it had
/// old names.
fn header_with_body(frame: &Entity<AppFrame>, slot: SlotId, cx: &mut VisualTestContext) -> (ui_kit::SwapAt, bool) {
    let (body, header) = frame.read_with(cx, |frame, _| frame.switches.get(&slot).and_then(|switch| switch.drawn).unwrap());
    let (header, old) = header.unwrap();
    assert_eq!(header, body);
    (body, old)
}

#[gpui::test]
fn the_header_comes_in_with_the_body(cx: &mut TestAppContext) {
    let (frame, slot, cx) = demo(cx);
    click("rail-inbox", cx);
    let mut at = 0;
    let mut moved = Vec::new();
    for ms in [100, 200] {
        advance(ms - at, cx);
        at = ms;
        frames(cx);
        let (body, old) = header_with_body(&frame, slot, cx);
        assert!(!old, "what left is still named at {ms} ms");
        assert!(body.arriving > 0.0 && body.arriving < 1.0 && f32::from(body.shift) != 0.0, "{body:?}");
        moved.push((cx.debug_bounds("slot-title").unwrap(), body.shift));
    }
    advance(100, cx);
    frames(cx);
    assert_eq!(switch(&frame, slot, cx), None);
    let rest = cx.debug_bounds("slot-title").unwrap();
    for (title, shift) in moved {
        assert_eq!((title.size, title.origin.x), (rest.size, rest.origin.x), "the title is laid out another way");
        assert!((f32::from(title.origin.y - shift - rest.origin.y)).abs() < 1.0, "{title:?} {shift:?} {rest:?}");
    }
}

#[gpui::test]
fn a_header_that_turns_back_starts_where_the_body_does(cx: &mut TestAppContext) {
    let (frame, slot, cx) = demo(cx);
    click("rail-inbox", cx);
    advance(300, cx);
    frames(cx);
    click("rail-accounts", cx);
    advance(45, cx);
    frames(cx);
    click("rail-inbox", cx);
    frames(cx);
    let (body, old) = header_with_body(&frame, slot, cx);
    assert!(!old);
    assert!((body.arriving - 0.5).abs() < 0.01, "{body:?}");
}

#[gpui::test]
fn a_leaving_module_opened_in_another_slot_is_drawn_only_there(cx: &mut TestAppContext) {
    let (frame, slot, cx) = demo(cx);
    click("rail-accounts", cx);
    advance(300, cx);
    frames(cx);
    click("rail-vault", cx);
    advance(30, cx);
    frames(cx);
    assert_eq!(switch(&frame, slot, cx), Some((SlotKind::Vault, Some(SlotKind::Accounts))));
    let other = frame.update(cx, |frame, cx| {
        let other = frame.grid.split(slot, Split::Right).unwrap();
        frame.grid.open_kind(other, SlotKind::Accounts);
        frame.grid_changed(cx);
        other
    });
    cx.run_until_parked();
    frames(cx);
    assert_eq!(kind(&frame, other, cx), SlotKind::Accounts);
    assert_eq!(switch(&frame, slot, cx), Some((SlotKind::Vault, None)));
    assert!(!header_with_body(&frame, slot, cx).1);
}

#[gpui::test]
fn sessions_opens_without_the_session_it_left_when_that_is_one_too_many(cx: &mut TestAppContext) {
    let (frame, slot, cx) = demo(cx);
    click("rail-inbox", cx);
    // Another window shows as many sessions as the link follows.
    let others: Vec<String> = (0..fugue_store::MAX_FOLLOWED).map(|n| format!("other-{n}")).collect();
    let store = frame.read_with(cx, |frame, _| frame.store.clone());
    let other = cx.new(|cx| fugue_store::WindowState::new(fugue_store::WINDOW_IDS[1], store.clone(), cx));
    let key = other.read_with(cx, |window, _| window.key());
    let taken = store.update(cx, |store, cx| store.show_sessions(key, &others, cx));
    assert!(taken.is_ok());
    click("rail-sessions", cx);
    assert_eq!(kind(&frame, slot, cx), SlotKind::Session);
    assert_eq!(shown(&frame, slot, cx), None);
}
