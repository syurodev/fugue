//! A transcript's pull request rows (FUG-717): what is read for them, and which request a row's link names.

use fugue_hostlink::pb::transcript::{
    transcript_row_spec::Detail, TranscriptCodeChangeRow, TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec, TranscriptWorkGroup,
};
use fugue_hostlink::{
    Command, PullRequest, PullState, RowsCommand, RowsUpdate, RowsWindow, SessionPulls, SubagentRowsPage, SubagentsCommand,
    SubagentsUpdate, TreeCommand, TreeUpdate, Update,
};
use gpui::TestAppContext;

use super::pull_at;
use crate::session_panes_tests::{apply, linked, show, Linked};

fn pull(number: u32, state: PullState) -> PullRequest {
    PullRequest { repo: "Example-Org/demo_app".into(), number, state, ..Default::default() }
}

#[test]
fn a_link_names_a_request_only_by_its_address() {
    let pulls = [pull(1, PullState::Open), pull(12, PullState::Merged)];
    let at = |link: &str| pull_at(&pulls, link).map(|p| p.number);
    assert_eq!(at("https://github.com/Example-Org/demo_app/pull/12"), Some(12));
    assert_eq!(at("https://GitHub.com:443/example-org/Demo_App/pull/1/"), Some(1));
    for link in [
        "https://github.com/Example-Org/demo_app/pull/1?x=1#issuecomment-2",
        "https://github.com/Example-Org/demo_app/pull/1/files",
        "https://github.com/Example-Org/demo_app/pull/1/commits/abc",
    ] {
        assert_eq!(at(link), Some(1), "{link}");
    }
    for link in [
        "https://github.com:444/Example-Org/demo_app/pull/1",
        "https://:pw@github.com/Example-Org/demo_app/pull/1",
        "https://github.com/Example-Org/demo_app/issues/1",
        "http://github.com/Example-Org/demo_app/pull/1",
        "https://github.com.evil.example/Example-Org/demo_app/pull/1",
        "https://user@github.com/Example-Org/demo_app/pull/1",
        "https://github.com/Example-Org/demo_app/pull/2",
        "https://github.com/Example-Org/other/pull/1",
        "Opened pull request Example-Org/demo_app #1",
    ] {
        assert_eq!(at(link), None, "{link}");
    }
}

/// The session ids asked about since the last call.
fn asked(l: &mut Linked) -> Vec<String> {
    let mut out = Vec::new();
    while let Ok(command) = l.sent.try_recv() {
        if let Command::SessionTree(TreeCommand::Pulls { session_id, .. }) = command {
            out.push(session_id);
        }
    }
    out
}

/// The window of the first read a shown pane made, holding one row about a pull request or none.
fn window_of(l: &mut Linked, names_pull: bool, cx: &mut TestAppContext) {
    window_with(l, names_pull, false, false, cx);
}

/// A row and its item: about a pull request or not, hidden or not.
fn row_of(names_pull: bool, hidden: bool, grouped: bool) -> (TranscriptRowRecord, TranscriptRowItem) {
    let detail =
        names_pull.then(|| Detail::CodeChange(TranscriptCodeChangeRow { text: "Opened pull request".into(), ..Default::default() }));
    let spec = TranscriptRowSpec { detail, hidden, ..Default::default() };
    let item = TranscriptRowItem { item_id: "p".into(), revision: 1, sequence: 1, spec: Some(spec), message: None };
    let row = TranscriptRowRecord { key: "p".into(), r#type: "other".into(), item_id: "p".into(), ..Default::default() };
    let row = match grouped {
        true => {
            let group = TranscriptWorkGroup { item_ids: vec!["p".into()], ..Default::default() };
            TranscriptRowRecord { key: "w".into(), r#type: "work".into(), group: Some(group), ..Default::default() }
        }
        false => row,
    };
    (row, item)
}

fn window_with(l: &mut Linked, names_pull: bool, hidden: bool, grouped: bool, cx: &mut TestAppContext) {
    let (session_id, tag) = std::iter::from_fn(|| l.sent.try_recv().ok())
        .find_map(|command| match command {
            Command::Rows(RowsCommand::Read { session_id, tag, .. }) => Some((session_id, tag)),
            _ => None,
        })
        .unwrap_or_else(|| panic!("the pane reads its rows"));
    let (row, item) = row_of(names_pull, hidden, grouped);
    let window = RowsWindow {
        rows: vec![row],
        items: vec![item],
        has_more: false,
        next_before_sequence: 0,
        sequence: 2,
        start_sequence: 1,
        end_sequence: 2,
        partial_turn: false,
    };
    apply(l, Update::Rows(RowsUpdate::Window { session_id, tag, result: Ok(Box::new(window)) }), cx);
}

#[gpui::test]
fn a_shown_session_with_such_a_row_is_read_for_once_and_its_rows_get_the_state(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["a"], cx);
    window_of(&mut l, true, cx);
    assert_eq!(asked(&mut l), ["a"]);
    let answer = SessionPulls { pulls: vec![pull(1, PullState::Merged)], ..Default::default() };
    apply(&l, Update::Tree(TreeUpdate::Pulls { seq: 1, session_id: "a".into(), result: Ok(Box::new(answer)) }), cx);
    apply(&l, Update::Tree(TreeUpdate::Signal { workspaces: false, interaction: false }), cx);
    assert_eq!(asked(&mut l), Vec::<String>::new());
    let state = cx.update(|cx| {
        let pane = l.store.read(cx).pane("a").cloned().unwrap_or_else(|| panic!("a pane"));
        pane.transcript.read(cx).pull_at("https://github.com/example-org/demo_app/pull/1").map(|p| p.state)
    });
    assert_eq!(state, Some(PullState::Merged));
}

#[gpui::test]
fn a_session_with_no_such_row_is_not_read_for(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["a"], cx);
    window_of(&mut l, false, cx);
    assert_eq!(asked(&mut l), Vec::<String>::new());
}

#[gpui::test]
fn the_hosts_word_of_a_change_reads_again_and_a_session_no_longer_shown_is_forgotten(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["a"], cx);
    window_of(&mut l, true, cx);
    asked(&mut l);
    let answer = SessionPulls { pulls: vec![pull(1, PullState::Open)], ..Default::default() };
    apply(&l, Update::Tree(TreeUpdate::Pulls { seq: 1, session_id: "a".into(), result: Ok(Box::new(answer)) }), cx);
    apply(&l, Update::Tree(TreeUpdate::PullsChanged), cx);
    assert_eq!(asked(&mut l), ["a"]);
    show(&l, &[], cx);
    apply(&l, Update::Tree(TreeUpdate::PullsChanged), cx);
    assert_eq!(asked(&mut l), Vec::<String>::new());
    cx.update(|cx| assert!(l.store.read(cx).pulls.rows_answer("a").is_none()));
}

#[gpui::test]
fn a_new_state_tells_the_transcripts_watchers(cx: &mut TestAppContext) {
    let l = linked(cx);
    show(&l, &["a"], cx);
    let transcript = cx.update(|cx| l.store.read(cx).pane("a").cloned().unwrap_or_else(|| panic!("a pane"))).transcript;
    let told = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = told.clone();
    let _watch = cx.update(|cx| cx.observe(&transcript, move |_, _| count.set(count.get() + 1)));
    for _ in 0..2 {
        cx.update(|cx| transcript.update(cx, |t, cx| t.set_pulls(vec![pull(1, PullState::Open)], cx)));
        cx.run_until_parked();
    }
    assert_eq!(told.get(), 1, "once for news, not again for the same");
}

#[gpui::test]
fn a_row_inside_a_group_is_read_for_and_a_hidden_one_is_not(cx: &mut TestAppContext) {
    for (hidden, grouped, want) in [(false, true, vec!["a"]), (true, false, vec![]), (true, true, vec![])] {
        let mut l = linked(cx);
        show(&l, &["a"], cx);
        window_with(&mut l, true, hidden, grouped, cx);
        assert_eq!(asked(&mut l), want, "hidden {hidden}, grouped {grouped}");
    }
}

#[gpui::test]
fn a_runs_row_is_read_for_and_a_new_connection_forgets_the_read(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["a"], cx);
    let subagents = cx.update(|cx| l.store.read(cx).pane("a").cloned().unwrap_or_else(|| panic!("a pane"))).subagents;
    cx.update(|cx| subagents.update(cx, |s, cx| s.open_run("r".into(), cx)));
    let (session_id, subagent_item_id, before_sequence, tag) = std::iter::from_fn(|| l.sent.try_recv().ok())
        .find_map(|command| match command {
            Command::Subagents(SubagentsCommand::Rows { session_id, subagent_item_id, before_sequence, tag }) => {
                Some((session_id, subagent_item_id, before_sequence, tag))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("the run's rows are read"));
    let (row, item) = row_of(true, false, false);
    let page = SubagentRowsPage { rows: vec![row], items: vec![item], ..Default::default() };
    let result = Ok(Box::new(page));
    apply(&l, Update::Subagents(SubagentsUpdate::Rows { session_id, subagent_item_id, before_sequence, tag, result }), cx);
    assert_eq!(asked(&mut l), ["a"]);
    cx.update(|cx| l.store.update(cx, |s, _| s.pulls.reconnected()));
    cx.update(|cx| assert!(!l.store.read(cx).pulls.has_rows("a")));
}
