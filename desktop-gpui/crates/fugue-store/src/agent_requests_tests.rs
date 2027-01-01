//! Newest wins, expiry and the bound.

use std::collections::BTreeMap;

use fugue_hostlink::{AgentLoad, AgentRequest};

use super::*;

fn request(id: &str, screen: &str, item: &str, expires_at_ms: i64) -> AgentRequest {
    AgentRequest {
        request_id: id.into(),
        workspace_id: "ws".into(),
        session_id: "sess".into(),
        session_label: String::new(),
        screen: screen.into(),
        title: String::new(),
        target: BTreeMap::from([("id".to_owned(), item.to_owned())]),
        view: None,
        load: AgentLoad::Auto,
        opened_by_session: true,
        expires_at_ms,
        draft: Vec::new(),
        action: None,
        result_id: None,
    }
}

fn ids(held: &AgentRequests) -> Vec<&str> {
    held.iter().map(|request| request.request_id.as_str()).collect()
}

#[test]
fn the_latest_for_a_screen_and_target_wins_and_the_others_stay() {
    let mut held = AgentRequests::default();
    for each in [request("a", "one", "1", 100), request("b", "one", "2", 100), request("c", "two", "1", 100)] {
        assert!(held.add(each, false, 0));
    }
    for id in ["a", "b", "c"] {
        held.placed(id);
    }
    assert!(held.add(request("d", "one", "1", 100), false, 0));
    assert_eq!(ids(&held), ["b", "c", "d"]);
    let unplaced: Vec<&str> = held.unplaced().map(|(request, _)| request.request_id.as_str()).collect();
    assert_eq!(unplaced, ["d"], "only the new one has no slot yet");
}

#[test]
fn one_that_ran_out_is_refused_at_arrival_and_dropped_later() {
    let mut held = AgentRequests::default();
    assert!(!held.add(request("late", "one", "1", 100), false, 100));
    assert!(held.add(request("a", "one", "1", 100), false, 99));
    assert!(held.add(request("b", "one", "2", 200), false, 99));
    assert_eq!(held.next_expiry(), Some(100));
    assert!(!held.expire(99));
    assert!(held.expire(100));
    assert_eq!((ids(&held), held.next_expiry()), (vec!["b"], Some(200)));
    assert!(held.take("b", 200).is_none(), "never handed out after its time");
    assert_eq!(held.next_expiry(), None);
}

#[test]
fn a_request_is_handed_out_once_and_the_count_is_bounded() {
    let mut held = AgentRequests::default();
    for n in 0..=MAX_HELD {
        assert!(held.add(request(&n.to_string(), "one", &n.to_string(), 100), false, 0));
    }
    assert_eq!(held.iter().count(), MAX_HELD);
    assert!(held.take("0", 0).is_none(), "the oldest gave way");
    assert_eq!(held.take("5", 0).map(|request| request.request_id), Some("5".to_owned()));
    assert!(held.take("5", 0).is_none());
    assert!(held.clear());
    assert!(!held.clear());
}

#[test]
fn one_that_asks_keeps_its_reason_until_it_is_answered() {
    let mut held = AgentRequests::default();
    assert!(held.add(request("a", "one", "1", 100), false, 0));
    held.placed("a");
    assert!(!held.accept("a", 0), "nothing was asked");
    assert!(held.ask("a", AskReason::SavedItem));
    assert!(!held.ask("a", AskReason::Unsaved), "the first reason stands");
    assert!(!held.ask("none", AskReason::Unsaved));
    let asking: Vec<AskReason> = held.asking().map(|(_, reason)| reason).collect();
    assert_eq!((asking, held.waiting().count()), (vec![AskReason::SavedItem], 0));
    assert!(held.accept("a", 0));
    assert_eq!(held.asking().count(), 0);
    let yes: Vec<Option<AskReason>> = held.waiting().map(|(_, yes, _)| yes).collect();
    assert_eq!((yes, held.unplaced().count()), (vec![Some(AskReason::SavedItem)], 1), "a closed slot opens again");
    assert!(held.ask("a", AskReason::Unsaved));
    assert!(!held.accept("a", 100), "a yes that comes too late shows nothing");
}

#[test]
fn a_request_is_told_about_once() {
    let mut held = AgentRequests::default();
    assert!(held.add(request("a", "one", "1", 100), true, 0));
    assert_eq!(held.unplaced().map(|(_, pressed)| pressed).collect::<Vec<_>>(), [true]);
    assert!(held.tell("a"));
    assert!(!held.tell("a"));
    assert!(!held.tell("none"));
}

#[test]
fn what_a_screen_was_given_is_kept_one_for_each_until_it_is_forgotten() {
    let mut held = AgentRequests::default();
    let mine = |id: &str, screen: &str, session: &str| AgentRequest { session_id: session.into(), ..request(id, screen, "1", 100) };
    held.record(&mine("a", "one", "s1"));
    held.record(&mine("b", "one", "s2"));
    held.record(&mine("c", "two", "s1"));
    let of = |held: &AgentRequests, screen: &str| held.shown(screen).map(|shown| shown.request_id.clone());
    assert_eq!((of(&held, "one"), of(&held, "two")), (Some("b".to_owned()), Some("c".to_owned())));
    assert!(held.dismiss("one"));
    assert!(!held.dismiss("one"));
    held.record(&mine("d", "one", "s2"));
    assert!(held.add(mine("e", "three", "s1"), false, 0));
    assert!(held.forget_sessions(&["s1".to_owned()]));
    assert_eq!((of(&held, "one"), of(&held, "two"), held.iter().count()), (Some("d".to_owned()), None, 0));
    assert!(held.forget_all());
    assert_eq!(of(&held, "one"), None);
    assert!(!held.forget_all());
}

#[test]
fn only_what_is_for_the_new_workspace_is_kept() {
    let mut held = AgentRequests::default();
    assert!(held.add(request("a", "one", "1", 100), false, 0));
    assert!(held.add(AgentRequest { workspace_id: "other".into(), ..request("b", "two", "1", 100) }, true, 0));
    assert!(held.keep_workspace("other"));
    assert_eq!(ids(&held), ["b"]);
    assert!(!held.keep_workspace("other"));
}
