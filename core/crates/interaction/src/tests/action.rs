//! The action a user is asked to do: only its start ends it as started, once.

use std::sync::atomic::Ordering;
use std::time::Duration;

use fugue_platform::errcode::Code;

use super::{code, decision, native, relayed, Host};
use crate::{Answer, Binding, Choice, Kind, Outcome, Spec};

fn action(session: &str, attempt: &str) -> Spec {
    Spec {
        operation_id: format!("native:ask:{attempt}:1"),
        kind: Kind::Action,
        summary: "Send".to_string(),
        body: "Send the item.".to_string(),
        binding: Binding {
            session_id: session.to_string(),
            invocation_id: "ask".to_string(),
            attempt_id: attempt.to_string(),
            check_generation: 1,
            tool_name: "fugue_ui_request".to_string(),
            ..Binding::default()
        },
        ..Spec::default()
    }
}

#[test]
fn uia_e20_only_the_start_makes_a_request_started_and_only_once() {
    let host = Host::new();
    let ticket = host.open(action("s1", "a1"));
    let id = &ticket.request_id;
    assert_eq!(ticket.offered(), [Outcome::Denied]);
    for claimed in [Outcome::Started, Outcome::Answered, Outcome::AllowedOnce, Outcome::Cancelled] {
        assert_eq!(code(host.answer(id, claimed, "")), Code::InteractionOptionNotOffered);
    }
    // A no says no more than that.
    let mut worded = decision(id, Outcome::Denied, "");
    worded.text = "because".to_string();
    let mut answering = decision(id, Outcome::Denied, "");
    answering.answers = vec![Answer::default()];
    for said in [worded, answering] {
        assert_eq!(code(host.owner.answer(said)), Code::InvalidArgument);
    }
    assert_eq!(code(host.answer(id, Outcome::Denied, "x")), Code::InteractionOptionNotOffered);
    let card = host.open(native("s1", "c1"));
    assert_eq!(code(host.owner.start(&card.request_id)), Code::InteractionOptionNotOffered);
    assert_eq!(code(host.owner.start("no-such")), Code::InteractionNotFound);
    // Two starts at once: one wins.
    let won = std::thread::scope(|scope| {
        let starts: Vec<_> = (0..8).map(|_| scope.spawn(|| host.owner.start(id).is_ok())).collect();
        starts.into_iter().map(|start| u32::from(start.join().unwrap())).sum::<u32>()
    });
    assert_eq!(won, 1);
    assert_eq!(code(host.owner.start(id)), Code::InteractionAlreadyAnswered);
    assert_eq!(code(host.answer(id, Outcome::Denied, "")), Code::InteractionAlreadyAnswered);
    let resolved: Vec<String> = host.events().into_iter().filter(|line| line.starts_with("resolved")).collect();
    assert_eq!(resolved, [format!("resolved {id} started")]);
}

#[test]
fn uia_e20_a_declined_request_is_never_started() {
    let host = Host::new();
    let ticket = host.open(action("s1", "a1"));
    host.answer(&ticket.request_id, Outcome::Denied, "").unwrap();
    assert_eq!(code(host.owner.start(&ticket.request_id)), Code::InteractionAlreadyAnswered);
    assert_eq!(host.owner.lookup(&ticket.request_id).unwrap().outcome(), Some(Outcome::Denied));
}

#[test]
fn an_action_that_ended_keeps_nothing_of_what_it_would_do() {
    let host = Host::new();
    let body = |id: &str| host.owner.lookup(id).unwrap().request.body.clone();
    let waiting = host.open(action("s1", "a1")).request_id;
    assert_eq!(body(&waiting), "Send the item.");
    host.owner.start(&waiting).unwrap();
    assert_eq!(body(&waiting), "");
    // It is still read back by its operation, and no other may take that.
    let (again, opened) = host.owner.ensure(action("s1", "a1")).unwrap();
    assert_eq!((again.request_id, again.resolution.map(|end| end.outcome), opened), (waiting, Some(Outcome::Started), false));
    let other = Spec { summary: "Drop".to_string(), ..action("s1", "a1") };
    assert_eq!(code(host.owner.ensure(other)), Code::AlreadyExists);
    // One that ends as it is opened, too.
    host.lock_vault();
    let refused = host.open(action("s1", "a2")).request_id;
    assert_eq!(body(&refused), "");
}

#[test]
fn uia_e21_a_start_past_the_deadline_expires_the_request() {
    let host = Host::new();
    let mut spec = action("s1", "a1");
    spec.expires_at = Some(host.clock_in(30 * 60));
    let early = host.open(spec);
    host.clock.advance(Duration::from_secs(29 * 60));
    host.owner.start(&early.request_id).unwrap();
    // What was started does not expire.
    host.clock.advance(Duration::from_secs(2 * 60));
    assert_eq!(host.owner.lookup(&early.request_id).unwrap().outcome(), Some(Outcome::Started));

    let mut spec = action("s1", "a2");
    spec.expires_at = Some(host.clock_in(30 * 60));
    let late = host.open(spec);
    host.clock.advance(Duration::from_secs(31 * 60));
    assert_eq!(code(host.owner.start(&late.request_id)), Code::DeadlineExceeded);
    assert_eq!(host.owner.lookup(&late.request_id).unwrap().outcome(), Some(Outcome::Expired));
}

#[test]
fn uia_e23_a_lock_a_stop_and_the_end_of_a_session_withdraw_what_waits() {
    let outcome = |host: &Host, id: &str| host.owner.lookup(id).and_then(|ticket| ticket.outcome());
    let host = Host::new();
    // No end of a turn takes an action: it belongs to none.
    let first = host.open(action("s1", "a1")).request_id;
    let other = host.open(action("s2", "a2")).request_id;
    host.owner.cancel_turn("s1", "t1");
    host.owner.withdraw_turn("s1", "t1");
    assert_eq!(outcome(&host, &first), None);
    // The user's stop takes the actions of one session, and leaves its cards to their turns.
    let card = host.open(native("s1", "c1")).request_id;
    host.owner.withdraw_actions("s1");
    assert_eq!(outcome(&host, &first), Some(Outcome::Cancelled));
    assert_eq!((outcome(&host, &card), outcome(&host, &other)), (None, None));

    let second = host.open(action("s1", "a3")).request_id;
    host.owner.reset_session("s1");
    assert_eq!(outcome(&host, &second), Some(Outcome::Cancelled));

    // A vault that reads locked starts nothing, before its guard has run.
    host.unlocked.store(false, Ordering::SeqCst);
    assert_eq!(code(host.owner.start(&other)), Code::FailedPrecondition);
    host.lock_vault();
    assert_eq!(outcome(&host, &other), Some(Outcome::Cancelled));
    assert_eq!(host.open(action("s1", "a4")).outcome(), Some(Outcome::Unavailable));
    host.unlock_vault();
    let last = host.open(action("s1", "a5")).request_id;
    host.owner.shutdown();
    assert_eq!(outcome(&host, &last), Some(Outcome::Cancelled));
    assert_eq!(code(host.owner.start(&last)), Code::InteractionAlreadyAnswered);
}

#[test]
fn uia_e24_an_action_and_an_approval_card_wait_side_by_side() {
    let host = Host::new();
    host.open(action("s1", "a1"));
    // One action of a session waits; its card and another session's action are not in its way.
    assert_eq!(code(host.owner.ensure(action("s1", "a2"))), Code::FailedPrecondition);
    host.open(native("s1", "c1"));
    host.open(action("s2", "a3"));
    assert_eq!(code(host.owner.ensure(native("s1", "c2"))), Code::FailedPrecondition);
    // And the other way round: a waiting card keeps no action out.
    host.open(native("s3", "c3"));
    host.open(action("s3", "a4"));
}

#[test]
fn a_request_of_an_action_holds_nothing_to_choose_and_is_no_vendors() {
    let host = Host::new();
    let mut offering = action("s1", "a1");
    offering.offers = vec![Outcome::AllowedOnce];
    let mut choosing = action("s1", "a1");
    choosing.options = vec![Choice { id: "x".into(), label: "X".into(), ..Choice::default() }];
    let mut detailed = action("s1", "a1");
    detailed.detail = "shown".to_string();
    let mut vendors = relayed("s1", "t1", "r1", "ls");
    vendors.kind = Kind::Action;
    // Or the refusal of a detail would answer first.
    vendors.detail = String::new();
    for spec in [offering, choosing, detailed, vendors] {
        assert_eq!(code(host.owner.ensure(spec)), Code::InvalidArgument);
    }
    let mut long = action("s1", "a1");
    long.body = "x".repeat(crate::MAX_PROMPT_BYTES + 1);
    assert!(host.owner.ensure(long).is_err());
}
