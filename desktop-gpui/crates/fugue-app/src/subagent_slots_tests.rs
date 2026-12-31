//! FUG-712: the ways into a Subagents slot, on the real frame.

use std::time::Instant;

use fugue_module_session::{TranscriptEvent, TranscriptView};
use fugue_store::{SessionStore, SlotId, SlotKind, Split, SubagentsStore};
use gpui::prelude::*;
use gpui::{Entity, TestAppContext, VisualTestContext};
use gpui_component::{Root, WindowExt as _};

use super::Ask;
use crate::frame::{AppFrame, FrameInit};
use crate::{grid_keys, sample_data};

const HERE: &str = sample_data::ACTIVE_SESSION_ID;
const OTHER: &str = "other-1";
const ONE: &str = "demo-sub-1";
const TWO: &str = "demo-sub-2";

fn demo(cx: &mut TestAppContext) -> (Entity<AppFrame>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        grid_keys::install(cx);
        fugue_module_session::install_composer(cx);
    });
    let mut frame = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let store = cx.new(|cx| SessionStore::demo(sample_data::workspaces(), HERE, cx));
        let init = FrameInit { launched: Instant::now(), store, starter: None, window_id: "main", demo: true };
        let built = cx.new(|cx| AppFrame::new(init, window, cx));
        frame = Some(built.clone());
        Root::new(built, window, cx)
    });
    cx.run_until_parked();
    let frame: Entity<AppFrame> = frame.unwrap();
    // A Session slot shows the session, and the window is the one in front.
    frame.update(cx, |frame, cx| {
        let slot = frame.grid.active();
        frame.grid.set_session(slot, HERE);
        frame.grid_changed(cx);
    });
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (frame, cx)
}

fn show(frame: &Entity<AppFrame>, cx: &mut VisualTestContext, session: &str, run: Option<&str>, ask: Ask) {
    frame.update(cx, |frame, cx| frame.show_run(session, run, ask, cx));
    cx.run_until_parked();
}

/// The session and run of every Subagents slot, sorted.
fn shown(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> = frame.read_with(cx, |frame, cx| {
        let held = frame.grid.slots().into_iter().filter_map(|slot| frame.run_slots.get(&slot.id));
        held.map(|held| (held.session.clone(), held.store.read(cx).state().selected_id().unwrap_or("list").to_owned())).collect()
    });
    all.sort();
    all
}

fn pairs(of: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> = of.iter().map(|(session, run)| ((*session).to_owned(), (*run).to_owned())).collect();
    all.sort();
    all
}

fn active_run(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> Option<String> {
    frame.read_with(cx, |frame, cx| {
        frame.run_slots.get(&frame.grid.active()).and_then(|held| held.store.read(cx).state().selected_id().map(str::to_owned))
    })
}

fn slot_of(frame: &Entity<AppFrame>, cx: &mut VisualTestContext, run: &str) -> SlotId {
    let found = frame.read_with(cx, |frame, cx| {
        frame.run_slots.iter().find(|(_, held)| held.store.read(cx).state().selected_id() == Some(run)).map(|(slot, _)| *slot)
    });
    found.unwrap_or_else(|| panic!("no slot shows {run}"))
}

/// The keyboard is back in the session's slot, as after a press in it.
fn to_the_session(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) {
    frame.update(cx, |frame, cx| {
        let slot = frame.grid.slot_showing(HERE).unwrap_or_else(|| panic!("no slot shows the session"));
        frame.grid.focus(slot);
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
}

fn followers(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> usize {
    cx.run_until_parked();
    frame.update(cx, |frame, cx| {
        let list: Entity<SubagentsStore> =
            frame.store.read(cx).pane(HERE).map(|pane| pane.subagents.clone()).unwrap_or_else(|| panic!("no pane"));
        list.update(cx, |list, _| list.followers())
    })
}

#[gpui::test]
fn a_plain_press_shows_the_run_in_the_one_slot(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    show(&frame, cx, HERE, Some(ONE), Ask::Plain);
    to_the_session(&frame, cx);
    show(&frame, cx, HERE, Some(TWO), Ask::Plain);
    assert_eq!(shown(&frame, cx), pairs(&[(HERE, TWO)]));
}

#[gpui::test]
fn no_way_of_opening_shows_a_run_twice(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    show(&frame, cx, HERE, Some(ONE), Ask::Plain);
    to_the_session(&frame, cx);
    show(&frame, cx, HERE, Some(TWO), Ask::Apart);
    let both = pairs(&[(HERE, ONE), (HERE, TWO)]);
    assert_eq!(shown(&frame, cx), both);
    let (one, two) = (slot_of(&frame, cx, ONE), slot_of(&frame, cx, TWO));
    // Plain, a new slot, and a row pressed in the other slot's list: each goes to the slot that has it.
    for ask in [Ask::Plain, Ask::Apart, Ask::In(two)] {
        to_the_session(&frame, cx);
        show(&frame, cx, HERE, Some(ONE), ask);
        assert_eq!(shown(&frame, cx), both);
        assert_eq!(frame.read_with(cx, |frame, _| frame.grid.active()), one);
    }
    // "Open subagent" on a report row of the transcript.
    to_the_session(&frame, cx);
    let transcript: Entity<TranscriptView> = frame.read_with(cx, |frame, _| frame.session_views[HERE].transcript.clone());
    transcript.update(cx, |_, cx| cx.emit(TranscriptEvent::OpenSubagents(TWO.into())));
    cx.run_until_parked();
    assert_eq!(shown(&frame, cx), both);
    assert_eq!(active_run(&frame, cx).as_deref(), Some(TWO));
}

#[gpui::test]
fn a_row_of_a_slots_list_takes_that_slot_and_the_others_stay(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    show(&frame, cx, HERE, Some(ONE), Ask::Plain);
    show(&frame, cx, HERE, Some(TWO), Ask::Apart);
    let one = slot_of(&frame, cx, ONE);
    // Back in the first: the second is left alone.
    frame.update(cx, |frame, cx| frame.run_slots[&one].store.clone().update(cx, |store, cx| store.back_to_list(cx)));
    assert_eq!(shown(&frame, cx), pairs(&[(HERE, "list"), (HERE, TWO)]));
    show(&frame, cx, HERE, Some("demo-sub-3"), Ask::In(one));
    assert_eq!(shown(&frame, cx), pairs(&[(HERE, "demo-sub-3"), (HERE, TWO)]));
}

#[gpui::test]
fn each_slot_keeps_its_run_when_it_is_moved(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    show(&frame, cx, HERE, Some(ONE), Ask::Plain);
    show(&frame, cx, HERE, Some(TWO), Ask::Apart);
    let two = slot_of(&frame, cx, TWO);
    let store = frame.read_with(cx, |frame, _| frame.run_slots[&two].store.entity_id());
    frame.update(cx, |frame, cx| {
        assert!(frame.grid.make_main(two));
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
    assert_eq!(frame.read_with(cx, |frame, _| frame.grid.slots()[0].id), two);
    assert_eq!(shown(&frame, cx), pairs(&[(HERE, ONE), (HERE, TWO)]));
    assert_eq!(frame.read_with(cx, |frame, _| frame.run_slots[&two].store.entity_id()), store);
}

#[gpui::test]
fn a_closed_slot_and_one_changed_to_another_module_follow_no_more(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    show(&frame, cx, HERE, Some(ONE), Ask::Plain);
    show(&frame, cx, HERE, Some(TWO), Ask::Apart);
    assert_eq!(followers(&frame, cx), 2);
    let two = slot_of(&frame, cx, TWO);
    frame.update(cx, |frame, cx| {
        frame.grid.close(two);
        frame.slot_motion = None;
        frame.grid_changed(cx);
    });
    cx.update(|window, _| window.refresh());
    assert_eq!(followers(&frame, cx), 1);
    let one = slot_of(&frame, cx, ONE);
    frame.update(cx, |frame, cx| {
        frame.grid.open_kind(one, SlotKind::Inbox);
        frame.switches.clear();
        frame.grid_changed(cx);
    });
    cx.update(|window, _| window.refresh());
    assert_eq!(followers(&frame, cx), 0);
    // Back again: asked for anew.
    show(&frame, cx, HERE, Some(ONE), Ask::Plain);
    assert_eq!((shown(&frame, cx), followers(&frame, cx)), (pairs(&[(HERE, ONE)]), 1));
}

#[gpui::test]
fn a_full_grid_shows_a_notice_and_replaces_nothing(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    frame.update(cx, |frame, cx| {
        let first = frame.grid.active();
        for _ in 0..2 {
            frame.grid.split(first, Split::Right);
        }
        for column in frame.grid.slots().iter().map(|slot| slot.id).collect::<Vec<_>>() {
            frame.grid.split(column, Split::Down);
        }
        for (ix, slot) in frame.grid.slots().into_iter().enumerate() {
            frame.grid.open_kind(slot.id, SlotKind::Session);
            frame.grid.set_session(slot.id, &if ix == 0 { HERE.to_owned() } else { format!("other-{ix}") });
        }
        frame.grid.focus(first);
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
    // With no window in front the notice still stands in this one.
    cx.deactivate_window();
    for ask in [Ask::Plain, Ask::Apart] {
        show(&frame, cx, HERE, Some(ONE), ask);
        assert!(shown(&frame, cx).is_empty(), "nothing opened");
        assert_eq!(frame.read_with(cx, |frame, _| frame.grid.slots().iter().filter(|s| s.kind == SlotKind::Session).count()), 6);
    }
    assert!(cx.update(|window, cx| !window.notifications(cx).is_empty()), "no notice");
}

#[gpui::test]
fn the_same_run_id_of_another_session_is_another_run(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    frame.update(cx, |frame, cx| {
        let beside = frame.grid.split(frame.grid.active(), Split::Right).unwrap_or_else(|| panic!("no split"));
        frame.grid.open_kind(beside, SlotKind::Session);
        frame.grid.set_session(beside, OTHER);
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
    show(&frame, cx, HERE, Some(ONE), Ask::Plain);
    show(&frame, cx, OTHER, Some(ONE), Ask::Apart);
    assert_eq!(shown(&frame, cx).len(), 2);
    // A plain press goes to the slot of its own session first, though the other was used since.
    show(&frame, cx, HERE, Some(TWO), Ask::Plain);
    assert_eq!(shown(&frame, cx), pairs(&[(HERE, TWO), (OTHER, ONE)]));
}

#[gpui::test]
fn a_run_keeps_its_session_followed_and_a_session_gone_empties_its_slot(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    show(&frame, cx, HERE, Some(ONE), Ask::Plain);
    // The session leaves its slot: the run is followed still.
    frame.update(cx, |frame, cx| {
        let slot = frame.grid.slot_showing(HERE).unwrap_or_else(|| panic!("no slot shows the session"));
        frame.grid.set_session(slot, OTHER);
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
    assert!(frame.read_with(cx, |frame, cx| frame.store.read(cx).pane(HERE).is_some()));
    assert_eq!(followers(&frame, cx), 1);
    assert!(frame.read_with(cx, |frame, _| !frame.session_views.contains_key(HERE)), "views nobody sees");
    frame.update(cx, |frame, cx| frame.sessions_gone(&[HERE.to_owned()], cx));
    cx.run_until_parked();
    assert!(shown(&frame, cx).is_empty());
    assert!(frame.read_with(cx, |frame, _| frame.grid.slots().iter().all(|slot| slot.kind != SlotKind::Subagents)));
}

#[gpui::test]
fn the_link_coming_back_asks_again_for_every_slot(cx: &mut TestAppContext) {
    use fugue_store::LinkState;
    let (frame, cx) = demo(cx);
    let link = |cx: &mut VisualTestContext, state: LinkState| {
        frame.update(cx, |frame, cx| frame.store.update(cx, |store, cx| store.report_link(state, cx)));
        cx.run_until_parked();
    };
    let up = || LinkState::Connected { host_version: "1".into() };
    link(cx, up());
    show(&frame, cx, HERE, Some(ONE), Ask::Plain);
    show(&frame, cx, HERE, Some(TWO), Ask::Apart);
    let stores: Vec<Entity<SubagentsStore>> =
        frame.read_with(cx, |frame, _| frame.run_slots.values().map(|held| held.store.clone()).collect());
    for store in &stores {
        store.update(cx, |store, _| store.take_sent());
    }
    link(cx, LinkState::Disconnected);
    link(cx, up());
    for store in &stores {
        assert!(!store.update(cx, |store, _| store.take_sent()).is_empty(), "a slot did not ask again");
    }
}

#[gpui::test]
fn the_title_of_a_slot_names_its_subagent(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    show(&frame, cx, HERE, Some(ONE), Ask::Plain);
    let slot = slot_of(&frame, cx, ONE);
    let title = frame.read_with(cx, |frame, cx| frame.run_names(slot, cx).0);
    assert_eq!(title, "Audit hostlink allowlist caps");
}

#[path = "subagent_slots_rules_tests.rs"]
mod rules;
