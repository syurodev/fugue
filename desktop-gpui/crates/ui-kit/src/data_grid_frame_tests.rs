//! What the drawn grid does around its body: the edges, the scrollbars, the states and the accessibility tree.

use super::*;

/// The edge's grab zone lies over the sort mark, and the mark moves with the edge: the release lands on it again.
#[gpui::test]
fn a_resize_that_starts_over_the_sort_mark_does_not_sort(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    let (left, width) = bench.column(0);
    let edge = bench.point(left + width - 2.0, 10.0);
    let to = bench.point(left + width + 60.0, 10.0);
    bench.took();
    bench.drag(edge, to);
    bench.release(to);
    assert_eq!(bench.column(0).1, width + 62.0);
    assert_eq!(bench.took(), []);
    // The mark still sorts on its own press afterwards.
    let sort = bench.point(left + width + 62.0 - 12.0, 10.0);
    bench.click(sort, Modifiers::default());
    assert_eq!(bench.took(), [GridEvent::Sort { col: 0 }]);
}

#[gpui::test]
fn a_press_on_a_scrollbar_selects_nothing(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    let g = bench.geometry();
    let thumb = bench.point(g.width - 5.0, g.header_h + 10.0);
    let down = bench.point(g.width - 5.0, g.header_h + 200.0);
    bench.drag(thumb, down);
    bench.release(down);
    assert!(bench.scroll().1 > 1_000.0, "{:?}", bench.scroll());
    assert_eq!(bench.rect(), None);
    let across = bench.point(g.number_w + 10.0, g.height - 5.0);
    let along = bench.point(g.number_w + 200.0, g.height - 5.0);
    bench.drag(across, along);
    bench.release(along);
    assert!(bench.scroll().0 > 300.0, "{:?}", bench.scroll());
    assert_eq!(bench.rect(), None);
}

#[gpui::test]
fn a_drag_past_the_edge_scrolls_until_it_is_let_go(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page::default());
    let from = bench.cell(1, 0);
    let below = bench.point(100.0, 460.0);
    bench.drag(from, below);
    for _ in 0..20 {
        bench.cx.executor().advance_clock(Duration::from_millis(16));
        bench.frame();
    }
    let reached = bench.rect().unwrap().0;
    assert!(reached.start == 1 && reached.end > 20 && bench.scroll().1 > 300.0, "{reached:?}");
    bench.release(below);
    let at = bench.scroll().1;
    bench.cx.executor().advance_clock(Duration::from_millis(500));
    bench.frame();
    assert_eq!(bench.scroll().1, at, "nothing scrolls once let go");
}

#[gpui::test]
fn the_states_without_rows_and_after_them(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page { rows: 0, status: GridStatus::Loading, ..Page::default() });
    assert!(bench.cx.debug_bounds("retry").is_none());
    assert!(!bench.took().contains(&GridEvent::NearEnd));
    bench.change(|page| page.status = GridStatus::Failed("The server did not answer".into()));
    assert!(bench.cx.debug_bounds("retry").is_some(), "the module's retry control");
    bench.change(|page| {
        page.rows = 30;
        page.status = GridStatus::Ready;
    });
    assert!(bench.cx.debug_bounds("retry").is_none());
    bench.change(|page| page.status = GridStatus::Failed("The next page did not come".into()));
    bench.wheel(0.0, 1e9);
    assert!(bench.cx.debug_bounds("retry").is_some(), "after the last row");
    let y = bench.row_y(29);
    assert!(y < bench.geometry().height - 30.0, "the line has its own room under the rows");
}

/// The nodes of the last frame: role, label and the rest of what is said.
fn nodes(bench: &mut Bench) -> Vec<serde_json::Value> {
    let json = bench.cx.update(|window, _| window.debug_a11y_tree_json()).unwrap();
    let tree: serde_json::Value = serde_json::from_str(&json).unwrap();
    tree["nodes"].as_object().unwrap().values().map(|node| node["aria"].clone()).collect()
}

#[gpui::test]
fn a_screen_reader_gets_the_table_its_rows_and_what_the_cells_say(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page { rows: 40, cols: 4, ..Page::default() });
    let at = bench.cell(0, 2);
    bench.click(at, Modifiers::default());
    bench.cx.simulate_accessibility_activation();
    bench.frame();
    let nodes = nodes(&mut bench);
    let of = |role: &str| nodes.iter().filter(|n| n["role"] == role).collect::<Vec<_>>();
    let grid = of("Grid");
    assert_eq!((grid.len(), &grid[0]["label"]), (1, &"Made-up rows".into()));
    assert_eq!((&grid[0]["row_count"], &grid[0]["column_count"]), (&41.into(), &5.into()), "{:?}", grid[0]);
    let heads: Vec<&str> = of("ColumnHeader").iter().filter_map(|n| n["label"].as_str()).collect();
    assert!(heads.contains(&"column, text, sorted descending") && heads.contains(&"Row number"), "{heads:?}");
    let cells: Vec<&str> = of("GridCell").iter().filter_map(|n| n["label"].as_str()).collect();
    assert!(cells.contains(&"NULL") && cells.contains(&"a\u{21B5}b") && cells.contains(&"3:3"), "{cells:?}");
    assert!(of("Row").len() > 5 && of("RowHeader").len() > 5);
    assert!(of("Button").iter().any(|n| n["label"] == "Sort by column"));
}
