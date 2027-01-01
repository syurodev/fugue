//! The fade of the app as the vault gate goes away (FUG-636), and that nothing of it delays the gate.
//!
//! The test platform draws no frame by itself: `simulate_next_frame` delivers what a fade asked for and says how many
//! requests there were, and the fade's time is the executor's clock.

use std::time::{Duration, Instant};

use fugue_store::{LinkState, SessionStore, SlotKind, Split, WINDOW_IDS};
use gpui::{point, Entity, Modifiers, TestAppContext, VisualTestContext};
use gpui_component::Root;

use super::*;
use crate::grid_keys;

fn init(cx: &mut TestAppContext) -> Entity<SessionStore> {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        grid_keys::install(cx);
        fugue_module_session::install_composer(cx);
    });
    let store = cx.new(SessionStore::unconnected);
    cx.update(|cx| {
        store.update(cx, |store, cx| {
            store.report_link(LinkState::Connected { host_version: "1".into() }, cx);
            store.report_vault("locked", cx);
        })
    });
    store
}

fn open<'a>(
    store: &Entity<SessionStore>,
    window_id: &'static str,
    cx: &'a mut TestAppContext,
) -> (Entity<AppFrame>, &'a mut VisualTestContext) {
    let store = store.clone();
    let mut frame = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let init = FrameInit { launched: Instant::now(), store, starter: None, window_id, demo: false };
        let built = cx.new(|cx| AppFrame::new(init, window, cx));
        frame = Some(built.clone());
        Root::new(built, window, cx)
    });
    // The test platform opens a window behind, where nothing moves.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    let frame = frame.unwrap();
    // No tree is ever read here, and a sidebar that waits for one spins for as long as it is drawn.
    frame.update(cx, |frame, cx| {
        frame.sidebar_open = false;
        cx.notify();
    });
    cx.run_until_parked();
    (frame, cx)
}

/// The main window of an app whose vault is locked.
fn locked(cx: &mut TestAppContext) -> (Entity<SessionStore>, Entity<AppFrame>, &mut VisualTestContext) {
    let store = init(cx);
    let (frame, cx) = open(&store, WINDOW_IDS[0], cx);
    frames(cx);
    (store, frame, cx)
}

fn vault(store: &Entity<SessionStore>, state: &str, cx: &mut VisualTestContext) {
    store.update(cx, |store, cx| store.report_vault(state, cx));
    cx.run_until_parked();
}

fn link(store: &Entity<SessionStore>, state: LinkState, cx: &mut VisualTestContext) {
    store.update(cx, |store, cx| store.report_link(state, cx));
    cx.run_until_parked();
}

/// Delivers the next frame and says how many asked for it.
fn frames(cx: &mut VisualTestContext) -> usize {
    let asked = cx.update(|window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
    asked
}

fn advance(ms: u64, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

fn gated(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> bool {
    frame.read_with(cx, |frame, cx| frame.gated(cx))
}

/// Plays every fade to its end: the gate's, and then the one of a view's placeholder, which shows only after 300 ms.
fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        advance(400, cx);
        frames(cx);
    }
}

/// Two slots, side by side, the first of them active.
fn two_slots(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> (SlotId, SlotId) {
    frame.update(cx, |frame, cx| {
        let first = frame.grid.active();
        let second = frame.grid.split(first, Split::Right).unwrap();
        assert!(frame.grid.focus(first));
        cx.notify();
        (first, second)
    })
}

/// The middle of the right half of the grid as it was last laid out.
fn right_slot_middle(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> gpui::Point<gpui::Pixels> {
    let grid = frame.read_with(cx, |frame, _| frame.grid_bounds.get());
    point(grid.origin.x + grid.size.width * 0.75, grid.origin.y + grid.size.height * 0.5)
}

fn active(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> SlotId {
    frame.read_with(cx, |frame, _| frame.grid.active())
}

#[gpui::test]
fn the_app_fades_in_when_the_gate_goes_and_then_asks_for_no_frame(cx: &mut TestAppContext) {
    let (store, frame, cx) = locked(cx);
    assert_eq!(frames(cx), 0, "the gate asked for a frame");
    vault(&store, "unlocked", cx);
    assert!(!gated(&frame, cx));
    assert!(frames(cx) > 0, "the app did not fade in");
    advance(90, cx);
    assert!(frames(cx) > 0, "the fade ended half way");
    settle(cx);
    assert_eq!(frames(cx), 0, "frames were asked for after the fade");
    // A redraw later on does not play it again.
    frame.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert_eq!(frames(cx), 0);
}

/// The opacity the frame gives what is on its panels, `None` for solid.
fn content_alpha(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> Option<f32> {
    frame.read_with(cx, |frame, _| frame.reveal.content(gpui::div()).style().opacity)
}

#[gpui::test]
fn what_is_on_the_panels_rises_from_nothing_to_solid(cx: &mut TestAppContext) {
    let (store, frame, cx) = locked(cx);
    assert_eq!(content_alpha(&frame, cx), None);
    vault(&store, "unlocked", cx);
    assert_eq!(content_alpha(&frame, cx), Some(0.0));
    advance(90, cx);
    frames(cx);
    let half = content_alpha(&frame, cx).unwrap();
    assert!(half > 0.2 && half < 0.8, "{half}");
    settle(cx);
    assert_eq!(content_alpha(&frame, cx), None);
}

#[gpui::test]
fn a_click_and_the_focus_work_on_the_first_frame(cx: &mut TestAppContext) {
    let (store, frame, cx) = locked(cx);
    let (first, second) = two_slots(&frame, cx);
    cx.run_until_parked();
    vault(&store, "unlocked", cx);
    assert_eq!(active(&frame, cx), first);
    let at = right_slot_middle(&frame, cx);
    cx.simulate_click(at, Modifiers::none());
    assert_eq!(active(&frame, cx), second, "a slot that is still fading in took no click");
    let holds = frame.update_in(cx, |frame, window, cx| frame.slot_holds_focus(second, window, cx));
    assert!(holds, "a slot that is still fading in took no focus");
}

#[gpui::test]
fn a_lock_during_the_fade_shows_the_gate_at_once(cx: &mut TestAppContext) {
    let (store, frame, cx) = locked(cx);
    let (first, _) = two_slots(&frame, cx);
    vault(&store, "unlocked", cx);
    let at = right_slot_middle(&frame, cx);
    advance(90, cx);
    frames(cx);
    vault(&store, "locked", cx);
    assert!(gated(&frame, cx));
    frames(cx);
    assert_eq!(frames(cx), 0, "something still fades behind the gate");
    // Where the second slot stood there is the gate now.
    cx.simulate_click(at, Modifiers::none());
    assert_eq!(active(&frame, cx), first);
}

#[gpui::test]
fn a_lock_right_after_an_unlock_shows_the_gate_and_the_next_unlock_fades_again(cx: &mut TestAppContext) {
    let (store, frame, cx) = locked(cx);
    vault(&store, "unlocked", cx);
    vault(&store, "locked", cx);
    assert!(gated(&frame, cx));
    frames(cx);
    assert_eq!(frames(cx), 0);
    settle(cx);
    vault(&store, "unlocked", cx);
    assert!(frames(cx) > 0, "the second unlock did not fade in");
    // From the start again, not from where the first fade would have been.
    advance(90, cx);
    assert!(frames(cx) > 0);
}

#[gpui::test]
fn a_lock_in_the_middle_of_a_module_switch_drops_it(cx: &mut TestAppContext) {
    let (store, frame, cx) = locked(cx);
    vault(&store, "unlocked", cx);
    settle(cx);
    let slot = active(&frame, cx);
    for kind in [SlotKind::Vault, SlotKind::Accounts] {
        frame.update_in(cx, |frame, window, cx| {
            frame.travel(true, slot, window, cx, |frame, cx| frame.open_kind_in(slot, kind, cx));
        });
        cx.run_until_parked();
    }
    assert!(frame.read_with(cx, |frame, _| frame.switches.get(&slot).is_some_and(|s| s.leaving.is_some())), "nothing leaves");
    // Told to the store only: no frame has been drawn since.
    vault(&store, "locked", cx);
    assert!(frame.read_with(cx, |frame, _| frame.switches.is_empty()));
    frames(cx);
    assert_eq!(frames(cx), 0);
}

#[gpui::test]
fn a_lock_in_the_middle_of_a_slot_movement_drops_it(cx: &mut TestAppContext) {
    let (store, frame, cx) = locked(cx);
    vault(&store, "unlocked", cx);
    settle(cx);
    frame.update_in(cx, |frame, window, cx| {
        let lead = frame.grid.active();
        frame.travel(true, lead, window, cx, |frame, cx| frame.split_slot(lead, Split::Right, cx));
    });
    cx.run_until_parked();
    assert!(frame.read_with(cx, |frame, _| frame.slot_motion.is_some()), "nothing moved");
    vault(&store, "locked", cx);
    assert!(gated(&frame, cx));
    assert!(frame.read_with(cx, |frame, _| frame.slot_motion.is_none()));
    frames(cx);
    assert_eq!(frames(cx), 0);
}

#[gpui::test]
fn a_lost_link_behind_the_gate_fades_nothing(cx: &mut TestAppContext) {
    let (store, frame, cx) = locked(cx);
    link(&store, LinkState::Disconnected, cx);
    assert!(gated(&frame, cx));
    assert_eq!(frames(cx), 0);
    assert!(frame.update(cx, |frame, cx| frame.render_link_state(cx).is_some()), "the link screen is not up");
}

#[gpui::test]
fn a_vault_in_a_state_the_app_does_not_know_stays_gated(cx: &mut TestAppContext) {
    let (store, frame, cx) = locked(cx);
    vault(&store, "half-open", cx);
    assert!(gated(&frame, cx));
    assert_eq!(frames(cx), 0);
    vault(&store, "unlocked", cx);
    settle(cx);
    vault(&store, "half-open", cx);
    assert!(gated(&frame, cx));
    frames(cx);
    assert_eq!(frames(cx), 0);
}

#[gpui::test]
fn reduced_motion_shows_the_app_at_once(cx: &mut TestAppContext) {
    let (store, _, cx) = locked(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.run_until_parked();
    frames(cx);
    vault(&store, "unlocked", cx);
    assert_eq!(frames(cx), 0);
}

#[gpui::test]
fn a_window_opened_on_an_unlocked_vault_shows_at_once(cx: &mut TestAppContext) {
    let store = init(cx);
    cx.update(|cx| store.update(cx, |store, cx| store.report_vault("unlocked", cx)));
    let (_, cx) = open(&store, WINDOW_IDS[1], cx);
    assert_eq!(frames(cx), 0);
}

#[gpui::test]
fn each_window_fades_for_the_gate_it_drew(cx: &mut TestAppContext) {
    let store = init(cx);
    let first_cx = &mut cx.clone();
    let (_, first) = open(&store, WINDOW_IDS[0], first_cx);
    frames(first);
    vault(&store, "unlocked", first);
    let second_cx = &mut cx.clone();
    let (_, second) = open(&store, WINDOW_IDS[1], second_cx);
    assert_eq!(frames(second), 0, "a window that drew no gate faded");
    // Only the window in front fades.
    first.update(|window, _| window.activate_window());
    assert!(frames(first) > 0, "the window that drew the gate did not fade");
}

/// No leave event comes for a sidebar the gate replaces, so the gate ends what the pointer held.
#[gpui::test]
fn a_lock_lets_go_of_the_sidebars_order(cx: &mut TestAppContext) {
    let (store, frame, cx) = locked(cx);
    vault(&store, "unlocked", cx);
    let id = frame.read_with(cx, |frame, _| frame.tree.entity_id().as_u64());
    store.update(cx, |store, cx| store.tree_hold((id, false), true, cx));
    cx.run_until_parked();
    assert_eq!(store.read_with(cx, |store, _| store.tree().holders()), 1);
    vault(&store, "locked", cx);
    assert_eq!(store.read_with(cx, |store, _| store.tree().holders()), 0);
}
