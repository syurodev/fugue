use super::*;
use crate::grid_types::Preset;

fn kinds(grid: &GridModel) -> Vec<SlotKind> {
    grid.slots().iter().map(|slot| slot.kind).collect()
}

/// Three columns of two, every slot a Session.
fn full() -> (GridModel, Vec<SlotId>) {
    let mut grid = GridModel::new();
    let first = grid.slots()[0].id;
    for _ in 0..2 {
        grid.split(first, Split::Right);
    }
    for column in grid.slots().iter().map(|slot| slot.id).collect::<Vec<_>>() {
        grid.split(column, Split::Down);
    }
    let ids: Vec<SlotId> = grid.slots().iter().map(|slot| slot.id).collect();
    for id in &ids {
        grid.open_kind(*id, SlotKind::Session);
    }
    (grid, ids)
}

#[test]
fn three_columns_split_the_session_downwards_and_keep_it() {
    let mut grid = GridModel::new();
    grid.apply_preset(Preset::OneUp);
    let own = grid.slots()[0].id;
    for _ in 0..2 {
        let new = grid.split(own, Split::Right).unwrap_or(own);
        grid.open_kind(new, SlotKind::Session);
    }
    grid.focus(own);
    let at = grid.open_for_file(own, |_| false);
    assert_eq!(grid.slot(own).map(|slot| slot.kind), Some(SlotKind::Session));
    assert_eq!(at.and_then(|at| grid.position(at)), Some((0, 1)));
}

#[test]
fn a_full_grid_gives_up_the_slot_focused_longest_ago_that_may_go() {
    let (mut grid, ids) = full();
    // Focused in reading order, so the first is the oldest; the first two are kept.
    for id in &ids {
        grid.focus(*id);
    }
    let own = ids[0];
    grid.focus(own);
    let at = grid.open_for_file(own, |id| id == ids[1]);
    assert_eq!(at, Some(ids[2]));
    assert_eq!(grid.slot(ids[2]).map(|slot| slot.kind), Some(SlotKind::Code));
    // Asked again, the Code slot that is there takes it.
    assert_eq!(grid.open_for_file(own, |_| true), Some(ids[2]));
}

#[test]
fn a_full_grid_of_kept_slots_changes_nothing() {
    let (mut grid, ids) = full();
    let before = kinds(&grid);
    assert_eq!(grid.open_for_file(ids[0], |_| true), None);
    assert_eq!(kinds(&grid), before);
}

#[test]
fn the_slot_that_was_active_before_a_restart_is_not_the_one_left_longest() {
    let (mut grid, ids) = full();
    // Without a session a Session slot comes back empty.
    for (id, session) in ids.iter().zip(["a", "b", "c", "d", "e", "f"]) {
        grid.set_session(*id, session);
    }
    grid.focus(ids[0]);
    let Some(mut back) = GridModel::restore(grid.snapshot()) else { panic!("the grid is not restored") };
    let ids: Vec<SlotId> = back.slots().iter().map(|slot| slot.id).collect();
    back.focus(ids[5]);
    assert_eq!(back.open_for_file(ids[5], |_| false), Some(ids[1]));
}
