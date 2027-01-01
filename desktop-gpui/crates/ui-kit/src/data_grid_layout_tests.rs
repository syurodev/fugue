use super::*;

#[test]
fn widths_are_kept_in_range_and_offsets_add_up() {
    assert_eq!(clamp_width(3.0), COL_MIN);
    assert_eq!(clamp_width(10_000.0), COL_MAX);
    assert_eq!(clamp_width(100.4), 101.0);
    assert_eq!(offsets(&[100.0, 64.0, 80.0]), vec![0.0, 100.0, 164.0, 244.0]);
    assert_eq!(offsets(&[]), vec![0.0]);
}

#[test]
fn only_the_rows_in_view_are_named() {
    assert_eq!(visible_rows(0.0, 280.0, 28.0, 50_000), 0..10);
    // Half a row at each end counts.
    assert_eq!(visible_rows(14.0, 280.0, 28.0, 50_000), 0..11);
    assert_eq!(visible_rows(28.0 * 49_990.0, 280.0, 28.0, 50_000), 49_990..50_000);
    assert_eq!(visible_rows(0.0, 280.0, 28.0, 3), 0..3);
    assert_eq!(visible_rows(0.0, 0.0, 28.0, 3), 0..0);
    assert_eq!(visible_rows(0.0, 280.0, 28.0, 0), 0..0);
}

#[test]
fn only_the_columns_in_view_are_named() {
    let at = offsets(&[100.0; 100]);
    assert_eq!(visible_cols(&at, 1.0, 0.0, 250.0), 0..3);
    assert_eq!(visible_cols(&at, 1.0, 100.0, 200.0), 1..3);
    assert_eq!(visible_cols(&at, 1.0, 150.0, 200.0), 1..4);
    assert_eq!(visible_cols(&at, 1.0, 9_800.0, 400.0), 98..100);
    assert_eq!(visible_cols(&at, 2.0, 0.0, 250.0), 0..2);
    assert_eq!(visible_cols(&offsets(&[]), 1.0, 0.0, 250.0), 0..0);
}

#[test]
fn reveal_moves_the_least() {
    assert_eq!(reveal(100.0, 200.0, 150.0, 28.0), 100.0);
    assert_eq!(reveal(100.0, 200.0, 40.0, 28.0), 40.0);
    assert_eq!(reveal(100.0, 200.0, 300.0, 28.0), 128.0);
    assert_eq!(reveal(0.0, 100.0, 500.0, 300.0), 500.0, "the start of what does not fit");
}

#[test]
fn a_drag_scrolls_faster_the_farther_out_and_not_at_all_inside() {
    assert_eq!(auto_step(0.0), 0.0);
    assert_eq!(auto_step(1.0), 4.0);
    assert_eq!(auto_step(-40.0), -20.0);
    assert_eq!(auto_step(10_000.0), 80.0);
}

fn geometry() -> Geometry {
    Geometry { width: 400.0, height: 300.0, header_h: 30.0, row_h: 20.0, number_w: 50.0, foot_h: 10.0 }
}

#[test]
fn a_point_is_read_by_where_it_falls() {
    let (g, at) = (geometry(), offsets(&[100.0, 100.0, 100.0]));
    let hit = |x, y| g.hit(&at, &[], 1.0, (0.0, 0.0), 1_000, (x, y));
    assert_eq!(hit(10.0, 10.0), Hit::Corner);
    assert_eq!(hit(10.0, 51.0), Hit::RowNumber(1));
    assert_eq!(hit(60.0, 31.0), Hit::Cell(0, 0));
    assert_eq!(hit(151.0, 71.0), Hit::Cell(2, 1));
    assert_eq!(hit(60.0, 10.0), Hit::Header(0));
    // The sort mark stands at the right of the header.
    assert_eq!(hit(150.0 - SORT_W + 1.0, 10.0), Hit::Sort(0));
    assert_eq!(hit(147.0, 10.0), Hit::Edge(0));
    assert_eq!(hit(153.0, 10.0), Hit::Edge(0));
    assert_eq!(hit(350.0, 10.0), Hit::Edge(2), "also just past the last column");
    assert_eq!(hit(380.0, 10.0), Hit::Nothing);
    assert_eq!(hit(380.0, 40.0), Hit::Nothing);
    assert_eq!(hit(-1.0, 40.0), Hit::Nothing);
    assert_eq!(hit(60.0, 295.0), Hit::Nothing, "the strip under the rows");
    assert_eq!(g.hit(&at, &[], 1.0, (0.0, 0.0), 2, (60.0, 90.0)), Hit::Nothing, "below the last row");
    assert_eq!(g.hit(&at, &[], 1.0, (100.0, 40.0), 1_000, (60.0, 31.0)), Hit::Cell(2, 1), "scrolled");
    // A column of numbers has its mark at the left, and its edge as any other.
    let numbers = [false, true, false];
    let hit = |x| g.hit(&at, &numbers, 1.0, (0.0, 0.0), 1_000, (x, 10.0));
    assert_eq!((hit(156.0), hit(240.0), hit(247.0)), (Hit::Sort(1), Hit::Header(1), Hit::Edge(1)));
}

#[test]
fn a_drag_outside_takes_the_cell_at_the_edge() {
    let (g, at) = (geometry(), offsets(&[100.0; 10]));
    assert_eq!(g.nearest(&at, 1.0, (0.0, 0.0), 1_000, -50.0, -50.0), (0, 0));
    assert_eq!(g.nearest(&at, 1.0, (0.0, 0.0), 1_000, 900.0, 900.0), (12, 3));
    assert_eq!(g.nearest(&at, 1.0, (0.0, 0.0), 2, 900.0, 900.0), (1, 3));
    assert_eq!(g.past(200.0, 100.0), (0.0, 0.0));
    assert_eq!(g.past(30.0, 310.0), (-20.0, 20.0));
}

#[test]
fn a_far_row_is_told_from_the_next_one() {
    let (g, at) = (geometry(), offsets(&[100.0]));
    // Row 4,999,999 of rows 20 px high starts at 99,999,980: an `f32` steps by eight there.
    let scroll = (0.0, 99_999_980.0 - 100.0);
    assert_eq!(g.hit(&at, &[], 1.0, scroll, 5_000_000, (60.0, 30.0 + 99.5)), Hit::Cell(4_999_998, 0));
    assert_eq!(g.hit(&at, &[], 1.0, scroll, 5_000_000, (60.0, 30.0 + 100.5)), Hit::Cell(4_999_999, 0));
    assert_eq!(visible_rows(99_999_980.0, 20.0, 20.0, 5_000_000), 4_999_999..5_000_000);
}
