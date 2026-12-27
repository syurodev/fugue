use std::time::Duration;

use fugue_platform::errcode::Code;

use super::{code, decision, native, relayed, Host};
use crate::{Kind, Outcome, Question, MAX_PENDING_PER_HOST};

#[test]
fn an_answer_is_delivered_once_and_only_for_its_own_request() {
    let host = Host::new();
    let ticket = host.open(relayed("s1", "t1", "r1", "ls"));
    assert_eq!(code(host.owner.take_relayed(&ticket.request_id)), Code::FailedPrecondition);
    host.answer(&ticket.request_id, Outcome::Answered, "allow").unwrap();
    let taken = host.owner.take_relayed(&ticket.request_id).unwrap();
    assert_eq!(taken.resolution.unwrap().selected_option, "allow");
    assert_eq!(code(host.owner.take_relayed(&ticket.request_id)), Code::InteractionNotFound);
    assert_eq!(host.events(), ["requested id-1", "resolved id-1 answered"]);
}

#[test]
fn a_second_answer_and_an_unknown_request_change_nothing() {
    let host = Host::new();
    let ticket = host.open(relayed("s1", "t1", "r1", "ls"));
    host.answer(&ticket.request_id, Outcome::Denied, "").unwrap();
    assert_eq!(code(host.answer(&ticket.request_id, Outcome::Answered, "allow")), Code::InteractionAlreadyAnswered);
    assert_eq!(code(host.answer("never-relayed", Outcome::Answered, "allow")), Code::InteractionNotFound);
    assert_eq!(host.owner.lookup(&ticket.request_id).unwrap().outcome(), Some(Outcome::Denied));
}

#[test]
fn an_answer_for_another_host_start_is_refused() {
    let host = Host::new();
    let ticket = host.open(relayed("s1", "t1", "r1", "ls"));
    for incarnation in ["host-0", ""] {
        let mut answer = decision(&ticket.request_id, Outcome::Answered, "allow");
        answer.incarnation = incarnation.to_string();
        assert_eq!(code(host.owner.answer(answer)), Code::InteractionStaleIncarnation);
    }
    assert_eq!(host.owner.lookup(&ticket.request_id).unwrap().outcome(), None);
}

#[test]
fn only_what_was_offered_can_be_answered() {
    let host = Host::new();
    let ticket = host.open(relayed("s1", "t1", "r1", "ls"));
    let id = &ticket.request_id;
    for outcome in [Outcome::AllowedOnce, Outcome::AllowedSession, Outcome::Cancelled, Outcome::Expired, Outcome::Unavailable] {
        assert_eq!(code(host.answer(id, outcome, "")), Code::InteractionOptionNotOffered);
    }
    assert_eq!(code(host.answer(id, Outcome::Answered, "allow_always")), Code::InteractionOptionNotOffered);
    assert_eq!(code(host.answer(id, Outcome::Answered, "")), Code::InvalidArgument);
    assert_eq!(code(host.answer(id, Outcome::Denied, "allow")), Code::InvalidArgument);
    assert_eq!(host.owner.lookup(id).unwrap().outcome(), None);
}

#[test]
fn a_late_answer_expires_the_request() {
    let host = Host::new();
    let mut spec = relayed("s1", "t1", "r1", "ls");
    spec.expires_at = Some(host.clock_in(10));
    let ticket = host.open(spec);
    host.clock.advance(Duration::from_secs(10));
    assert_eq!(code(host.answer(&ticket.request_id, Outcome::Answered, "allow")), Code::DeadlineExceeded);
    assert_eq!(host.owner.lookup(&ticket.request_id).unwrap().outcome(), Some(Outcome::Expired));
    assert!(host.owner.pending().is_empty());
}

#[test]
fn an_answer_not_delivered_before_the_deadline_is_dropped() {
    let host = Host::new();
    let mut spec = relayed("s1", "t1", "r1", "ls");
    spec.expires_at = Some(host.clock_in(10));
    let ticket = host.open(spec);
    host.answer(&ticket.request_id, Outcome::Answered, "allow").unwrap();
    host.clock.advance(Duration::from_secs(10));
    assert!(host.owner.take_relayed(&ticket.request_id).is_err());
    assert!(host.owner.take_relayed(&ticket.request_id).is_err());
}

#[test]
fn the_timer_finds_and_ends_the_nearest_deadline() {
    let host = Host::new();
    let mut spec = relayed("s1", "t1", "r1", "ls");
    spec.expires_at = Some(host.clock_in(60));
    let ticket = host.open(spec);
    host.open(relayed("s1", "t1", "r2", "ls"));
    assert_eq!(host.owner.next_expiry(), Some(Duration::from_secs(60)));
    host.clock.advance(Duration::from_secs(61));
    host.owner.expire_due();
    assert_eq!(host.owner.next_expiry(), None);
    assert_eq!(host.owner.lookup(&ticket.request_id).unwrap().outcome(), Some(Outcome::Expired));
    assert_eq!(host.owner.pending().len(), 1);
}

#[test]
fn a_locked_vault_allows_nothing() {
    let host = Host::new();
    let waiting = host.open(relayed("s1", "t1", "r1", "ls"));
    let answered = host.open(relayed("s1", "t1", "r2", "ls"));
    host.answer(&answered.request_id, Outcome::Answered, "allow").unwrap();
    host.lock_vault();
    assert!(host.owner.take_relayed(&answered.request_id).is_err());
    assert!(host.answer(&waiting.request_id, Outcome::Answered, "allow").is_err());
    assert_eq!(host.open(relayed("s1", "t1", "r3", "ls")).outcome(), Some(Outcome::Unavailable));
    host.unlock_vault();
    assert_eq!(code(host.owner.take_relayed(&answered.request_id)), Code::InteractionNotFound);
    assert_eq!(code(host.answer(&waiting.request_id, Outcome::Answered, "allow")), Code::InteractionNotFound);
}

#[test]
fn a_vault_that_reads_locked_refuses_before_its_guard_runs() {
    let host = Host::new();
    let waiting = host.open(relayed("s1", "t1", "r1", "ls"));
    let answered = host.open(relayed("s1", "t1", "r2", "ls"));
    host.answer(&answered.request_id, Outcome::Answered, "allow").unwrap();
    host.unlocked.store(false, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(code(host.answer(&waiting.request_id, Outcome::Answered, "allow")), Code::FailedPrecondition);
    assert_eq!(code(host.owner.take_relayed(&answered.request_id)), Code::FailedPrecondition);
    host.answer(&waiting.request_id, Outcome::Denied, "").unwrap();
}

#[test]
fn a_stop_drops_what_was_asked_and_answered() {
    let host = Host::new();
    let waiting = host.open(relayed("s1", "t1", "r1", "ls"));
    let answered = host.open(relayed("s1", "t1", "r2", "ls"));
    let other = host.open(relayed("s2", "t1", "r1", "ls"));
    host.answer(&answered.request_id, Outcome::Answered, "allow").unwrap();
    host.owner.cancel_turn("s1", "t1");
    assert_eq!(code(host.answer(&waiting.request_id, Outcome::Answered, "allow")), Code::InteractionNotFound);
    assert_eq!(code(host.owner.take_relayed(&answered.request_id)), Code::InteractionNotFound);
    let late = host.open(relayed("s1", "t1", "r9", "ls"));
    assert_eq!(late.outcome(), Some(Outcome::Cancelled));
    assert!(late.resolution.unwrap().turn_cancelled);
    // A later turn does not bring the stopped one back.
    host.open(relayed("s1", "t2", "r10", "ls"));
    assert_eq!(host.open(relayed("s1", "t1", "r11", "ls")).outcome(), Some(Outcome::Cancelled));
    assert_eq!(host.owner.lookup(&other.request_id).unwrap().outcome(), None);
}

#[test]
fn a_withdrawn_request_cannot_be_answered() {
    let host = Host::new();
    let waiting = host.open(relayed("s1", "t1", "r1", "ls"));
    let answered = host.open(relayed("s1", "t1", "r2", "ls"));
    host.answer(&answered.request_id, Outcome::Answered, "allow").unwrap();
    host.owner.cancel_vendor_request("s1", "r1");
    host.owner.cancel_vendor_request("s1", "r2");
    assert_eq!(code(host.answer(&waiting.request_id, Outcome::Answered, "allow")), Code::InteractionNotFound);
    assert_eq!(code(host.owner.take_relayed(&answered.request_id)), Code::InteractionNotFound);
}

#[test]
fn a_reused_vendor_request_id_with_other_content_allows_neither() {
    let host = Host::new();
    let first = host.open(relayed("s1", "t1", "r1", "ls"));
    assert_eq!(code(host.owner.ensure(relayed("s1", "t1", "r1", "rm -rf /"))), Code::AlreadyExists);
    assert_eq!(code(host.answer(&first.request_id, Outcome::Answered, "allow")), Code::InteractionNotFound);
    assert!(host.owner.pending().is_empty());

    let second = host.open(relayed("s1", "t1", "r2", "ls"));
    host.answer(&second.request_id, Outcome::Answered, "allow").unwrap();
    assert_eq!(code(host.owner.ensure(relayed("s1", "t1", "r2", "rm -rf /"))), Code::AlreadyExists);
    assert_eq!(code(host.owner.take_relayed(&second.request_id)), Code::InteractionNotFound);
}

#[test]
fn the_same_request_again_is_read_back_and_not_asked_twice() {
    let host = Host::new();
    let first = host.open(relayed("s1", "t1", "r1", "ls"));
    let (again, created) = host.owner.ensure(relayed("s1", "t1", "r1", "ls")).unwrap();
    assert!(!created);
    assert_eq!(again.request_id, first.request_id);
    assert_eq!(host.owner.pending().len(), 1);
}

#[test]
fn the_end_of_a_session_and_of_the_host_cancels_everything() {
    let host = Host::new();
    let gone = host.open(relayed("s1", "t1", "r1", "ls"));
    let kept = host.open(relayed("s2", "t1", "r1", "ls"));
    host.owner.reset_session("s1");
    assert_eq!(code(host.answer(&gone.request_id, Outcome::Answered, "allow")), Code::InteractionNotFound);
    host.answer(&kept.request_id, Outcome::Answered, "allow").unwrap();
    host.owner.shutdown();
    assert_eq!(code(host.owner.take_relayed(&kept.request_id)), Code::InteractionNotFound);
    assert_eq!(host.open(relayed("s2", "t1", "r2", "ls")).outcome(), Some(Outcome::Cancelled));
}

#[test]
fn open_requests_are_bounded_per_session_and_in_all() {
    let host = Host::new();
    host.open(native("s1", "a1"));
    assert_eq!(code(host.owner.ensure(native("s1", "a2"))), Code::FailedPrecondition);
    for session in 0..MAX_PENDING_PER_HOST - 1 {
        host.open(relayed(&format!("v{}", session / crate::MAX_PENDING_RELAYED_PER_SESSION), "t", &format!("r{session}"), "ls"));
    }
    assert_eq!(code(host.owner.ensure(relayed("other", "t", "r", "ls"))), Code::FailedPrecondition);
    let full = Host::new();
    for request in 0..crate::MAX_PENDING_RELAYED_PER_SESSION {
        full.open(relayed("s1", "t", &format!("r{request}"), "ls"));
    }
    assert_eq!(code(full.owner.ensure(relayed("s1", "t", "over", "ls"))), Code::FailedPrecondition);
    full.open(relayed("s2", "t", "over", "ls"));
}

#[test]
fn resolved_requests_are_bounded_and_age_out() {
    let host = Host::new();
    let mut ids = Vec::new();
    for request in 0..=crate::MAX_RESOLVED {
        let ticket = host.open(relayed("s1", "t", &format!("r{request}"), "ls"));
        host.answer(&ticket.request_id, Outcome::Denied, "").unwrap();
        host.clock.advance(Duration::from_millis(1));
        ids.push(ticket.request_id);
    }
    assert!(host.owner.lookup(&ids[0]).is_none());
    assert!(host.owner.lookup(&ids[1]).is_some());
    host.clock.advance(crate::RESOLVED_RETENTION);
    assert!(host.owner.lookup(&ids[crate::MAX_RESOLVED]).is_none());
}

#[test]
fn a_request_past_the_limits_or_malformed_is_refused() {
    let host = Host::new();
    let mut spec = relayed("s1", "t1", "r1", "ls");
    spec.detail = "x".repeat(crate::MAX_RELAYED_DETAIL_BYTES + 1);
    assert_eq!(code(host.owner.ensure(spec)), Code::InteractionTextTooLarge);
    let mut spec = relayed("s1", "t1", "r1", "ls");
    spec.operation_id = "vendor:made:up:key".to_string();
    assert_eq!(code(host.owner.ensure(spec)), Code::InvalidArgument);
    let mut spec = relayed("s1", "t1", "r1", "ls");
    spec.options.clear();
    assert_eq!(code(host.owner.ensure(spec)), Code::InvalidArgument);
    let mut spec = relayed("s1", "t1", "r1", "ls");
    spec.kind = Kind::Question;
    spec.options.clear();
    spec.detail.clear();
    spec.questions = vec![Question { id: "q".to_string(), question: "?".to_string(), ..Question::default() }; crate::MAX_QUESTIONS + 1];
    assert_eq!(code(host.owner.ensure(spec)), Code::InvalidArgument);
    // A check of Fugue's own shows a detail on a confirm card alone, and a bounded one.
    let mut spec = native("s1", "a1");
    spec.detail = "x".repeat(crate::MAX_RELAYED_DETAIL_BYTES + 1);
    assert_eq!(code(host.owner.ensure(spec)), Code::InteractionTextTooLarge);
    let mut spec = native("s1", "a1");
    (spec.kind, spec.detail, spec.offers) = (Kind::Question, "shown".to_string(), Vec::new());
    spec.questions = vec![Question { id: "q".to_string(), question: "?".to_string(), ..Question::default() }];
    assert_eq!(code(host.owner.ensure(spec)), Code::InvalidArgument);
    assert!(host.events().is_empty());
}

#[test]
fn no_debug_output_holds_content() {
    let host = Host::new();
    let ticket = host.open(relayed("s1", "t1", "r1", "curl -H 'Authorization: hunter2'"));
    let printed = format!("{ticket:?} {:?}", ticket.request);
    assert!(!printed.contains("hunter2") && !printed.contains("curl"), "{printed}");
}

#[test]
fn overdue_requests_end_when_another_opens() {
    let host = Host::new();
    let mut spec = relayed("s1", "t1", "r1", "ls");
    spec.expires_at = Some(host.clock_in(10));
    let ticket = host.open(spec);
    host.clock.advance(Duration::from_secs(10));
    host.events();
    host.open(relayed("s1", "t1", "r2", "ls"));
    assert_eq!(host.events(), [format!("resolved {} expired", ticket.request_id), "requested id-2".to_string()]);
}

/// A list that leaves a request out comes with a sink that was told of its end: what a reader
/// pairs them as is never behind the list.
#[test]
fn what_waits_is_read_together_with_what_was_told() {
    let host = Host::new();
    let mut spec = relayed("s1", "t1", "r1", "ls");
    spec.expires_at = Some(host.clock_in(10));
    let ending = host.open(spec);
    let waiting = host.open(relayed("s1", "t1", "r2", "ls"));
    host.events();
    // No timer ran: the read itself ends what is past its deadline.
    host.clock.advance(Duration::from_secs(10));
    let (pending, told) = host.owner.pending_with(|| host.events());
    let listed: Vec<&str> = pending.iter().map(|ticket| ticket.request_id.as_str()).collect();
    assert_eq!(listed, [waiting.request_id.as_str()]);
    assert_eq!(told, [format!("resolved {} expired", ending.request_id)]);
}
