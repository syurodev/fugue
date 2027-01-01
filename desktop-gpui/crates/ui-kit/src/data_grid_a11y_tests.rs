//! What a screen reader gets from the drawn grid.

use super::*;

/// The tree of the last frame.
fn tree(bench: &mut Bench) -> serde_json::Value {
    let json = bench.cx.update(|window, _| window.debug_a11y_tree_json()).unwrap();
    serde_json::from_str(&json).unwrap()
}

/// The nodes of the last frame: role, label and the rest of what is said.
fn nodes(bench: &mut Bench) -> Vec<serde_json::Value> {
    tree(bench)["nodes"].as_object().unwrap().values().map(|node| node["aria"].clone()).collect()
}

fn listening(bench: &mut Bench) {
    bench.cx.simulate_accessibility_activation();
    bench.frame();
}

/// The labels of the nodes of `role`.
fn labels(bench: &mut Bench, role: &str) -> Vec<String> {
    nodes(bench).iter().filter(|n| n["role"] == role).filter_map(|n| n["label"].as_str().map(str::to_owned)).collect()
}

#[gpui::test]
fn a_screen_reader_gets_the_table_its_rows_and_what_the_cells_say(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page { rows: 40, cols: 4, ..Page::default() });
    let at = bench.cell(0, 2);
    bench.click(at, Modifiers::default());
    listening(&mut bench);
    let nodes = nodes(&mut bench);
    let of = |role: &str| nodes.iter().filter(|n| n["role"] == role).collect::<Vec<_>>();
    let grid = of("Grid");
    assert_eq!((grid.len(), &grid[0]["label"]), (1, &"Made-up rows".into()));
    assert_eq!((&grid[0]["row_count"], &grid[0]["column_count"]), (&41.into(), &5.into()), "{:?}", grid[0]);
    let heads: Vec<&str> = of("ColumnHeader").iter().filter_map(|n| n["label"].as_str()).collect();
    assert!(heads.contains(&"column, text, sorted descending") && heads.contains(&"Row number"), "{heads:?}");
    let cells: Vec<&str> = of("GridCell").iter().filter_map(|n| n["label"].as_str()).collect();
    assert!(cells.contains(&"null value") && cells.contains(&"NULL"), "the missing value and the text: {cells:?}");
    assert!(cells.contains(&"a\u{21B5}b") && cells.contains(&"3:3"), "{cells:?}");
    assert!(of("Row").len() > 5 && of("RowHeader").len() > 5);
    assert!(of("Button").iter().any(|n| n["label"] == "Sort by column"));
}

#[gpui::test]
fn the_cell_the_keyboard_stands_on_is_the_active_descendant(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page { rows: 40, cols: 4, ..Page::default() });
    let at = bench.cell(1, 1);
    bench.click(at, Modifiers::default());
    listening(&mut bench);
    let active = |bench: &mut Bench| {
        let tree = tree(bench);
        let id = &tree["active_descendant_focus"];
        let id = id.as_str().map_or_else(|| id.to_string(), str::to_owned);
        tree["nodes"][&id]["aria"].clone()
    };
    let node = active(&mut bench);
    assert_eq!((&node["role"], &node["label"]), (&"GridCell".into(), &"1:1".into()), "{node:?}");
    bench.keys("down right");
    assert_eq!(active(&mut bench)["label"], "2:2");
    bench.keys("ctrl-space");
    assert_eq!(active(&mut bench)["role"], "ColumnHeader");
}

#[gpui::test]
fn each_state_is_said(cx: &mut TestAppContext) {
    let mut bench = open(cx, Page { rows: 0, status: GridStatus::Loading, ..Page::default() });
    listening(&mut bench);
    assert_eq!(labels(&mut bench, "Status"), ["Loading rows"]);
    // A further page asked for before there is a row is still the first load.
    bench.change(|page| page.status = GridStatus::LoadingMore);
    assert_eq!(labels(&mut bench, "Status"), ["Loading rows"]);
    bench.change(|page| page.status = GridStatus::Ready);
    assert_eq!(labels(&mut bench, "Status"), ["No rows"]);
    bench.change(|page| page.status = GridStatus::Failed("The server did not answer".into()));
    assert_eq!(labels(&mut bench, "Alert"), ["Could not load rows: The server did not answer"]);
    bench.change(|page| {
        page.rows = 3;
        page.status = GridStatus::LoadingMore;
    });
    assert_eq!(labels(&mut bench, "Status"), ["Loading more rows"]);
    bench.change(|page| page.status = GridStatus::Loading);
    assert_eq!(labels(&mut bench, "Status"), ["Loading rows"], "a load with rows on show has its line");
    bench.change(|page| page.status = GridStatus::Failed("The server did not answer".into()));
    assert_eq!(labels(&mut bench, "Alert"), ["The server did not answer"]);
    bench.change(|page| page.status = GridStatus::FailedMore("The next page did not come".into()));
    assert_eq!(labels(&mut bench, "Alert"), ["The next page did not come"]);
    // A message is written as a cell is, and no longer.
    bench.change(|page| page.status = GridStatus::FailedMore(format!("a\nb\u{202E}{}", "x".repeat(400)).into()));
    let said = labels(&mut bench, "Alert").remove(0);
    assert!(said.starts_with("a\u{21B5}b<U+202E>xxx") && said.ends_with("x\u{2026}") && said.chars().count() < 320, "{said}");
    bench.change(|page| {
        page.rows = 0;
        page.status = GridStatus::Failed("two\nlines".into());
    });
    assert_eq!(labels(&mut bench, "Alert"), ["Could not load rows: two\u{21B5}lines"]);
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
