//! A slot too low for a question: both buttons are still reached, by the wheel and by the keyboard, and the form keeps
//! what there is room for.

use fugue_store::{SlotKind, Split, MOVE_GUARD};
use gpui::{point, Bounds, Pixels, ScrollDelta, ScrollEvent, TestAppContext};
use ui_kit::screen_px;

use super::page_tests::*;
use super::tests::*;
use crate::agent_screens::rig::*;
use crate::slot::HEADER_H;
use SlotKind::Accounts;

/// A question about unsaved work, with a table and the line about the secret, in the upper slot of a column of a window
/// 600 high. `share` is how much of the column that slot is given; 0 is the least a slot can have.
fn asked_in_a_low_slot<'a>(cx: &'a mut TestAppContext, share: f32) -> Rig<'a> {
    let mut rig = window(cx);
    rig.cx.simulate_resize(gpui::size(screen_px(1200.0), screen_px(600.0)));
    rig.arrive(request_to_open());
    settle(&mut rig);
    rig.change(|frame, cx| {
        let upper = frame.grid.slots().into_iter().find(|slot| slot.kind == Accounts).unwrap();
        frame.grid.split(upper.id, Split::Down).unwrap();
        let (column, _) = frame.grid.position(upper.id).unwrap();
        let _ = frame.grid.resize_rows(column, 0, share);
        frame.grid_changed(cx);
    });
    rig.editor.update(rig.cx, |editor, _| (editor.stored, editor.unsaved) = (true, true));
    rig.arrive(moved("a", false));
    settle(&mut rig);
    rig
}

fn slot_height(rig: &mut Rig<'_>) -> f32 {
    rig.frame.read_with(rig.cx, |frame, _| {
        let slot = frame.grid.slots().into_iter().find(|slot| slot.kind == Accounts).unwrap();
        frame.resting_height(slot.id)
    })
}

/// The part of the frames that is on screen.
fn view(rig: &mut Rig<'_>) -> Bounds<Pixels> {
    bounds(rig, "agent-notices").unwrap()
}

fn in_sight(rig: &mut Rig<'_>, name: &'static str) -> bool {
    let (view, button) = (view(rig), bounds(rig, name).unwrap());
    button.top() >= view.top() && button.bottom() <= view.bottom()
}

/// Turns the wheel over the frames until `name` is in sight.
fn wheel_to(rig: &mut Rig<'_>, name: &'static str) {
    for _ in 0..60 {
        if in_sight(rig, name) {
            return;
        }
        let view = view(rig);
        let (position, button) = (view.center(), bounds(rig, name).unwrap());
        // Toward the button, so that a step never jumps over the little room it fits in.
        let toward = f32::from(view.center().y - button.center().y).clamp(-8.0, 8.0);
        let delta = ScrollDelta::Pixels(point(screen_px(0.0), screen_px(toward)));
        rig.cx.simulate_event(ScrollEvent { position, delta, ..Default::default() });
        rig.cx.run_until_parked();
    }
    let (view, button) = (view(rig), bounds(rig, name));
    panic!("the wheel never brings {name} into sight: {button:?} in {view:?}");
}

#[gpui::test]
fn both_buttons_are_reached_by_the_wheel_in_the_lowest_slot(cx: &mut TestAppContext) {
    let mut rig = asked_in_a_low_slot(cx, 0.0);
    let height = slot_height(&mut rig);
    assert!(height < 100.0, "this slot is not low: {height}");
    let frames = view(&mut rig);
    // The slot's border and the rule under its header take a little of `height` too.
    let body = height - f32::from(ui_kit::px(HEADER_H)) - 2.5;
    assert!(f32::from(frames.size.height) <= body, "the frames reach past the end of the slot: {frames:?} of {body}");
    assert!(!in_sight(&mut rig, "agent-yes"), "the buttons fit, so this proves nothing");
    wheel_to(&mut rig, "agent-keep");
    wheel_to(&mut rig, "agent-yes");
    click(&mut rig, "agent-yes");
    assert!(rig.asking().is_empty(), "the press did not answer");
}

#[gpui::test]
fn both_buttons_are_reached_by_the_keyboard_in_the_lowest_slot(cx: &mut TestAppContext) {
    for (button, said) in [("agent-yes", true), ("agent-keep", false)] {
        let mut rig = asked_in_a_low_slot(cx, 0.0);
        // The last input was a key, as it is for a user who walks with the keyboard.
        rig.cx.simulate_keystrokes("shift");
        tab_to(&mut rig, button);
        settle(&mut rig);
        assert!(in_sight(&mut rig, button), "{button} has the keyboard and is out of sight");
        rig.cx.executor().advance_clock(MOVE_GUARD);
        press_enter(&mut rig);
        assert!(rig.asking().is_empty(), "enter on {button} did not answer");
        assert_eq!(rig.shown().contains(&"a".to_owned()), said);
    }
}

#[gpui::test]
fn the_form_keeps_some_room_where_the_slot_has_it(cx: &mut TestAppContext) {
    let mut rig = asked_in_a_low_slot(cx, 0.7);
    let height = slot_height(&mut rig);
    assert!((150.0..300.0).contains(&height), "the slot of this test: {height}");
    let body = bounds(&mut rig, "agent-body").unwrap();
    assert!(body.size.height >= ui_kit::px(48.0), "the form is squeezed to {:?}", body.size.height);
}
