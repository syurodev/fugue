//! A transcript's pull request rows (FUG-717): what is read for them, and which request a row's link names.

use fugue_hostlink::pb::transcript::{
    transcript_row_spec::Detail, TranscriptCodeChangeRow, TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec,
};
use fugue_hostlink::{Command, PullRequest, PullState, RowsCommand, RowsUpdate, RowsWindow, SessionPulls, TreeCommand, TreeUpdate, Update};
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
        "http://github.com/Example-Org/demo_app/pull/1",
        "https://github.com.evil.example/Example-Org/demo_app/pull/1",
        "https://user@github.com/Example-Org/demo_app/pull/1",
        "https://github.com/Example-Org/demo_app/pull/2",
        "https://github.com/Example-Org/other/pull/1",
        "https://github.com/Example-Org/demo_app/pull/1?x=1",
        "https://github.com/Example-Org/demo_app/pull/1/files",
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
    let (session_id, tag) = std::iter::from_fn(|| l.sent.try_recv().ok())
        .find_map(|command| match command {
            Command::Rows(RowsCommand::Read { session_id, tag, .. }) => Some((session_id, tag)),
            _ => None,
        })
        .unwrap_or_else(|| panic!("the pane reads its rows"));
    let detail =
        names_pull.then(|| Detail::CodeChange(TranscriptCodeChangeRow { text: "Opened pull request".into(), ..Default::default() }));
    let spec = TranscriptRowSpec { detail, ..Default::default() };
    let item = TranscriptRowItem { item_id: "p".into(), revision: 1, sequence: 1, spec: Some(spec), message: None };
    let row = TranscriptRowRecord { key: "p".into(), r#type: "other".into(), item_id: "p".into(), ..Default::default() };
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
