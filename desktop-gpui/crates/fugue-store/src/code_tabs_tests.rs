use super::*;
use serde_json::json;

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
    assert_eq!(state.active().unwrap().1.scroll, 35);
    // A click with no line leaves the person where they were.
    state.set_scroll(90);
    state.open("w1", at(None));
    assert_eq!(state.active().unwrap().1.scroll, 90);
    state.open("w1", at(Some(2)));
    assert_eq!(state.active().unwrap().1.scroll, 0);
}

#[test]
fn what_is_out_of_bounds_is_not_kept() {
    let mut state = CodeState::default();
    for bad in [
        CodeTab { path: String::new(), ..tab("a") },
        CodeTab { path: "a".repeat(4097), ..tab("a") },
        CodeTab { path: "a\nb".into(), ..tab("a") },
        CodeTab { root: "r".repeat(257), ..tab("a") },
        CodeTab { session_id: Some("../x".into()), ..tab("a") },
    ] {
        assert!(!state.open("w1", bad));
    }
    assert!(!state.open("bad id", tab("a")) && state.shown().is_none());
    for index in 0..25 {
        assert!(state.open("w1", tab(&index.to_string())));
    }
    assert_eq!(state.tabs().len(), MAX_CODE_TABS);
    for index in 0..70 {
        state.show(&format!("x{index}"));
    }
    assert!(state.shelves.len() <= MAX_CODE_WORKSPACES);
}

#[test]
fn the_whole_state_stays_inside_its_share_of_the_document() {
    let long = |index: usize| tab(&format!("/{}/{index}", "p".repeat(300)));
    let mut state = CodeState::default();
    for workspace in ["w1", "w2", "w3"] {
        for index in 0..MAX_CODE_TABS {
            state.open(workspace, long(index));
        }
    }
    assert!(state.bytes() <= CODE_BYTES);
    // The workspace in view keeps every tab; the one used longest ago paid first.
    assert_eq!(state.tabs().len(), MAX_CODE_TABS);
    assert!(state.shelves.get("w1").is_none_or(|w1| w1.tabs.len() < state.shelves["w2"].tabs.len()));
    let written = state.to_value().unwrap().to_string();
    assert!(written.len() <= CODE_BYTES + 256, "{}", written.len());
}

#[test]
fn a_shown_workspace_over_the_budget_is_written_without_its_oldest_tabs() {
    let long = |index: usize| tab(&format!("/{}/{index}", "p".repeat(4000)));
    let mut state = CodeState::default();
    for index in 0..MAX_CODE_TABS {
        state.open("w1", long(index));
    }
    state.activate(0);
    // Memory keeps them all; the document takes what fits, the one in view among it.
    assert_eq!(state.tabs().len(), MAX_CODE_TABS);
    let value = state.to_value().unwrap();
    assert!(value.to_string().len() <= CODE_BYTES + 256);
    let read = CodeState::from_value(&value);
    assert!(read.tabs().len() < MAX_CODE_TABS && read.active().unwrap().1.path == long(0).path);
}

#[test]
fn a_read_that_names_a_tab_joins_it_to_the_tab_of_that_file() {
    let mut state = CodeState::default();
    state.open("w1", tab("/repo/a"));
    state.name("w1", "", "/repo/a", ("app", "a"), true);
    assert_eq!(state.tabs().map(|tab| (tab.root.as_str(), tab.path.as_str())).collect::<Vec<_>>(), [("app", "a")]);
    state.open("w1", tab("b"));
    // The same file by another name, with a line: one tab, the newer line, in view.
    state.open("w1", CodeTab { line: Some(9), ..tab("./a") });
    state.name("w1", "", "./a", ("app", "a"), true);
    assert_eq!(paths(&state), ["a", "b"]);
    assert_eq!((in_view(&state), state.active().unwrap().1.line), ("a", Some(9)));
    // The next click by that name opens the tab at once.
    state.activate(1);
    state.open("w1", tab("./a"));
    assert_eq!(paths(&state), ["a", "b"]);
    // A link's own name is asked about again: where it leads may have changed.
    state.open("w1", tab("link"));
    state.name("w1", "", "link", ("app", "a"), false);
    state.open("w1", tab("link"));
    assert_eq!((paths(&state), in_view(&state)), (vec!["a", "b", "link"], "link"));
    state.close(2);
    state.activate(0);
    assert_eq!((paths(&state), in_view(&state)), (vec!["a", "b"], "a"));
}

#[test]
fn a_tab_pushed_out_comes_back_when_the_file_that_pushed_it_was_open() {
    let mut state = CodeState::default();
    for index in 0..MAX_CODE_TABS {
        state.open("w1", CodeTab { root: "app".to_owned(), ..tab(&format!("{index}")) });
    }
    // Another spelling of the second file, and of the first, which is the one that would give way.
    for (spelling, file) in [("/r/1", "1"), ("/r/0", "0")] {
        state.open("w1", tab(spelling));
        state.name("w1", "", spelling, ("app", file), true);
        assert_eq!((state.tabs().len(), in_view(&state)), (MAX_CODE_TABS, file));
        let all: Vec<&str> = paths(&state);
        assert!((0..MAX_CODE_TABS).all(|index| all.contains(&index.to_string().as_str())), "{all:?}");
    }
    // A file that was not open takes its place.
    state.open("w1", tab("/r/new"));
    state.name("w1", "", "/r/new", ("app", "new"), true);
    assert_eq!(state.tabs().len(), MAX_CODE_TABS);
}
