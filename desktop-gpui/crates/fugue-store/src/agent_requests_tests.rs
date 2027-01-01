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
        assert!(held.add(each, 0));
    }
    assert_eq!(held.place().len(), 3);
    assert!(held.add(request("d", "one", "1", 100), 0));
    assert_eq!(ids(&held), ["b", "c", "d"]);
    assert_eq!(held.place(), ["one"], "only the new one is looked at again");
}

#[test]
fn one_that_ran_out_is_refused_at_arrival_and_dropped_later() {
    let mut held = AgentRequests::default();
    assert!(!held.add(request("late", "one", "1", 100), 100));
    assert!(held.add(request("a", "one", "1", 100), 99));
    assert!(held.add(request("b", "one", "2", 200), 99));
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
        assert!(held.add(request(&n.to_string(), "one", &n.to_string(), 100), 0));
    }
    assert_eq!(held.iter().count(), MAX_HELD);
    assert!(held.take("0", 0).is_none(), "the oldest gave way");
    assert_eq!(held.take("5", 0).map(|request| request.request_id), Some("5".to_owned()));
    assert!(held.take("5", 0).is_none());
    assert!(held.clear());
    assert!(!held.clear());
}

#[test]
fn one_that_asks_stays_asking_until_it_is_taken() {
    let mut held = AgentRequests::default();
    assert!(held.add(request("a", "one", "1", 100), 0));
    assert!(held.ask("a"));
    assert!(!held.ask("a"), "said once");
    assert!(!held.ask("none"));
    assert_eq!((held.waiting(true).count(), held.waiting(false).count()), (1, 0));
    assert!(held.take("a", 0).is_some());
}
