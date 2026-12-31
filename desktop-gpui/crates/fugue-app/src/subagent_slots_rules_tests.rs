//! FUG-712: what a run slot must not do to the grid and the sessions.

use super::*;

/// `count` Session slots, the first on `HERE` and focused.
fn sessions_in(frame: &Entity<AppFrame>, cx: &mut VisualTestContext, ids: &[&str]) {
    frame.update(cx, |frame, cx| {
        // The slot of the session, not the run's one: the run slot must not be kept only for being the active one.
        let first = frame.grid.slot_showing(HERE).unwrap_or_else(|| panic!("no slot shows the session"));
        for id in ids {
            let held: Vec<SlotId> = frame.grid.slots().iter().map(|slot| slot.id).collect();
            let slot = held.iter().find_map(|at| frame.grid.split(*at, Split::Right).or_else(|| frame.grid.split(*at, Split::Down)));
            let slot = slot.unwrap_or_else(|| panic!("no room"));
            frame.grid.open_kind(slot, SlotKind::Session);
            frame.grid.set_session(slot, id);
        }
        frame.grid.focus(first);
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
}

fn kinds(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> Vec<SlotKind> {
    frame.read_with(cx, |frame, _| frame.grid.slots().iter().map(|slot| slot.kind).collect())
}

#[gpui::test]
fn a_full_grid_keeps_the_run_it_shows(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    show(&frame, cx, HERE, Some(ONE), Ask::Plain);
    sessions_in(&frame, cx, &["o1", "o2", "o3", "o4"]);
    assert_eq!(kinds(&frame, cx).len(), 6);
    show(&frame, cx, HERE, Some(TWO), Ask::Apart);
    assert_eq!(shown(&frame, cx), pairs(&[(HERE, ONE)]));
}

#[gpui::test]
fn a_run_slot_gives_way_to_a_session_and_is_never_why_one_is_refused(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    show(&frame, cx, HERE, Some(ONE), Ask::Plain);
    // The run's session leaves its slot, and five others take the rest: six are followed, one for the run alone.
    frame.update(cx, |frame, cx| {
        let slot = frame.grid.slot_showing(HERE).unwrap_or_else(|| panic!("no slot shows the session"));
        frame.grid.set_session(slot, OTHER);
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
    let others: Vec<String> = (1..=fugue_store::MAX_FOLLOWED - 2).map(|n| format!("o{n}")).collect();
    let store = frame.read_with(cx, |frame, _| frame.store.clone());
    let window = cx.new(|cx| fugue_store::WindowState::new(fugue_store::WINDOW_IDS[1], store.clone(), cx));
    let key = window.read_with(cx, |window, _| window.key());
    assert!(store.update(cx, |store, cx| store.show_sessions(key, &others, cx)).is_ok());
    cx.run_until_parked();
    assert_eq!(shown(&frame, cx), pairs(&[(HERE, ONE)]), "there is room for all");
    // One more session, in the other window: the run gives way, here.
    let more: Vec<String> = others.iter().cloned().chain(["last".to_owned()]).collect();
    assert!(store.update(cx, |store, cx| store.show_sessions(key, &more, cx)).is_ok(), "refused for a run");
    cx.run_until_parked();
    assert!(shown(&frame, cx).is_empty());
    assert!(!kinds(&frame, cx).contains(&SlotKind::Subagents));
    assert!(cx.update(|window, cx| !window.notifications(cx).is_empty()), "no notice");
}

#[gpui::test]
fn a_refused_set_leaves_the_runs_as_they_were(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    show(&frame, cx, HERE, Some(ONE), Ask::Plain);
    let run = slot_of(&frame, cx, ONE);
    let others: Vec<String> = (1..fugue_store::MAX_FOLLOWED).map(|n| format!("o{n}")).collect();
    let store = frame.read_with(cx, |frame, _| frame.store.clone());
    let window = cx.new(|cx| fugue_store::WindowState::new(fugue_store::WINDOW_IDS[1], store.clone(), cx));
    let key = window.read_with(cx, |window, _| window.key());
    assert!(store.update(cx, |store, cx| store.show_sessions(key, &others, cx)).is_ok());
    cx.run_until_parked();
    // A seventh session in the run's slot is refused, and the run is there again.
    frame.update(cx, |frame, cx| {
        frame.grid.open_kind(run, SlotKind::Session);
        frame.grid.set_session(run, "seventh");
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
    assert_eq!(shown(&frame, cx), pairs(&[(HERE, ONE)]));
}

#[gpui::test]
fn a_press_on_a_run_that_did_not_load_reads_it_again(cx: &mut TestAppContext) {
    use fugue_store::SubagentsPhase;

    let (frame, cx) = demo(cx);
    show(&frame, cx, HERE, Some(ONE), Ask::Plain);
    let slot = slot_of(&frame, cx, ONE);
    let store = frame.read_with(cx, |frame, _| frame.run_slots[&slot].store.clone());
    store.update(cx, |store, cx| store.fail_rows(cx));
    assert_eq!(store.read_with(cx, |store, _| store.state().detail_phase()), SubagentsPhase::Failed);
    show(&frame, cx, HERE, Some(ONE), Ask::Plain);
    assert_eq!(store.update(cx, |store, _| store.take_sent()).len(), 1);
}

#[gpui::test]
fn nothing_is_opened_while_the_vault_stands_in_front(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    frame.update(cx, |frame, cx| {
        let store = cx.new(SessionStore::unconnected);
        store.update(cx, |store, cx| store.report_vault("locked", cx));
        frame.store = store;
    });
    let before = kinds(&frame, cx);
    frame.update(cx, |frame, cx| frame.show_run(HERE, Some(ONE), Ask::Apart, cx));
    assert_eq!(kinds(&frame, cx), before);
}
