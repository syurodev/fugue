//! The panes of the shown sessions: the set the link is told, the cap, routing by session id, what happens to an
//! update for a session nobody shows, the fan-out to every pane and the hand-off from a draft. Run on the GPUI test context.

use fugue_hostlink::{
    Command, ComposerCommand, ComposerUpdate, Handle, LinkState, Live, RowsCommand, RowsUpdate, RpcFailure, TreeCommand, TreeUpdate,
    Update, VaultStatus, VaultUpdate, Workspace, MAX_FOLLOWED,
};
use gpui::{AppContext as _, Entity, TestAppContext};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::composer_model::{Handoff, Target};
use crate::composer_tests::host_in;
use crate::store::SessionStore;
use crate::window_state::WindowState;

/// The window the tests show their sessions for.
pub(super) const WINDOW: crate::shown_union::WindowKey = crate::shown_union::WindowKey::new(1);

pub(super) struct Linked {
    pub(super) store: Entity<SessionStore>,
    pub(super) sent: UnboundedReceiver<Command>,
}

pub(super) fn linked(cx: &mut TestAppContext) -> Linked {
    let (handle, sent) = Handle::watched();
    let store = cx.new(|cx| SessionStore::linked(handle, None, cx));
    Linked { store, sent }
}

pub(super) fn ids(of: &[&str]) -> Vec<String> {
    of.iter().map(|s| (*s).to_owned()).collect()
}

pub(super) fn show(l: &Linked, of: &[&str], cx: &mut TestAppContext) {
    let set = ids(of);
    cx.update(|cx| l.store.update(cx, |s, cx| s.show_sessions(WINDOW, &set, cx))).ok();
}

pub(super) fn apply(l: &Linked, update: Update, cx: &mut TestAppContext) {
    cx.update(|cx| l.store.update(cx, |s, cx| s.apply(update, cx)));
}

/// The sets of every `Follow` sent since the last call.
pub(super) fn follows(l: &mut Linked) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    while let Ok(command) = l.sent.try_recv() {
        if let Command::Follow(set) = command {
            out.push(set);
        }
    }
    out
}

pub(super) fn pane_ids(l: &Linked, cx: &mut TestAppContext) -> Vec<String> {
    cx.update(|cx| l.store.read(cx).pane_ids())
}

/// A hand-off of this text and nothing else.
pub(super) fn handed(id: &str, text: &str) -> Handoff {
    Handoff { session_id: id.into(), text: text.into(), error: None, said: None, retry: None, files: Default::default(), delivery: None }
}

fn locked(l: &Linked, id: &str, cx: &mut TestAppContext) -> Option<bool> {
    cx.update(|cx| l.store.read(cx).pane(id).map(|pane| pane.transcript.read(cx).locked()))
}

#[gpui::test]
fn the_link_is_told_each_new_set_and_only_when_the_set_changes(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["a"], cx);
    show(&l, &["a", "b"], cx);
    show(&l, &["b", "a"], cx);
    show(&l, &["b"], cx);
    show(&l, &["b"], cx);
    assert_eq!(follows(&mut l), [ids(&["a"]), ids(&["a", "b"]), ids(&["b"])]);
    assert_eq!(pane_ids(&l, cx), ids(&["b"]));
}

#[gpui::test]
fn empty_ids_and_repeats_make_no_pane(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["", "a", "a", ""], cx);
    assert_eq!(follows(&mut l), [ids(&["a"])]);
    assert_eq!(pane_ids(&l, cx), ids(&["a"]));
    show(&l, &[], cx);
    assert_eq!(follows(&mut l), [Vec::<String>::new()]);
    assert!(pane_ids(&l, cx).is_empty());
}

#[gpui::test]
fn a_set_over_the_cap_is_refused_whole_and_the_store_can_see_it(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["a"], cx);
    follows(&mut l);
    let many: Vec<String> = (0..=MAX_FOLLOWED).map(|n| format!("s{n}")).collect();
    let refs: Vec<&str> = many.iter().map(String::as_str).collect();
    show(&l, &refs, cx);
    assert!(follows(&mut l).is_empty(), "nothing is sent for a refused set");
    assert_eq!(pane_ids(&l, cx), ids(&["a"]), "no pane is dropped or made");
    let refused = cx.update(|cx| l.store.read(cx).follow_refused(WINDOW).cloned());
    assert_eq!(refused.map(|r| (r.requested, r.max)), Some((MAX_FOLLOWED + 1, MAX_FOLLOWED)));
    show(&l, &["a", "b"], cx);
    assert!(cx.update(|cx| l.store.read(cx).follow_refused(WINDOW).is_none()), "a set that is taken clears it");
    // The same refusal can come back from the link thread.
    apply(&l, Update::FollowRefused(fugue_hostlink::FollowRefused { requested: 9, max: 6 }), cx);
    assert!(cx.update(|cx| l.store.read(cx).follow_refused(WINDOW).is_some()));
}

#[gpui::test]
fn a_live_update_reaches_the_pane_of_its_session_only_and_one_for_an_unshown_session_is_dropped(cx: &mut TestAppContext) {
    let l = linked(cx);
    show(&l, &["a", "b"], cx);
    let snapshot = || Live::Snapshot { entries: Vec::new(), content_locked: true };
    apply(&l, Update::Live { session_id: "a".into(), live: snapshot() }, cx);
    assert_eq!((locked(&l, "a", cx), locked(&l, "b", cx)), (Some(true), Some(false)));
    apply(&l, Update::Live { session_id: "z".into(), live: snapshot() }, cx);
    assert_eq!((locked(&l, "z", cx), locked(&l, "b", cx)), (None, Some(false)), "nothing was made for z and b did not move");
    // A dropped pane stops taking updates.
    show(&l, &["b"], cx);
    apply(&l, Update::Live { session_id: "a".into(), live: snapshot() }, cx);
    assert_eq!(pane_ids(&l, cx), ids(&["b"]));
    assert_eq!(locked(&l, "b", cx), Some(false));
}

/// Makes each pane's composer show its session, as its view does, and answers its read.
pub(super) fn shown_composers(l: &Linked, of: &[&str], cx: &mut TestAppContext) {
    for id in of {
        cx.update(|cx| {
            let pane = l.store.read(cx).pane(id).cloned().unwrap_or_else(|| panic!("a pane"));
            pane.composer.update(cx, |c, cx| {
                c.sync(None, "", cx);
            });
        });
    }
}

fn can_act(l: &Linked, id: &str, cx: &mut TestAppContext) -> Option<bool> {
    cx.update(|cx| l.store.read(cx).pane(id).map(|pane| pane.composer.read(cx).state().info().is_some()))
}

#[gpui::test]
fn a_composer_answer_goes_to_the_pane_of_its_session_and_a_model_menu_to_the_session_that_asked(cx: &mut TestAppContext) {
    let l = linked(cx);
    show(&l, &["a", "b"], cx);
    shown_composers(&l, &["a", "b"], cx);
    let state = |id: &str| ComposerUpdate::State { seq: 1, session_id: id.into(), result: Ok(Box::new(host_in("ready", ""))) };
    apply(&l, Update::Composer(state("a")), cx);
    assert_eq!((can_act(&l, "a", cx), can_act(&l, "b", cx)), (Some(true), Some(false)));
    apply(&l, Update::Composer(state("z")), cx);
    assert_eq!(pane_ids(&l, cx), ids(&["a", "b"]));
    apply(&l, Update::Composer(state("b")), cx);
    // Both sessions are in workspace w1; the menu read for `a` is not b's.
    let menu = |seq| ComposerUpdate::Draft {
        seq,
        workspace_id: "w1".into(),
        session_id: Some("a".into()),
        requester: 0,
        result: Ok(Box::new(crate::composer_tests::draft(false))),
    };
    apply(&l, Update::Composer(menu(5)), cx);
    let has_menu = |id: &str, cx: &mut TestAppContext| {
        cx.update(|cx| l.store.read(cx).pane(id).map(|p| p.composer.read(cx).state().models().is_some()))
    };
    assert_eq!((has_menu("a", cx), has_menu("b", cx)), (Some(true), Some(false)));
}

fn reads_of_sessions(l: &mut Linked) -> Vec<String> {
    let mut out = Vec::new();
    while let Ok(command) = l.sent.try_recv() {
        if let Command::Composer(ComposerCommand::ReadSession { session_id }) = command {
            out.push(session_id);
        }
    }
    out.sort();
    out
}

#[gpui::test]
fn a_signal_and_a_reconnect_reach_every_pane(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["a", "b"], cx);
    shown_composers(&l, &["a", "b"], cx);
    assert_eq!(reads_of_sessions(&mut l), ids(&["a", "b"]));
    let signal = || Update::Tree(TreeUpdate::Signal { workspaces: false, interaction: false });
    // A read of each is still waiting, so the signal only marks them dirty.
    apply(&l, signal(), cx);
    assert!(reads_of_sessions(&mut l).is_empty());
    // After a reconnect nothing sent before it will answer: the next signal reads again.
    apply(&l, Update::Link(LinkState::Connected { host_version: "1".into() }), cx);
    apply(&l, signal(), cx);
    assert_eq!(reads_of_sessions(&mut l), ids(&["a", "b"]));
}

/// The rows reads of sessions sent since the last call, with their tags.
fn rows_reads(l: &mut Linked) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    while let Ok(command) = l.sent.try_recv() {
        if let Command::Rows(RowsCommand::Read { session_id, tag, .. }) = command {
            out.push((session_id, tag));
        }
    }
    out
}

#[gpui::test]
fn a_reconnect_reads_a_transcript_whose_first_read_failed(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["a"], cx);
    let [(session_id, tag)] = <[_; 1]>::try_from(rows_reads(&mut l)).unwrap_or_else(|sent| panic!("one read, not {sent:?}"));
    let result = Err(RpcFailure { code: "internal".into() });
    apply(&l, Update::Rows(RowsUpdate::Window { session_id, tag, result }), cx);
    assert!(rows_reads(&mut l).is_empty());
    apply(&l, Update::Link(LinkState::Connected { host_version: "1".into() }), cx);
    let again: Vec<String> = rows_reads(&mut l).into_iter().map(|(session, _)| session).collect();
    assert_eq!(again, ids(&["a"]));
}

#[gpui::test]
fn what_a_draft_hands_on_waits_for_the_pane_of_the_new_session(cx: &mut TestAppContext) {
    let l = linked(cx);
    let handoff = Handoff { error: Some(("n".into(), "unavailable".into())), ..handed("n", "first prompt") };
    cx.update(|cx| l.store.update(cx, |s, cx| s.panes.hand_off(handoff, cx)));
    show(&l, &["n"], cx);
    let (text, error) = cx.update(|cx| {
        let pane = l.store.read(cx).pane("n").cloned().unwrap_or_else(|| panic!("a pane"));
        let text = pane.composer.update(cx, |c, cx| c.sync(None, "", cx));
        (text, pane.composer.read(cx).state().error().map(str::to_owned))
    });
    assert_eq!((text.as_deref(), error.as_deref()), (Some("first prompt"), Some("unavailable")));
    assert_eq!(
        cx.update(|cx| l.store.read(cx).pane("n").map(|p| p.composer.read(cx).state().target().clone())),
        Some(Target::Session("n".into()))
    );
}

#[gpui::test]
fn text_kept_for_a_dropped_pane_comes_back_with_the_next_one(cx: &mut TestAppContext) {
    let l = linked(cx);
    show(&l, &["a"], cx);
    show(&l, &["b"], cx);
    cx.update(|cx| l.store.update(cx, |s, _| s.keep_session_text("a", "half a thought".into())));
    show(&l, &["a"], cx);
    let text = cx.update(|cx| {
        let pane = l.store.read(cx).pane("a").cloned().unwrap_or_else(|| panic!("a pane"));
        pane.composer.update(cx, |c, cx| c.sync(None, "", cx))
    });
    assert_eq!(text.as_deref(), Some("half a thought"));
}

mod compaction;
mod held;
mod pictures;
mod retiring;
mod reuse;
mod unlock;
mod windows;

#[gpui::test]
fn a_draft_cannot_open_without_a_known_workspace_and_changes_nothing(cx: &mut TestAppContext) {
    let l = linked(cx);
    let window = cx.new(|cx| WindowState::new(crate::layout::MAIN_WINDOW_ID, l.store.clone(), cx));
    let opened = cx.update(|cx| window.update(cx, |w, cx| (w.can_open_draft(cx), w.open_draft(cx))));
    assert_eq!(opened, (false, false));
    assert_eq!(cx.update(|cx| window.read(cx).draft().map(str::to_owned)), None);
}

#[gpui::test]
fn unlocking_the_vault_reads_the_tree_again(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    let trees_read = |l: &mut Linked, cx: &mut TestAppContext| {
        cx.executor().advance_clock(crate::session_tree_model::SETTLE * 4);
        cx.run_until_parked();
        let sent = std::iter::from_fn(|| l.sent.try_recv().ok());
        sent.filter(|command| matches!(command, Command::SessionTree(TreeCommand::Tree(_)))).count()
    };
    let signal = TreeUpdate::Signal { workspaces: true, interaction: false };
    apply(&l, Update::Tree(signal), cx);
    let workspace = Workspace { id: "w".into(), name: "alpha".into() };
    apply(&l, Update::Tree(TreeUpdate::Workspaces { seq: 1, result: Ok(vec![workspace]) }), cx);
    apply(&l, Update::Tree(TreeUpdate::Tree { asked: 0, seq: 2, workspace_id: "w".into(), result: Ok(Box::default()) }), cx);
    assert_eq!(trees_read(&mut l, cx), 1);
    let vault = |seq: u64, state: &str| {
        let status = VaultStatus { state: state.into(), ..Default::default() };
        Update::Vault(VaultUpdate::Status { seq, result: Ok(status) })
    };
    // A vault that was never seen locked hid nothing.
    apply(&l, vault(1, "unlocked"), cx);
    assert_eq!(trees_read(&mut l, cx), 0);
    apply(&l, vault(2, "locked"), cx);
    assert_eq!(trees_read(&mut l, cx), 0);
    apply(&l, vault(3, "unlocked"), cx);
    assert_eq!(trees_read(&mut l, cx), 1);
    apply(&l, vault(4, "unlocked"), cx);
    assert_eq!(trees_read(&mut l, cx), 0, "once for each lock");
}

#[gpui::test]
fn the_first_session_is_chosen_without_a_workspace_that_does_not_answer(cx: &mut TestAppContext) {
    let l = linked(cx);
    let workspace = |id: &str| Workspace { id: id.into(), name: id.into() };
    apply(&l, Update::Tree(TreeUpdate::Signal { workspaces: true, interaction: false }), cx);
    let unlocked = VaultStatus { state: "unlocked".into(), ..Default::default() };
    apply(&l, Update::Vault(VaultUpdate::Status { seq: 1, result: Ok(unlocked) }), cx);
    let both = vec![workspace("a"), workspace("b")];
    apply(&l, Update::Tree(TreeUpdate::Workspaces { seq: 1, result: Ok(both) }), cx);
    let row = fugue_hostlink::TreeRow {
        session_id: "s1".into(),
        ..crate::session_tree_model::tests::row("s1", fugue_hostlink::RowState::Closed)
    };
    let node = crate::session_tree_model::tests::node("s:s1", fugue_hostlink::NodeKind::Session, Some(row), vec![]);
    let tree = fugue_hostlink::SessionTree { open: vec![node], rows_above: 1, ..Default::default() };
    apply(&l, Update::Tree(TreeUpdate::Tree { asked: 0, seq: 2, workspace_id: "a".into(), result: Ok(Box::new(tree)) }), cx);
    let chosen = |cx: &mut TestAppContext| cx.update(|cx| l.store.read(cx).selected().map(str::to_owned));
    assert_eq!(chosen(cx), None, "the other workspace may hold one at work");
    cx.executor().advance_clock(crate::session_tree_listing::FIRST_WAIT);
    cx.run_until_parked();
    assert_eq!(chosen(cx).as_deref(), Some("s1"));
}
