//! The sidebar's room in the movement of the grid (FUG-639).

use super::*;

/// Room a sidebar and its gap take from the grid.
const ROOM: f32 = 264.0;

fn beside(grid: &GridModel, room: f32) -> Stand {
    Stand::of(grid.columns(), grid.maximized(), W - room, H, GAP, 1.0).beside(room)
}

/// The movement of one change that takes the sidebar from `from` of room to `to`, over `previous` when one is on its way.
fn with_sidebar(
    grid: &mut GridModel,
    previous: Option<Moving<(), ()>>,
    (from, to): (f32, f32),
    operation: impl FnOnce(&mut GridModel),
) -> Moving<(), ()> {
    let (before, before_stand) = (grid.columns().to_vec(), beside(grid, from));
    let keep = before_stand.rects.iter().map(|(id, _)| (*id, ())).collect();
    operation(grid);
    let (after, after_stand, lead) = (grid.columns(), beside(grid, to), grid.active());
    let change = Change { before: &before, before_stand: &before_stand, after, after_stand, gap: GAP, lead };
    Moving::new((), previous, change, keep)
}

/// Draws `moving` half-way, as its last frame.
fn half_way(moving: &mut Moving<(), ()>) {
    moving.drawn = moving.frame(0.5, 0.5, GAP);
    moving.side_drawn = moving.side(0.5, 0.5);
}

fn right_edge(shown: &[Shown]) -> f32 {
    shown.iter().map(|s| s.rect.x + s.rect.w).fold(0.0, f32::max)
}

#[test]
fn a_sidebar_takes_and_gives_the_room_of_every_slot_in_one_movement() {
    for (from, to) in [(0.0, ROOM), (ROOM, 0.0)] {
        let (mut grid, [a, b, c]) = three();
        let slide = with_sidebar(&mut grid, None, (from, to), |_| {});
        assert_eq!(slide.side(0.0, 0.0), Side { left: from, alpha: if from > 0.0 { 1.0 } else { 0.0 } });
        assert_eq!(slide.side(1.0, 1.0), Side { left: to, alpha: if to > 0.0 { 1.0 } else { 0.0 } });
        for step in 0..=10 {
            let t = step as f32 / 10.0;
            let (shown, side) = (slide.frame(t, t, GAP), slide.side(t, t));
            // The first slot starts where the sidebar's room ends, and the grid's right edge never moves.
            assert!((at(&shown, a).x - side.left).abs() < 0.01, "step {step}: {shown:?} {side:?}");
            assert!((right_edge(&shown) - W).abs() < 0.01, "step {step}: {shown:?}");
        }
        gaps_hold(&slide, &[&[a], &[b], &[c]]);
    }
}

#[test]
fn a_second_press_half_way_turns_the_sidebar_round_from_where_it_is_drawn() {
    let (mut grid, [a, b, c]) = three();
    let mut leaving = with_sidebar(&mut grid, None, (ROOM, 0.0), |_| {});
    half_way(&mut leaving);
    let (drawn, side) = (leaving.drawn.clone(), leaving.side_drawn);
    assert_eq!(side, Side { left: ROOM / 2.0, alpha: 0.5 });
    let back = with_sidebar(&mut grid, Some(leaving), (0.0, ROOM), |_| {});
    assert_eq!(back.side(0.0, 0.0), side);
    let start = back.frame(0.0, 0.0, GAP);
    for id in [a, b, c] {
        assert_eq!(at(&start, id), at(&drawn, id));
    }
    assert_eq!(back.side(1.0, 1.0), Side { left: ROOM, alpha: 1.0 });
}

#[test]
fn a_split_while_the_sidebar_moves_takes_both_on_from_where_they_are() {
    let mut grid = GridModel::new();
    let first = grid.active();
    let mut leaving = with_sidebar(&mut grid, None, (ROOM, 0.0), |_| {});
    half_way(&mut leaving);
    let (drawn, side) = (at(&leaving.drawn, first), leaving.side_drawn);
    let split = with_sidebar(&mut grid, Some(leaving), (0.0, 0.0), |g| {
        g.split(first, Split::Right);
    });
    let new = grid.active();
    assert_eq!(split.side(0.0, 0.0), side);
    assert_eq!(at(&split.frame(0.0, 0.0, GAP), first), drawn);
    let end = split.frame(1.0, 1.0, GAP);
    assert_eq!(split.side(1.0, 1.0), Side { left: 0.0, alpha: 0.0 });
    assert_eq!((at(&end, first).x, right_edge(&end)), (0.0, W));
    gaps_hold(&split, &[&[first], &[new]]);
}

#[test]
fn a_slot_still_folding_goes_on_folding_as_the_sidebar_leaves() {
    let (mut grid, [a, b, c]) = three();
    let mut close = with_sidebar(&mut grid, None, (ROOM, ROOM), |g| {
        g.close(a);
    });
    // The outer edge it folds into is where the grid starts, beside the sidebar.
    assert_eq!(at(&close.frame(1.0, 1.0, GAP), a).x, ROOM);
    half_way(&mut close);
    let drawn = close.drawn.clone();
    let hide = with_sidebar(&mut grid, Some(close), (ROOM, 0.0), |_| {});
    let (start, end) = (hide.frame(0.0, 0.0, GAP), hide.frame(1.0, 1.0, GAP));
    for id in [a, b, c] {
        assert_eq!(at(&start, id), at(&drawn, id));
    }
    assert_eq!((at(&end, a).x, at(&end, a).w, alpha(&end, a)), (0.0, -GAP, Some(0.0)));
    assert_eq!(at(&end, b).x, 0.0);
}

#[test]
fn a_maximized_slot_takes_the_room_the_sidebar_gives() {
    let (mut grid, [_, b, _]) = three();
    grid.toggle_maximize(b);
    let hide = with_sidebar(&mut grid, None, (ROOM, 0.0), |_| {});
    assert_eq!(at(&hide.frame(0.0, 0.0, GAP), b), rect(ROOM, 0.0, W - ROOM, H));
    assert_eq!(at(&hide.frame(1.0, 1.0, GAP), b), rect(0.0, 0.0, W, H));
}
