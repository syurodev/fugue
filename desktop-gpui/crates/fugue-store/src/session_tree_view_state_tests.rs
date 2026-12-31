//! The sidebar's view (FUG-693): what a change forgets, what an old answer may not do, and what holds a list still.

use fugue_hostlink::{Command, NodeKind, PreferencesUpdate, Recency, RowState, SessionOrder, SessionTree, TreeCommand, TreeUpdate, Update};
use fugue_hostlink::{Preferences, SidebarView, VaultStatus, VaultUpdate, Workspace};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::TestAppContext;

use super::*;
use crate::session_panes_tests::{apply, linked, Linked};
use crate::session_tree_model::tests::{loaded, node, row, ws};
use crate::session_tree_model::{Signal, SETTLE};
use crate::sidebar_view_store::{KEY_HOLD, POINTER_HOLD};
use crate::turn_watch::TurnsEnded;

const ACTIVITY: SidebarView = SidebarView { order: SessionOrder::Activity, recency: Recency::All };
const NAME: SidebarView = SidebarView { order: SessionOrder::Name, recency: Recency::All };

/// `above` rows over "Show more" and `below` under it.
fn listed(above: &[&str], below: &[&str]) -> SessionTree {
    let ids = above.iter().chain(below);
    let open = ids.map(|id| node(&format!("s:{id}"), NodeKind::Session, Some(row(id, RowState::Ready)), vec![]));
    let rows_above = u32::try_from(above.len()).unwrap();
    SessionTree { open: open.collect(), rows_above, shown_floor: "1".into(), ..Default::default() }
}

fn drawn(s: &TreeState) -> (Vec<String>, u32) {
    let tree = s.workspaces()[0].tree.as_ref().unwrap();
    (tree.open.iter().map(|n| n.key[2..].to_owned()).collect(), tree.rows_above)
}

/// One workspace under `view`, listing `tree`.
fn under(view: SidebarView, tree: SessionTree) -> TreeState {
    let mut s = TreeState::default();
    s.set_view(view);
    s.signal(Signal::Workspaces);
    s.on_workspaces(1, Ok(vec![ws("w1", "a")]));
    s.on_tree(2, "w1", Ok(tree));
    s
}

#[test]
fn another_view_reads_every_list_from_its_first_page_and_keeps_the_selection() {
    let mut s = loaded();
    s.select("lone");
    let reach = s.reach.entry("w1".into()).or_default();
    (reach.floor, reach.held, reach.more) = ("5".into(), vec!["older".into()], 10);
    let reads = s.set_view(ACTIVITY);
    let requests: Vec<_> = reads.iter().filter_map(|read| if let Read::Tree(r) = read { Some(r) } else { None }).collect();
    assert_eq!(requests.len(), 2);
    for request in requests {
        assert_eq!((request.view, request.shown_floor.as_str(), request.shown_rows), (ACTIVITY, "", 0));
        assert_eq!(request.pinned, ["lone"]);
    }
    assert!(s.set_view(ACTIVITY).is_empty(), "the same view asks for nothing");
}

#[test]
fn an_answer_for_another_view_is_never_applied() {
    let mut s = under(SidebarView::default(), listed(&["a"], &[]));
    s.set_view(NAME);
    let before = s.pending;
    assert!(s.answered(0, 9, "w1", Ok(listed(&["old"], &[]))).is_empty());
    assert_eq!(drawn(&s).0, ["a"]);
    assert_eq!(s.pending, before - 1, "it still ends its read");
    assert!(s.reach_of("w1").floor.is_empty(), "nor does it set the new view's floor");
    s.answered(s.asked, 10, "w1", Ok(listed(&["b", "a"], &[])));
    assert_eq!(drawn(&s).0, ["b", "a"]);
}

/// A read sent before the filter changed is of the old filter: it is dropped, and not held against the new one.
#[test]
fn an_answer_asked_before_the_filter_changed_is_never_applied() {
    let mut s = under(ACTIVITY, listed(&["a", "b"], &[]));
    let reads = s.signal(Signal::Trees);
    let [Read::Tree(sent)] = reads.as_slice() else { panic!("{reads:?}") };
    s.hold((1, false), true);
    s.set_query("x");
    s.answered(sent.asked, 3, "w1", Ok(listed(&["b", "a"], &[])));
    assert_eq!(drawn(&s).0, ["a", "b"], "the answer of the old filter");
    let reads = s.settled();
    let [Read::Tree(again)] = reads.as_slice() else { panic!("{reads:?}") };
    assert_eq!(again.query, "x");
    s.answered(again.asked, 4, "w1", Ok(listed(&["b"], &[])));
    assert_eq!(drawn(&s).0, ["b"]);
}

#[test]
fn a_held_list_by_activity_keeps_its_rows_and_is_put_right_after() {
    let mut s = under(ACTIVITY, listed(&["a", "b", "c"], &["run"]));
    s.hold((1, false), true);
    s.hold((1, true), true);
    // `c` was used, `b` is gone, `new` came and `run` rose above "Show more".
    s.on_tree(3, "w1", Ok(listed(&["c", "new", "run", "a"], &[])));
    assert_eq!(drawn(&s), (vec!["a".into(), "c".into(), "new".into(), "run".into()], 3));
    s.hold((1, false), false);
    assert_eq!(drawn(&s).0, ["a", "c", "new", "run"], "the keyboard is still in it");
    s.hold((1, true), false);
    assert_eq!(drawn(&s), (vec!["c".into(), "new".into(), "run".into(), "a".into()], 4));
}

#[test]
fn only_the_list_by_activity_is_held_and_only_the_same_list() {
    for view in [SidebarView::default(), NAME] {
        let mut s = under(view, listed(&["a", "b"], &[]));
        s.hold((1, false), true);
        s.on_tree(3, "w1", Ok(listed(&["b", "a"], &[])));
        assert_eq!(drawn(&s).0, ["b", "a"], "{view:?}");
    }
    // A filter typed while the pointer rests on the list gives another list.
    let mut s = under(ACTIVITY, listed(&["a", "b"], &[]));
    s.hold((1, false), true);
    s.set_query("x");
    s.on_tree(3, "w1", Ok(listed(&["b", "a"], &[])));
    assert_eq!(drawn(&s).0, ["b", "a"]);
}

#[test]
fn a_filtered_list_that_is_held_takes_what_is_new_at_its_end() {
    let mut s = under(ACTIVITY, listed(&[], &["a", "b"]));
    s.hold((1, false), true);
    s.on_tree(3, "w1", Ok(listed(&[], &["new", "b", "a"])));
    assert_eq!(drawn(&s), (vec!["a".into(), "b".into(), "new".into()], 0));
}

#[test]
fn titles_coming_back_start_only_the_name_order_again() {
    for view in [SidebarView::default(), ACTIVITY] {
        assert!(under(view, listed(&["a"], &[])).titles_back().is_none());
    }
    let mut s = under(NAME, listed(&["a"], &[]));
    assert_eq!(s.reach_of("w1").floor, "1");
    assert_eq!(s.titles_back().map(|reads| reads.len()), Some(1));
    assert_eq!(s.reach_of("w1").floor, "");
}

#[test]
fn the_day_starts_at_the_persons_midnight() {
    let at = |text: &str| crate::clock::parse_rfc3339_ms(text).unwrap();
    let clock = Clock { now_ms: at("2026-12-26T20:30:00Z"), utc_offset_secs: Some(7 * 3600) };
    assert_eq!(day_start_ms(clock), at("2026-12-27T00:00:00+07:00"));
    assert_eq!(day_start_ms(Clock::at(at("2026-12-26T00:00:00Z"))), at("2026-12-26T00:00:00Z"));
}

#[test]
fn the_next_midnight_is_the_persons() {
    let at = |text: &str| crate::clock::parse_rfc3339_ms(text).unwrap();
    let clock = Clock { now_ms: at("2026-12-26T20:30:00Z"), utc_offset_secs: Some(7 * 3600) };
    assert_eq!(until_midnight_ms(clock), 20 * 3_600_000 + 30 * 60_000, "03:30 there: 20 h 30 min to go");
    assert_eq!(until_midnight_ms(Clock::at(at("2026-12-26T00:00:00Z"))), 86_400_000);
}

#[test]
fn the_app_opens_on_the_session_the_host_names() {
    let mut s = loaded();
    let named = |id: &str, at_work: bool| SessionTree { start_session_id: id.into(), start_at_work: at_work, ..Default::default() };
    s.on_tree(10, "w1", Ok(named("idle-newest", false)));
    assert_eq!(s.first_session().as_deref(), Some("idle-newest"), "though the rows do not list it");
    s.on_tree(11, "w2", Ok(named("working", true)));
    assert_eq!(s.first_session().as_deref(), Some("working"));
}

#[test]
fn rows_another_view_brings_do_not_fade_in() {
    let mut s = under(SidebarView::default(), listed(&["a"], &[]));
    let mut arrivals = crate::arrivals::TreeArrivals::default();
    arrivals.observe_at(&s, 0);
    s.set_view(NAME);
    arrivals.observe_at(&s, 500);
    s.on_tree(5, "w1", Ok(listed(&["earlier", "a"], &[])));
    arrivals.observe_at(&s, 1000);
    assert!(!arrivals.fade_at("earlier", 1000));
    s.on_tree(6, "w1", Ok(listed(&["made", "earlier", "a"], &[])));
    arrivals.observe_at(&s, 2000);
    assert!(arrivals.fade_at("made", 2000));
}

#[test]
fn the_demo_orders_and_filters_what_it_holds() {
    let mut tree = listed(&["b", "A", "c"], &[]);
    for (node, age) in tree.open.iter_mut().zip(["2d", "running \u{b7} now", "40d"]) {
        node.session.as_mut().unwrap().status_line = age.into();
    }
    let mut s = TreeState::offline(vec![(ws("d", "demo"), tree)]);
    s.set_view(ACTIVITY);
    assert_eq!(drawn(&s).0, ["A", "b", "c"]);
    s.set_view(SidebarView { order: SessionOrder::Name, recency: Recency::Week });
    assert_eq!(drawn(&s).0, ["A", "b"]);
    s.set_view(SidebarView::default());
    assert_eq!(drawn(&s).0, ["b", "A", "c"]);
}

/// The views of the tree reads sent since the last call.
fn views_read(l: &mut Linked, cx: &mut TestAppContext) -> Vec<SidebarView> {
    cx.executor().advance_clock(SETTLE * 4);
    cx.run_until_parked();
    let sent = std::iter::from_fn(|| l.sent.try_recv().ok());
    sent.filter_map(|command| match command {
        Command::SessionTree(TreeCommand::Tree(request)) => Some(request.view),
        _ => None,
    })
    .collect()
}

fn with_a_tree(cx: &mut TestAppContext) -> Linked {
    let l = linked(cx);
    apply(&l, Update::Tree(TreeUpdate::Signal { workspaces: true, interaction: false }), cx);
    let workspace = Workspace { id: "w".into(), name: "alpha".into() };
    apply(&l, Update::Tree(TreeUpdate::Workspaces { seq: 1, result: Ok(vec![workspace]) }), cx);
    let tree = Update::Tree(TreeUpdate::Tree { asked: 0, seq: 2, workspace_id: "w".into(), result: Ok(Box::default()) });
    apply(&l, tree, cx);
    l
}

#[gpui::test]
fn the_stored_view_is_read_and_the_chosen_one_is_asked_for_at_once(cx: &mut TestAppContext) {
    let mut l = with_a_tree(cx);
    views_read(&mut l, cx);
    let stored = br#"{"schema_version":1,"sidebar_sort":"name","sidebar_activity":"7d"}"#;
    let loaded = PreferencesUpdate::Loaded { seq: 1, result: Ok(Preferences::decode(4, stored)) };
    apply(&l, Update::Preferences(loaded), cx);
    let kept = SidebarView { order: SessionOrder::Name, recency: Recency::Week };
    assert_eq!(views_read(&mut l, cx), [kept]);
    cx.update(|cx| l.store.update(cx, |s, cx| s.set_sidebar_view(ACTIVITY, cx)));
    let written = std::iter::from_fn(|| l.sent.try_recv().ok()).collect::<Vec<_>>();
    assert!(written.iter().any(|c| matches!(c, Command::Preferences(_))), "it is stored");
    assert!(written.iter().any(|c| matches!(c, Command::SessionTree(TreeCommand::Tree(r)) if r.view == ACTIVITY)));
}

#[gpui::test]
fn unlocking_the_vault_starts_the_name_order_again(cx: &mut TestAppContext) {
    let mut l = with_a_tree(cx);
    cx.update(|cx| l.store.update(cx, |s, cx| s.set_sidebar_view(NAME, cx)));
    views_read(&mut l, cx);
    let asked = cx.update(|cx| l.store.read(cx).tree().asked);
    let answer = TreeUpdate::Tree { asked, seq: 3, workspace_id: "w".into(), result: Ok(Box::new(listed(&["a"], &[]))) };
    apply(&l, Update::Tree(answer), cx);
    views_read(&mut l, cx);
    let vault = |seq: u64, state: &str| {
        let status = VaultStatus { state: state.into(), ..Default::default() };
        Update::Vault(VaultUpdate::Status { seq, result: Ok(status) })
    };
    apply(&l, vault(1, "locked"), cx);
    apply(&l, vault(2, "unlocked"), cx);
    assert_eq!(cx.update(|cx| l.store.read(cx).tree().reach_of("w").floor), "");
    assert_eq!(views_read(&mut l, cx), [NAME]);
}

/// Whether the store holds the order now.
fn holding(l: &Linked, cx: &mut TestAppContext) -> usize {
    cx.update(|cx| l.store.read(cx).tree().holders())
}

fn wait(duration: std::time::Duration, cx: &mut TestAppContext) {
    cx.executor().advance_clock(duration);
    cx.run_until_parked();
}

#[gpui::test]
fn a_hold_that_is_not_renewed_ends_the_keyboards_soon_and_the_pointers_later(cx: &mut TestAppContext) {
    let l = with_a_tree(cx);
    let hold = |holder, cx: &mut TestAppContext| cx.update(|cx| l.store.update(cx, |s, cx| s.tree_hold(holder, true, cx)));
    let almost = |lasts: Duration| lasts - Duration::from_millis(1);
    hold((1, true), cx);
    hold((1, false), cx);
    wait(almost(KEY_HOLD), cx);
    assert_eq!(holding(&l, cx), 2);
    // Another key: the keyboard holds from it.
    hold((1, true), cx);
    wait(almost(KEY_HOLD), cx);
    assert_eq!(holding(&l, cx), 2);
    wait(Duration::from_millis(1), cx);
    assert_eq!(holding(&l, cx), 1, "the pointer holds longer");
    wait(POINTER_HOLD - KEY_HOLD * 2 + Duration::from_millis(1), cx);
    assert_eq!(holding(&l, cx), 0);
}

#[gpui::test]
fn today_is_read_again_at_the_persons_midnight_and_only_today(cx: &mut TestAppContext) {
    let mut l = with_a_tree(cx);
    // Chooses it and answers the read that brings, so that a later one is sent at once.
    let choose = |recency, seq, l: &mut Linked, cx: &mut TestAppContext| {
        let view = SidebarView { order: SessionOrder::Created, recency };
        cx.update(|cx| l.store.update(cx, |s, cx| s.set_sidebar_view(view, cx)));
        views_read(l, cx);
        let asked = cx.update(|cx| l.store.read(cx).tree().asked);
        let answer = TreeUpdate::Tree { asked, seq, workspace_id: "w".into(), result: Ok(Box::default()) };
        apply(l, Update::Tree(answer), cx);
        views_read(l, cx);
    };
    // Past a midnight, whatever the time of day is, also with a clock change that night.
    let a_day = Duration::from_secs(26 * 3600);
    choose(Recency::Today, 3, &mut l, cx);
    wait(a_day, cx);
    assert!(!views_read(&mut l, cx).is_empty(), "Today is read again");

    let mut l = with_a_tree(cx);
    choose(Recency::Today, 3, &mut l, cx);
    choose(Recency::Week, 4, &mut l, cx);
    wait(a_day, cx);
    assert!(views_read(&mut l, cx).is_empty(), "another filter has no day that ends");
}

#[gpui::test]
fn under_a_filter_every_tree_answer_says_that_a_turn_may_have_ended(cx: &mut TestAppContext) {
    let l = with_a_tree(cx);
    let heard = Rc::new(Cell::new(0));
    let count = heard.clone();
    let _held = cx.update(|cx| cx.subscribe(&l.store, move |_, _: &TurnsEnded, _| count.set(count.get() + 1)));
    let answer = |seq| Update::Tree(TreeUpdate::Tree { asked: 0, seq, workspace_id: "w".into(), result: Ok(Box::default()) });
    apply(&l, answer(3), cx);
    cx.run_until_parked();
    assert_eq!(heard.get(), 0, "no session was at work");
    cx.update(|cx| l.store.update(cx, |s, cx| s.set_filter("x", cx)));
    apply(&l, answer(4), cx);
    cx.run_until_parked();
    assert_eq!(heard.get(), 1);
}
