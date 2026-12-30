use super::*;

fn tab(path: &str) -> CodeTab {
    CodeTab { path: path.to_owned(), ..CodeTab::default() }
}

fn paths(state: &CodeState) -> Vec<&str> {
    state.tabs().map(|tab| tab.path.as_str()).collect()
}

fn in_view(state: &CodeState) -> &str {
    state.active().map_or("", |(_, tab)| tab.path.as_str())
}

#[test]
fn a_file_has_one_tab_which_takes_the_new_lines_and_keeps_its_place() {
    let mut state = CodeState::default();
    state.open("w1", CodeTab { line: Some(3), ..tab("a.rs") });
    state.set_scroll(40);
    state.open("w1", tab("b.rs"));
    state.open("w1", CodeTab { session_id: Some("s1".to_owned()), ..tab("a.rs") });
    assert_eq!(paths(&state), ["a.rs", "b.rs"]);
    let (_, a) = state.active().unwrap();
    assert_eq!((a.path.as_str(), a.line, a.scroll, a.session_id.as_deref()), ("a.rs", Some(3), 40, Some("s1")));
    state.open("w1", CodeTab { line: Some(9), ..tab("a.rs") });
    assert_eq!(state.active().unwrap().1.line, Some(9));
    state.open("w1", CodeTab { root: "lib".to_owned(), ..tab("a.rs") });
    assert_eq!(paths(&state).len(), 3, "the same path in another root is another file");
}

#[test]
fn each_workspace_has_its_own_tabs() {
    let mut state = CodeState::default();
    state.open("w1", tab("a"));
    state.open("w2", tab("b"));
    assert_eq!((state.shown(), paths(&state)), (Some("w2"), vec!["b"]));
    state.show("w1");
    assert_eq!(paths(&state), ["a"]);
    state.forget("w1");
    assert_eq!((state.shown(), paths(&state)), (Some("w2"), vec!["b"]));
    state.forget("w2");
    assert_eq!(state.shown(), None);
}

#[test]
fn closing_keeps_the_tab_in_view_or_takes_its_neighbour() {
    let mut state = CodeState::default();
    for path in ["a", "b", "c"] {
        state.open("w1", tab(path));
    }
    state.activate(1);
    state.close(0);
    assert_eq!(in_view(&state), "b");
    state.close(0);
    assert_eq!(in_view(&state), "c");
    state.close(0);
    assert_eq!((state.shown(), state.active().is_none(), state.tabs().len()), (Some("w1"), true, 0));
}

#[test]
fn the_tab_unused_longest_goes_when_a_workspace_is_full() {
    let mut state = CodeState::default();
    for n in 0..MAX_CODE_TABS {
        state.open("w1", tab(&format!("f{n}")));
    }
    state.activate(0);
    state.open("w1", tab("new"));
    assert_eq!(state.tabs().len(), MAX_CODE_TABS);
    assert_eq!(in_view(&state), "new");
    assert!(paths(&state).contains(&"f0") && !paths(&state).contains(&"f1"));
}

#[test]
fn a_document_too_large_loses_the_workspaces_used_longest_ago_first() {
    let mut state = CodeState::default();
    for (workspace, path) in [("old", "a"), ("old", "b"), ("new", "c"), ("shown", "d"), ("shown", "e")] {
        state.open(workspace, tab(path));
    }
    let mut left = Vec::new();
    while state.shrink() {
        let count = |id: &str| state.shelves.get(id).map(|shelf| shelf.tabs.len());
        left.push((count("old"), count("new"), count("shown")));
    }
    assert_eq!(
        left,
        [(Some(1), Some(1), Some(2)), (None, Some(1), Some(2)), (None, None, Some(2)), (None, None, Some(1)), (None, None, Some(0)),]
    );
}

#[test]
fn a_stored_state_is_read_back_and_what_is_out_of_bounds_is_left_out() {
    let mut state = CodeState::default();
    state.open("w1", CodeTab { root: "r".to_owned(), line: Some(2), line_end: Some(4), source: true, ..tab("a.md") });
    state.open("w2", CodeTab { session_id: Some("s1".to_owned()), ..tab("/etc/hosts") });
    state.set_scroll(7);
    let stored = state.to_value().unwrap();
    assert!(CodeState::from_value(&stored) == state);
    let hostile = json!({"shown": "none", "workspaces": [
        {"id": "bad id"},
        {"id": "w", "active": 99, "used": u64::MAX, "tabs": [{"path": ""}, {"path": "a\n"}, {"path": "ok"}, {"path": "ok"}, {"path": 3}]},
    ]});
    let mut read = CodeState::from_value(&hostile);
    assert_eq!(read.shown(), None);
    read.show("w");
    assert_eq!((paths(&read), in_view(&read)), (vec!["ok"], "ok"));
    assert!(CodeState::from_value(&json!(3)).to_value().is_none());
}

#[test]
fn a_value_out_of_bounds_is_not_opened_and_no_path_is_printed() {
    let mut state = CodeState::default();
    assert!(!state.open("w1", tab("")));
    assert!(!state.open("not an id", tab("a")));
    assert!(state.open("w1", tab("secret-name")));
    assert!(!format!("{state:?} {:?}", state.active()).contains("secret"));
}

#[test]
fn a_moved_tab_leaves_the_tab_in_view_in_view() {
    let mut state = CodeState::default();
    for path in ["a", "b", "c"] {
        state.open("w1", tab(path));
    }
    state.activate(1);
    for (from, to, want) in [(0, 2, ["b", "c", "a"]), (2, 0, ["a", "b", "c"]), (1, 2, ["a", "c", "b"]), (9, 0, ["a", "c", "b"])] {
        state.move_tab(from, to);
        assert_eq!((paths(&state), in_view(&state)), (want.to_vec(), "b"));
    }
}

#[test]
fn a_click_that_names_a_line_puts_it_a_little_under_the_top() {
    let mut state = CodeState::default();
    let at = |line| CodeTab { line, ..tab("a") };
    state.open("w1", at(Some(40)));
    assert_eq!(state.active().unwrap().1.scroll, 36);
    // A click with no line leaves the person where they were.
    state.set_scroll(90);
    state.open("w1", at(None));
    assert_eq!(state.active().unwrap().1.scroll, 90);
    state.open("w1", at(Some(2)));
    assert_eq!(state.active().unwrap().1.scroll, 0);
}
