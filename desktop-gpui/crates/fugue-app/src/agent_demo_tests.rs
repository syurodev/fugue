//! The demo's scenes play out as their names say, and its form does what a module's form has to: the mark goes with the
//! user's edit, and the warning about the secret goes only when nothing of where it is sent is the agent's.

use std::time::Duration;

use fugue_store::{SlotKind, MOVE_GUARD};
use gpui::{Entity, TestAppContext};

use super::*;
use crate::agent_screens::rig::*;

fn settle(rig: &mut Rig<'_>) {
    for _ in 0..12 {
        rig.cx.executor().advance_clock(Duration::from_millis(40));
        rig.cx.update(|window, cx| window.simulate_next_frame(cx));
        rig.cx.run_until_parked();
    }
    rig.cx.update(|window, cx| window.draw(cx).clear(cx));
}

/// A window with the made-up form registered, and `scene` played up to the request.
fn play<'a>(scene: &str, cx: &'a mut TestAppContext) -> (Rig<'a>, Entity<DemoForm>) {
    let store = demo(cx);
    let mut rig = open_window(&store, "main", cx);
    rig.on_session("sess-claude-host");
    let form = rig.frame.update_in(rig.cx, |frame, window, cx| {
        let form = cx.new(|cx| DemoForm::new(window, cx));
        frame.agent.demo_form = Some(form.clone());
        frame.add_screen(screen(&form), cx);
        frame.sync_agent(cx);
        form
    });
    rig.frame.update_in(rig.cx, |frame, window, cx| frame.arrange_demo(scene, window, cx));
    settle(&mut rig);
    rig.frame.update(rig.cx, |frame, cx| frame.send_demo(scene, cx));
    settle(&mut rig);
    (rig, form)
}

fn words(rig: &mut Rig<'_>) -> Vec<String> {
    rig.frame.update(rig.cx, |frame, cx| {
        frame.agent_parts(SlotKind::Database, cx).into_iter().map(|(_, shown)| shown.words.to_string()).collect()
    })
}

fn drawn(rig: &mut Rig<'_>, selector: &'static str) -> bool {
    rig.cx.update(|window, cx| window.draw(cx).clear(cx));
    rig.cx.debug_bounds(selector).is_some()
}

macro_rules! scene {
    ($name:ident, $scene:literal, $words:expr) => {
        #[gpui::test]
        fn $name(cx: &mut TestAppContext) {
            let (mut rig, _) = play($scene, cx);
            assert_eq!(words(&mut rig), $words);
        }
    };
}

scene!(opened, "opened", ["Claude 2 opened this."]);
scene!(filled, "filled", ["Claude 2 filled this form. Check it before you save."]);
scene!(unsaved, "unsaved", ["Replace your unsaved changes with Claude 2's draft?"]);
scene!(saved, "saved", ["Let Claude 2 change this saved item?"]);
scene!(both, "both", ["Replace your unsaved changes and let Claude 2 change this saved item?"]);
scene!(long, "long", ["Let Claude 2 change this saved item?"]);
scene!(narrow, "narrow", ["Let Claude 2 change this saved item?"]);

#[gpui::test]
fn the_hostile_label_stays_one_short_line(cx: &mut TestAppContext) {
    let (mut rig, _) = play("hostile", cx);
    let words = words(&mut rig);
    assert_eq!(words.len(), 1);
    assert!(words[0].contains("<U+202E>") && !words[0].contains('\u{202E}') && !words[0].contains('\n'), "{words:?}");
    assert!(words[0].chars().count() < 100, "{words:?}");
}

#[gpui::test]
fn the_mark_goes_with_the_users_edit_and_the_secret_is_kept_only_once_nothing_of_the_place_is_the_agents(cx: &mut TestAppContext) {
    let (mut rig, form) = play("saved", cx);
    rig.cx.executor().advance_clock(MOVE_GUARD);
    rig.frame.update(rig.cx, |frame, cx| {
        let requests = frame.window_state.read(cx).agent().clone();
        requests.update(cx, |requests, cx| requests.accept("demo-saved", cx));
    });
    settle(&mut rig);
    let marked = |rig: &mut Rig<'_>, name: &str| form.read_with(rig.cx, |form, _| form.fill.as_ref().unwrap().is_agents(name));
    assert!(marked(&mut rig, "host") && marked(&mut rig, "port") && marked(&mut rig, "ca"));
    assert!(drawn(&mut rig, "agent-marker") && drawn(&mut rig, "secret-note") && drawn(&mut rig, "warning-line"));
    let edit = |rig: &mut Rig<'_>, name: &'static str| {
        rig.frame.update_in(rig.cx, |_, window, cx| {
            let state = form.read(cx).inputs.iter().find(|input| input.name == name).unwrap().state.clone();
            state.update(cx, |state, cx| state.focus(window, cx));
        });
        rig.cx.run_until_parked();
        rig.cx.simulate_input("x");
        settle(rig);
    };
    edit(&mut rig, "host");
    assert!(!marked(&mut rig, "host") && marked(&mut rig, "port"));
    assert!(drawn(&mut rig, "warning-line"), "the port and the trust anchor are still the agent's");
    edit(&mut rig, "port");
    edit(&mut rig, "ca");
    assert!(!drawn(&mut rig, "warning-line"));
}

#[gpui::test]
fn a_lock_empties_the_made_up_form(cx: &mut TestAppContext) {
    let (rig, form) = play("filled", cx);
    form.update(rig.cx, |form, cx| form.lock(cx));
    rig.cx.run_until_parked();
    assert!(form.read_with(rig.cx, |form, _| form.fill.is_none() && !form.dirty));
}
