use std::rc::Rc;

use fugue_store::{GridModel, Split};

use super::*;

const W: f32 = 1004.0;
const H: f32 = 604.0;
const GAP: f32 = 4.0;

fn rects(grid: &GridModel) -> Layout {
    slot_rects(grid.columns(), W, H, GAP, 1.0)
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

/// The movement of one operation on `grid`, taken over from `previous`, with `kept` cloned for every slot.
fn moving<K: Clone>(
    grid: &mut GridModel,
    previous: Option<Moving<(), K>>,
    kept: K,
    operation: impl FnOnce(&mut GridModel),
) -> Moving<(), K> {
    let (before, before_rects) = (grid.columns().to_vec(), rects(grid));
    let keep = before_rects.iter().map(|(id, _)| (*id, kept.clone())).collect();
    operation(grid);
    let change = Change { before: &before, before_rects: &before_rects, after: grid.columns(), after_rects: rects(grid), gap: GAP };
    Moving::new((), previous, change, keep)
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
        let layout = rects(&grid);
        let mut held = Some(close);
        assert!(current(&mut held, false, &layout).is_some());
        assert_eq!(Rc::strong_count(&kept), 2, "only the closed slot keeps anything");
        let other = slot_rects(grid.columns(), W - 100.0, H, GAP, 1.0);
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
fn a_body_starts_left_of_its_frame_only_by_its_empty_margin() {
    assert_eq!(body_left(1200.0, 1000.0, 0.0), 100.0);
    assert_eq!(body_left(500.0, 1000.0, 0.0), 0.0);
    assert_eq!(body_left(900.0, 1000.0, 90.0), -50.0);
    assert_eq!(body_left(500.0, 1000.0, 90.0), -90.0);
}
