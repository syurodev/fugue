//! What the palette lists for a query, and what the vault gate keeps out of it (FUG-431), as plain tests.

use std::cell::Cell;

use super::*;

fn open() -> Facts {
    Facts {
        gated: false,
        live: true,
        sidebar_open: true,
        can_new_session: true,
        can_split_right: true,
        can_close: true,
        can_maximize: true,
        maximized: false,
    }
}

fn session(id: &str, title: &str, workspace: &str) -> QuickEntry {
    QuickEntry {
        target: QuickTarget::Session(id.into()),
        title: title.into(),
        workspace: workspace.into(),
        state: Some(RowState::Ready),
        status_line: "ready \u{b7} 2h".into(),
        sessions: None,
        found: false,
    }
}

fn workspace(id: &str, name: &str, sessions: usize) -> QuickEntry {
    QuickEntry {
        target: QuickTarget::Workspace(id.into()),
        title: name.into(),
        workspace: String::new(),
        state: None,
        status_line: String::new(),
        sessions: Some(sessions),
        found: false,
    }
}

fn entries() -> Vec<QuickEntry> {
    vec![
        workspace("w1", "fugue-harness", 2),
        workspace("w2", "hostd", 1),
        session("s1", "Window IPC", "fugue-harness"),
        session("s2", "App frame", "fugue-harness"),
        session("s3", "Token audit", "hostd"),
    ]
}

fn titles(listing: &Listing) -> Vec<&str> {
    listing.rows.iter().map(|r| r.title.as_str()).collect()
}

#[test]
fn an_empty_command_query_lists_everything_in_registry_order() {
    let listing = command_listing(&open(), "");
    assert_eq!(listing.rows.len(), 17);
    assert_eq!(listing.rows[0].title, "New session");
    assert_eq!(listing.notice, None);
}

#[test]
fn a_command_query_filters_and_highlights_the_title() {
    let listing = command_listing(&open(), "split");
    assert_eq!(titles(&listing), ["Split right"]);
    assert_eq!(listing.rows[0].positions, vec![0, 1, 2, 3, 4]);
    assert_eq!(listing.rows[0].pick, Pick::Command("split-right"));
}

#[test]
fn a_keyword_finds_a_command_without_highlighting_its_title() {
    let listing = command_listing(&open(), "fullscreen");
    assert_eq!(titles(&listing), ["Maximize slot"]);
    assert!(listing.rows[0].positions.is_empty());
}

#[test]
fn a_greyed_command_carries_its_reason_and_its_shortcut_hint() {
    let facts = Facts { live: false, ..open() };
    let listing = command_listing(&facts, "settings");
    assert_eq!(listing.rows[0].off, Some("Needs a connected host"));
    assert!(listing.rows[0].shortcut.is_some());
}

#[test]
fn locked_commands_list_only_the_appearance_commands_and_say_why() {
    let listing = command_listing(&Facts { gated: true, ..open() }, "");
    assert_eq!(titles(&listing), ["Toggle light/dark theme", "Zoom in", "Zoom out", "Actual size"]);
    assert_eq!(listing.notice, Some(LOCKED_COMMANDS_NOTICE));
    assert!(command_listing(&Facts { gated: true, ..open() }, "inbox").rows.is_empty(), "a gated command is not found by search either");
}

#[test]
fn quick_open_lists_workspaces_first_then_sessions() {
    let listing = quick_listing(false, entries, "");
    assert_eq!(titles(&listing), ["fugue-harness", "hostd", "Window IPC", "App frame", "Token audit"]);
    assert_eq!(listing.rows[0].detail, "2 sessions");
    assert_eq!(listing.rows[1].detail, "1 session");
    assert_eq!(listing.rows[2].detail, "fugue-harness");
    assert_eq!(listing.rows[2].pick, Pick::Session("s1".into()));
    assert_eq!(listing.rows[0].pick, Pick::Workspace("w1".into()));
}

#[test]
fn quick_open_matches_titles_and_workspace_names() {
    let by_title = quick_listing(false, entries, "tok");
    assert_eq!(titles(&by_title), ["Token audit"]);
    assert!(!by_title.rows[0].in_detail);
    let by_workspace = quick_listing(false, entries, "hostd");
    assert_eq!(titles(&by_workspace), ["hostd", "Token audit"], "the workspace itself first, then its session through its workspace name");
    assert!(by_workspace.rows[1].in_detail);
}

#[test]
fn a_locked_vault_never_reads_the_entries_and_lists_nothing() {
    let asked = Cell::new(false);
    let listing = quick_listing(
        true,
        || {
            asked.set(true);
            entries()
        },
        "",
    );
    assert!(!asked.get(), "the tree is not even read behind the gate");
    assert!(listing.rows.is_empty());
    assert_eq!(listing.total, 0);
    assert_eq!(listing.notice, Some(LOCKED_QUICK_OPEN_NOTICE));
    let searched = quick_listing(true, entries, "window");
    assert!(searched.rows.is_empty(), "a query does not get around the gate");
}

#[test]
fn a_long_session_list_is_capped_and_says_how_many_there_are() {
    let many: Vec<QuickEntry> = (0..3000).map(|i| session(&format!("s{i}"), &format!("Session {i}"), "w")).collect();
    let listing = quick_listing(false, || many.clone(), "sess");
    assert_eq!((listing.rows.len(), listing.total), (MAX_ROWS, 3000));
    assert_eq!(capped(&listing), Some((MAX_ROWS, 3000)));
    let narrow = quick_listing(false, || many.clone(), "session 2999");
    assert_eq!(narrow.rows[0].title, "Session 2999");
    assert_eq!(capped(&narrow), None);
}

/// The host reads all of a title and more than a title; the matcher the first 160 characters.
#[test]
fn what_the_host_found_stays_last_though_the_matcher_does_not_know_it() {
    let long = format!("{}needle", "x".repeat(160));
    let mut entries = vec![session("s1", &long, "w"), session("s2", "A needle", "w"), session("s3", "Other", "w")];
    assert_eq!(titles(&quick_listing(false, || entries.clone(), "needle")), ["A needle"]);
    entries[0].found = true;
    let listing = quick_listing(false, || entries, "needle");
    assert_eq!(titles(&listing), ["A needle", long.as_str()]);
}
