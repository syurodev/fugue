use std::rc::Rc;

use fugue_store::{Direction, GridModel, Preset, Split};

use super::*;

const W: f32 = 1004.0;
const H: f32 = 604.0;
const GAP: f32 = 4.0;

fn stand(grid: &GridModel) -> Stand {
    Stand::of(grid.columns(), grid.maximized(), W, H, GAP, 1.0)
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

/// The movement of one operation on `grid` led by the slot then active, taken over from `previous`, with `kept`
/// cloned for every slot.
fn moving<K: Clone>(
    grid: &mut GridModel,
    previous: Option<Moving<(), K>>,
    kept: K,
    operation: impl FnOnce(&mut GridModel),
) -> Moving<(), K> {
    let (before, before_stand) = (grid.columns().to_vec(), stand(grid));
    let keep = before_stand.rects.iter().map(|(id, _)| (*id, kept.clone())).collect();
    operation(grid);
    let (after, after_stand, lead) = (grid.columns(), stand(grid), grid.active());
    let change = Change { before: &before, before_stand: &before_stand, after, after_stand, gap: GAP, lead };
    Moving::new((), previous, change, keep)
}

fn alpha(shown: &[Shown], id: SlotId) -> Option<f32> {
    shown.iter().find(|s| s.id == id).map(|s| s.alpha)
}

fn at(shown: &[Shown], id: SlotId) -> Rect {
    shown.iter().find(|s| s.id == id).map(|s| s.rect).unwrap_or_default()
}

/// Every boundary between two drawn neighbours is one gap, part-way as at the ends.
fn gaps_hold(moving: &Moving<(), ()>, columns: &[&[SlotId]]) {
    for step in 0..=10 {
        let shown = moving.frame(step as f32 / 10.0, 0.0, GAP);
        for pair in columns.windows(2) {
            let (left, right) = (at(&shown, pair[0][0]), at(&shown, pair[1][0]));
            assert!((right.x - (left.x + left.w) - GAP).abs() < 0.01, "step {step}: {left:?} {right:?}");
        }
        for column in columns {
            for pair in column.windows(2) {
                let (up, down) = (at(&shown, pair[0]), at(&shown, pair[1]));
                assert!((down.y - (up.y + up.h) - GAP).abs() < 0.01, "step {step}: {up:?} {down:?}");
            }
        }
    }
}

#[test]
fn edges_land_on_device_pixels_with_ties_going_down_as_the_layout_at_rest() {
    let mut grid = GridModel::new();
    let first = grid.active();
    grid.split(first, Split::Right);
    let layout = slot_rects(grid.columns(), W + 1.0, H, GAP, 1.0);
    assert_eq!(layout[0].1, rect(0.0, 0.0, 500.0, H));
    assert_eq!(layout[1].1, rect(504.0, 0.0, 501.0, H));
}

#[test]
fn a_split_right_grows_from_the_edge_while_the_neighbour_gives_way() {
    let mut grid = GridModel::new();
    let first = grid.active();
    let split = moving(&mut grid, None, (), |g| {
        g.split(first, Split::Right);
    });
    let new = grid.active();
    let start = split.frame(0.0, 0.0, GAP);
    assert_eq!(at(&start, first), rect(0.0, 0.0, W, H));
    assert_eq!(at(&start, new), rect(W + GAP, 0.0, -GAP, H));
    let end = split.frame(1.0, 1.0, GAP);
    assert_eq!(at(&end, first), rect(0.0, 0.0, 500.0, H));
    assert_eq!(at(&end, new), rect(504.0, 0.0, 500.0, H));
    gaps_hold(&split, &[&[first], &[new]]);
}

#[test]
fn a_split_down_grows_from_the_bottom_edge_of_its_column_only() {
    let mut grid = GridModel::new();
    let first = grid.active();
    let right = grid.split(first, Split::Right).unwrap_or(first);
    let split = moving(&mut grid, None, (), |g| {
        g.split(right, Split::Down);
    });
    let new = grid.active();
    let start = split.frame(0.0, 0.0, GAP);
    assert_eq!(at(&start, new), rect(504.0, H + GAP, 500.0, -GAP));
    let end = split.frame(1.0, 1.0, GAP);
    assert_eq!(at(&end, right), rect(504.0, 0.0, 500.0, 300.0));
    assert_eq!(at(&end, new), rect(504.0, 304.0, 500.0, 300.0));
    assert_eq!(at(&end, first), at(&start, first));
    gaps_hold(&split, &[&[right, new]]);
}

/// Three columns of equal width.
fn three() -> (GridModel, [SlotId; 3]) {
    let mut grid = GridModel::new();
    let a = grid.active();
    let b = grid.split(a, Split::Right).unwrap_or(a);
    let c = grid.split(b, Split::Right).unwrap_or(a);
    (grid, [a, b, c])
}

#[test]
fn a_close_folds_into_the_boundary_between_the_neighbours_or_the_outer_edge() {
    for closed in 0..3 {
        let (mut grid, ids) = three();
        let close = moving(&mut grid, None, (), |g| {
            g.close(ids[closed]);
        });
        let end = close.frame(1.0, 1.0, GAP);
        let folded = at(&end, ids[closed]);
        assert_eq!(folded.w, -GAP);
        match closed {
            0 => assert_eq!(folded.x, 0.0),
            _ => {
                let left = at(&end, ids[closed - 1]);
                assert!((folded.x - (left.x + left.w + GAP)).abs() < 0.01);
            }
        }
        assert_eq!(end.iter().find(|s| s.id == ids[closed]).map(|s| s.alpha), Some(0.0));
        gaps_hold(&close, &[&[ids[0]], &[ids[1]], &[ids[2]]]);
    }
}

#[test]
fn a_closed_row_folds_into_its_column() {
    let mut grid = GridModel::new();
    let top = grid.active();
    let bottom = grid.split(top, Split::Down).unwrap_or(top);
    let close = moving(&mut grid, None, (), |g| {
        g.close(top);
    });
    let end = close.frame(1.0, 1.0, GAP);
    assert_eq!(at(&end, top), rect(0.0, 0.0, W, -GAP));
    assert_eq!(at(&end, bottom), rect(0.0, 0.0, W, H));
    gaps_hold(&close, &[&[top, bottom]]);
}

#[test]
fn a_second_change_half_way_starts_from_what_is_drawn() {
    let (mut grid, [a, b, c]) = three();
    let mut first = moving(&mut grid, None, (), |g| {
        g.close(c);
    });
    first.drawn = first.frame(0.5, 0.5, GAP);
    let half = first.drawn.clone();
    let second = moving(&mut grid, Some(first), (), |g| {
        g.close(b);
    });
    let start = second.frame(0.0, 0.0, GAP);
    for id in [a, b, c] {
        assert_eq!(at(&start, id), at(&half, id));
        assert_eq!(start.iter().find(|s| s.id == id).map(|s| s.alpha), half.iter().find(|s| s.id == id).map(|s| s.alpha));
    }
    let end = second.frame(1.0, 1.0, GAP);
    assert_eq!(at(&end, a), rect(0.0, 0.0, W, H));
    // Both closed slots end at the right edge, the first one following its neighbour's fold.
    for id in [b, c] {
        assert_eq!((at(&end, id).x, at(&end, id).w), (W + GAP, -GAP));
    }
}

#[test]
fn the_gate_or_another_layout_drops_what_a_closed_slot_kept() {
    let kept = Rc::new(());
    for gated in [true, false] {
        let (mut grid, [_, _, c]) = three();
        let close = moving(&mut grid, None, Rc::clone(&kept), |g| {
            g.close(c);
        });
        let layout = stand(&grid);
        let mut held = Some(close);
        assert!(current(&mut held, false, &layout).is_some());
        assert_eq!(Rc::strong_count(&kept), 2, "only the closed slot keeps anything");
        let other = Stand::of(grid.columns(), None, W - 100.0, H, GAP, 1.0);
        assert!(current(&mut held, gated, if gated { &layout } else { &other }).is_none());
        assert_eq!(Rc::strong_count(&kept), 1);
    }
}

#[test]
fn only_a_new_or_closed_slot_keeps_its_height_and_a_new_one_keeps_it_through_a_second_change() {
    let mut grid = GridModel::new();
    let first = grid.active();
    let split = moving(&mut grid, None, (), |g| {
        g.split(first, Split::Down);
    });
    let second = grid.active();
    let keeps = |m: &Moving<(), ()>, id| m.pieces.iter().find(|p| p.id == id).map(Piece::keeps_height);
    assert_eq!((keeps(&split, first), keeps(&split, second)), (Some(false), Some(true)));
    let again = moving(&mut grid, Some(split), (), |g| {
        g.split(first, Split::Right);
    });
    let third = grid.active();
    assert_eq!((keeps(&again, first), keeps(&again, second), keeps(&again, third)), (Some(false), Some(true), Some(true)));
    let closed = moving(&mut grid, Some(again), (), |g| {
        g.close(third);
    });
    assert_eq!((keeps(&closed, third), keeps(&closed, first)), (Some(true), Some(false)));
}

#[test]
fn a_maximized_slot_grows_over_the_others_which_fade_where_they_are() {
    let (mut grid, [a, b, c]) = three();
    let grow = moving(&mut grid, None, (), |g| {
        g.toggle_maximize(b);
    });
    let (start, end) = (grow.frame(0.0, 0.0, GAP), grow.frame(1.0, 1.0, GAP));
    assert_eq!(at(&end, b), rect(0.0, 0.0, W, H));
    for id in [a, c] {
        assert_eq!(at(&end, id), at(&start, id));
        assert_eq!((alpha(&start, id), alpha(&end, id)), (Some(1.0), Some(0.0)));
    }
    assert_eq!(end.last().map(|s| s.id), Some(b), "the grown slot is drawn over the others");
    let veiled = |m: &Moving<(), ()>| m.pieces.iter().filter(|p| p.veiled).map(|p| p.id).collect::<Vec<_>>();
    assert_eq!(veiled(&grow), [a, c]);

    let back = moving(&mut grid, None, (), |g| {
        g.toggle_maximize(b);
    });
    let (start, end) = (back.frame(0.0, 0.0, GAP), back.frame(1.0, 1.0, GAP));
    assert_eq!(at(&start, b), rect(0.0, 0.0, W, H));
    assert_eq!(at(&end, b), slot_rects(grid.columns(), W, H, GAP, 1.0)[1].1);
    for id in [a, c] {
        assert_eq!((alpha(&start, id), alpha(&end, id)), (Some(0.0), Some(1.0)));
    }
    assert_eq!(veiled(&back), [a, c]);
}

#[test]
fn a_preset_folds_the_slots_it_drops_and_grows_the_ones_it_adds() {
    for (preset, dropped, added) in [(Preset::TwoUp, 1, 0), (Preset::TwoByTwo, 0, 1)] {
        let (mut grid, before) = three();
        let change = moving(&mut grid, None, (), |g| g.apply_preset(preset));
        let after: Vec<SlotId> = grid.slots().iter().map(|s| s.id).collect();
        let (start, end) = (change.frame(0.0, 0.0, GAP), change.frame(1.0, 1.0, GAP));
        for (id, target) in slot_rects(grid.columns(), W, H, GAP, 1.0) {
            assert_eq!((at(&end, id), alpha(&end, id)), (target, Some(1.0)));
        }
        let gone: Vec<SlotId> = before.into_iter().filter(|id| !after.contains(id)).collect();
        let new: Vec<SlotId> = after.iter().copied().filter(|id| !before.contains(id)).collect();
        assert_eq!((gone.len(), new.len()), (dropped, added));
        for id in gone {
            assert_eq!((at(&end, id).w, alpha(&end, id)), (-GAP, Some(0.0)));
        }
        for id in new {
            assert_eq!((at(&start, id).h, alpha(&start, id)), (-GAP, Some(0.0)));
        }
    }
}

#[test]
fn a_move_across_columns_takes_the_moved_slot_over_the_one_it_swaps_with() {
    let (mut grid, [a, b, _]) = three();
    grid.focus(a);
    let from = stand(&grid);
    let across = moving(&mut grid, None, (), |g| {
        g.move_slot(a, Direction::Right);
    });
    let (start, end) = (across.frame(0.0, 0.0, GAP), across.frame(1.0, 1.0, GAP));
    assert_eq!(at(&start, a), from.rects[0].1);
    assert_eq!((at(&end, a), at(&end, b)), (from.rects[1].1, from.rects[0].1));
    assert_eq!(across.frame(0.5, 0.5, GAP).last().map(|s| s.id), Some(a));
}

#[test]
fn a_maximize_half_way_turns_round_from_what_is_drawn() {
    let (mut grid, [a, b, c]) = three();
    let mut grow = moving(&mut grid, None, (), |g| {
        g.toggle_maximize(b);
    });
    grow.drawn = grow.frame(0.5, 0.5, GAP);
    let half = grow.drawn.clone();
    let back = moving(&mut grid, Some(grow), (), |g| {
        g.toggle_maximize(b);
    });
    let start = back.frame(0.0, 0.0, GAP);
    for id in [a, b, c] {
        assert_eq!((at(&start, id), alpha(&start, id)), (at(&half, id), alpha(&half, id)));
    }
    assert!(back.pieces.iter().all(|p| p.veiled == (p.id != b)));
}

#[test]
fn the_gate_drops_every_piece_of_a_maximize_and_of_a_close() {
    let kept = Rc::new(());
    let (mut grid, [_, b, c]) = three();
    let close = moving(&mut grid, None, Rc::clone(&kept), |g| {
        g.close(c);
    });
    let grow = moving(&mut grid, Some(close), Rc::clone(&kept), |g| {
        g.toggle_maximize(b);
    });
    assert_eq!((grow.pieces.len(), Rc::strong_count(&kept)), (3, 2), "the closed slot is still on its way");
    let layout = stand(&grid);
    let mut held = Some(grow);
    assert!(current(&mut held, true, &layout).is_none() && held.is_none());
    assert_eq!(Rc::strong_count(&kept), 1);
}

#[test]
fn a_reading_column_goes_from_where_it_stood_to_where_it_ends() {
    let column = Some(800.0);
    // Where the rows start on screen: the body's place and the margin it was laid out with.
    let rows = |now: f32, laid: f32| body_left(now, laid, column) + ((laid - 800.0) / 2.0).max(0.0);
    for (from, to) in [(1000.0, 500.0), (500.0, 1000.0), (1400.0, 1000.0), (700.0, 500.0)] {
        assert_eq!(rows(from, to), rows(from, from), "no jump on the first frame of {from} to {to}");
        assert_eq!(body_left(to, to, column), 0.0);
        let way: Vec<f32> = (0..=10).map(|i| rows(from + (to - from) * i as f32 / 10.0, to)).collect();
        assert!(way.is_sorted() || way.iter().rev().is_sorted(), "one way only: {way:?}");
        assert!(way.iter().all(|left| *left >= 0.0), "no line loses its start: {way:?}");
    }
}

#[test]
fn a_body_that_fills_its_width_is_centred_and_never_starts_left_of_the_room() {
    assert_eq!(body_left(1200.0, 1000.0, None), 100.0);
    assert_eq!(body_left(500.0, 1000.0, None), 0.0);
    // A column of no width is what stands in the middle: it stays there as the room grows too.
    assert_eq!(body_left(500.0, 1000.0, Some(0.0)), -250.0);
}

#[path = "grid_geometry_sidebar_tests.rs"]
mod sidebar;
