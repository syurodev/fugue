//! The host's words reach each pane's shimmer through the store (FUG-706): the link, the vault and the session's turn.

use fugue_hostlink::pb::transcript::TranscriptWorkGroup;
use fugue_hostlink::{Command, ComposerUpdate, LinkState, RowsCommand, RowsUpdate, RowsWindow, Update, VaultStatus, VaultUpdate};
use gpui::TestAppContext;

use crate::composer_tests::host_in;
use crate::session_panes_tests::{apply, linked, show, shown_composers, Linked};
use crate::{Shimmer, TranscriptRowRecord};

/// Shows `id` and answers its rows read with one work group still running.
fn open(l: &mut Linked, id: &str, cx: &mut TestAppContext) {
    show(l, &[id], cx);
    shown_composers(l, &[id], cx);
    let tag = std::iter::from_fn(|| l.sent.try_recv().ok())
        .find_map(|command| match command {
            Command::Rows(RowsCommand::Read { session_id, tag, .. }) if session_id == id => Some(tag),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no rows read for {id}"));
    let group = TranscriptWorkGroup { running: true, header: "Running".into(), ..Default::default() };
    let row = TranscriptRowRecord { key: "g".into(), r#type: "work".into(), group: Some(group), ..Default::default() };
    let window = RowsWindow {
        rows: vec![row],
        items: Vec::new(),
        has_more: false,
        next_before_sequence: 0,
        sequence: 1,
        start_sequence: 1,
        end_sequence: 1,
        partial_turn: false,
    };
    let result = Ok(Box::new(window));
    apply(l, Update::Rows(RowsUpdate::Window { session_id: id.into(), tag, result }), cx);
}

fn turn(l: &Linked, id: &str, seq: u64, state: &str, cx: &mut TestAppContext) {
    let result = Ok(Box::new(host_in(state, "")));
    apply(l, Update::Composer(ComposerUpdate::State { seq, session_id: id.into(), result }), cx);
}

fn shimmer(l: &Linked, id: &str, cx: &mut TestAppContext) -> Shimmer {
    cx.update(|cx| l.store.read(cx).pane(id).map(|pane| pane.transcript.read(cx).shimmer(false)).unwrap_or_default())
}

fn group() -> Shimmer {
    Shimmer::Row("g".into())
}

#[gpui::test]
fn a_group_left_running_after_the_turn_does_not_shimmer_but_its_run_does(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    open(&mut l, "a", cx);
    turn(&l, "a", 1, "running", cx);
    assert_eq!(shimmer(&l, "a", cx), group());
    turn(&l, "a", 2, "ready", cx);
    assert_eq!(shimmer(&l, "a", cx), Shimmer::None);
    cx.update(|cx| {
        let transcript = l.store.read(cx).pane("a").map(|pane| pane.transcript.clone()).unwrap_or_else(|| panic!("a pane"));
        let transcript = transcript.read(cx);
        let run = transcript.rows().unwrap_or_else(|| panic!("rows"));
        assert_eq!(transcript.run_shimmer(run, false), group(), "a background run goes on after the turn");
    });
}

#[gpui::test]
fn a_turn_that_waits_for_the_user_reaches_the_transcript(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    open(&mut l, "a", cx);
    turn(&l, "a", 1, "awaiting_approval", cx);
    assert_eq!(shimmer(&l, "a", cx), Shimmer::None);
    turn(&l, "a", 2, "running", cx);
    assert_eq!(shimmer(&l, "a", cx), group());
}

#[gpui::test]
fn the_link_hushes_open_panes_and_panes_opened_while_it_is_down(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    let up = || Update::Link(LinkState::Connected { host_version: "1".into() });
    apply(&l, up(), cx);
    open(&mut l, "a", cx);
    assert_eq!(shimmer(&l, "a", cx), group());
    apply(&l, Update::Link(LinkState::Disconnected), cx);
    assert_eq!(shimmer(&l, "a", cx), Shimmer::None);
    open(&mut l, "b", cx);
    assert_eq!(shimmer(&l, "b", cx), Shimmer::None, "a pane opened while the host is away");
    apply(&l, up(), cx);
    assert_eq!(shimmer(&l, "b", cx), group());
}

#[gpui::test]
fn a_vault_lock_hushes_the_panes(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    let vault = |seq: u64, state: &str| {
        let status = VaultStatus { state: state.into(), ..Default::default() };
        Update::Vault(VaultUpdate::Status { seq, result: Ok(status) })
    };
    apply(&l, vault(1, "unlocked"), cx);
    open(&mut l, "a", cx);
    assert_eq!(shimmer(&l, "a", cx), group());
    apply(&l, vault(2, "locked"), cx);
    assert_eq!(shimmer(&l, "a", cx), Shimmer::None);
    apply(&l, vault(3, "unlocked"), cx);
    assert_eq!(shimmer(&l, "a", cx), group());
}
