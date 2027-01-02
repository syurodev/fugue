//! Newest wins, expiry and the bound.

use std::collections::BTreeMap;
use std::rc::Rc;

use fugue_hostlink::{AgentField, AgentFieldKind, AgentFieldRole, AgentLoad, AgentRequest, AgentValue};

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
        vault: Default::default(),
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
    assert_eq!(held.take("5", 0).map(|request| request.request_id.clone()), Some("5".to_owned()));
    assert!(held.take("5", 0).is_none());
    assert!(held.clear());
    assert!(!held.clear());
}

#[test]
fn one_that_asks_keeps_its_reason_until_it_is_answered() {
    let (unsaved, saved_item) = (
        AskReason { unsaved: true, saved_item: false, elsewhere: false },
        AskReason { unsaved: false, saved_item: true, elsewhere: false },
    );
    let mut held = AgentRequests::default();
    assert!(held.add(request("a", "one", "1", 100), false, 0));
    held.placed("a");
    assert!(!held.accept("a", 0), "nothing was asked");
    assert!(held.ask("a", saved_item));
    assert!(!held.ask("a", unsaved), "the first question stands");
    assert!(!held.ask("none", unsaved));
    let asking: Vec<AskReason> = held.asking().map(|(_, reason)| reason).collect();
    assert_eq!((asking, held.waiting().count()), (vec![saved_item], 0));
    assert!(held.accept("a", 0));
    assert_eq!(held.asking().count(), 0);
    let agreed: Vec<AskReason> = held.waiting().map(|(_, agreed, _)| agreed).collect();
    assert_eq!((agreed, held.unplaced().count()), (vec![saved_item], 1), "a closed slot opens again");
    // A second yes adds to the first.
    assert!(held.ask("a", unsaved));
    assert!(held.accept("a", 0));
    let agreed: Vec<AskReason> = held.waiting().map(|(_, agreed, _)| agreed).collect();
    assert_eq!(agreed, [AskReason { unsaved: true, saved_item: true, elsewhere: false }]);
    assert!(held.ask("a", unsaved));
    // The first yes gave it the time to reach its screen.
    assert!(!held.accept("a", ANSWERED_MS), "a yes that comes too late shows nothing");
}

const UNSAVED: AskReason = AskReason { unsaved: true, saved_item: false, elsewhere: false };

#[test]
fn a_question_on_screen_waits_for_its_answer_and_one_off_screen_runs_out() {
    let mut held = AgentRequests::default();
    assert!(held.add(request("seen", "one", "1", 100), false, 0));
    assert!(held.add(request("unseen", "two", "1", 100), false, 0));
    assert!(held.ask("seen", UNSAVED) && held.ask("unseen", UNSAVED));
    assert!(held.set_on_screen(&["seen".to_owned()]));
    assert!(!held.set_on_screen(&["seen".to_owned()]), "nothing changed");
    assert_eq!(held.next_expiry(), Some(100), "that of the one not seen");
    assert!(held.expire(1_000_000));
    assert_eq!((ids(&held), held.next_expiry()), (vec!["seen"], None));
    // The yes works however late, and the request then has its time to reach the screen.
    assert!(held.accept("seen", 1_000_000));
    assert_eq!(held.next_expiry(), Some(1_000_000 + ANSWERED_MS));
    assert_eq!(held.take("seen", 1_000_000 + ANSWERED_MS - 1).map(|request| request.request_id.clone()), Some("seen".to_owned()));
}

#[test]
fn a_question_that_leaves_the_screen_after_its_time_is_gone() {
    let mut held = AgentRequests::default();
    assert!(held.add(request("a", "one", "1", 100), false, 0));
    assert!(held.ask("a", UNSAVED));
    assert!(held.set_on_screen(&["a".to_owned()]));
    assert!(held.take("a", 500).is_some(), "a no works too");
    assert!(held.add(request("b", "one", "1", 100), false, 0));
    assert!(held.ask("b", UNSAVED));
    assert!(held.set_on_screen(&["b".to_owned()]));
    assert!(held.set_on_screen(&[]));
    assert!(held.expire(100));
    assert!(ids(&held).is_empty());
}

#[test]
fn only_a_request_that_asks_can_be_on_screen() {
    let mut held = AgentRequests::default();
    assert!(held.add(request("a", "one", "1", 100), false, 0));
    assert!(!held.set_on_screen(&["a".to_owned()]));
    assert!(held.expire(100), "one that only waits for its slot runs out");
}

#[test]
fn a_newer_one_replaces_a_question_and_the_bound_spares_the_one_on_screen() {
    let mut held = AgentRequests::default();
    assert!(held.add(request("a", "one", "1", 100), false, 0));
    assert!(held.ask("a", UNSAVED));
    assert!(held.set_on_screen(&["a".to_owned()]));
    for n in 0..MAX_HELD {
        assert!(held.add(request(&n.to_string(), "two", &n.to_string(), 100), false, 0));
    }
    assert!(ids(&held).contains(&"a") && !ids(&held).contains(&"0"), "{:?}", ids(&held));
    assert!(held.add(request("newer", "one", "1", 100), false, 0));
    assert!(!ids(&held).contains(&"a"));
    assert_eq!(held.asking().count(), 0);
}

#[test]
fn what_a_screen_was_given_is_kept_whole_one_for_each_until_it_is_forgotten() {
    let mut held = AgentRequests::default();
    let mine =
        |id: &str, screen: &str, session: &str| Rc::new(AgentRequest { session_id: session.into(), ..request(id, screen, "1", 100) });
    held.record(mine("a", "one", "s1"), false);
    held.record(mine("b", "one", "s2"), false);
    held.record(mine("c", "two", "s1"), false);
    let has = |held: &AgentRequests, id: &str| held.shown(id).map(|shown| (shown.screen.clone(), shown.workspace_id.clone()));
    // The next one of a screen leaves the one before: only what no view holds goes, and `keep_shown` says what.
    assert!(has(&held, "a").is_some() && has(&held, "b").is_some());
    assert!(held.keep_shown(&["b".to_owned(), "c".to_owned()]));
    assert_eq!(has(&held, "a"), None);
    assert_eq!(has(&held, "b"), Some(("one".to_owned(), "ws".to_owned())));
    // A closed banner is remembered; the request stays, for what the page still holds.
    assert!(!held.dismissed("b"));
    assert!(held.dismiss("b"));
    assert!(!held.dismiss("b"));
    assert!(held.dismissed("b") && has(&held, "b").is_some());
    held.record(mine("d", "one", "s2"), false);
    assert!(held.add(AgentRequest { session_id: "s1".into(), ..request("e", "three", "1", 100) }, false, 0));
    // A session that goes takes what it asks for; a page it filled is still filled.
    assert!(held.forget_sessions(&["s1".to_owned()]));
    assert_eq!((ids(&held).len(), has(&held, "c").is_some()), (0, true));
    assert!(!held.forget_sessions(&["s1".to_owned()]));
    held.record(mine("f", "two", "s2"), false);
    assert!(held.keep_shown(&["f".to_owned()]));
    assert!(!held.keep_shown(&["f".to_owned()]));
    assert_eq!((has(&held, "d"), has(&held, "f").is_some()), (None, true));
    assert!(held.forget_all(None));
    assert_eq!(has(&held, "f"), None);
    assert!(!held.forget_all(None));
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

#[test]
fn a_draft_that_takes_the_place_of_one_on_screen_is_newer() {
    let field = AgentField {
        name: "name".into(),
        label: String::new(),
        kind: AgentFieldKind::Text,
        role: AgentFieldRole::None,
        syntax: String::new(),
        value: AgentValue::Text("x".into()),
    };
    let draft = |id: &str, item: &str| AgentRequest { draft: vec![field.clone()], ..request(id, "one", item, 100) };
    let asked = AskReason { unsaved: false, saved_item: true, elsewhere: false };
    let mut held = AgentRequests::default();
    // One nobody saw is replaced in silence.
    assert!(held.add(draft("a", "1"), false, 0) && held.add(draft("b", "1"), false, 0));
    assert!(!held.newer("b"));
    assert!(held.ask("b", asked));
    held.set_on_screen(&["b".to_owned()]);
    assert!(held.add(draft("c", "1"), false, 0));
    assert!(held.newer("c") && !held.newer("b"));
    // And stays so, however often it is replaced before it is seen.
    assert!(held.add(draft("d", "1"), false, 0) && held.newer("d"));
    // One for another item is not in its place, and an open without values is no draft.
    assert!(held.add(draft("e", "2"), false, 0) && !held.newer("e"));
    assert!(held.add(request("f", "one", "1", 100), false, 0) && !held.newer("f"));
    // Over a page that holds an agent's draft.
    held.record(Rc::new(draft("g", "3")), false);
    assert!(held.add(draft("h", "3"), false, 0) && held.newer("h"));
}
