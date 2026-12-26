//! One test per protection that a single change could take away without another test noticing.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use fugue_platform::clock::FakeClock;
use fugue_platform::errcode::Code;
use fugue_platform::ids::Sequence;
use fugue_platform::redact::Secret;

use super::{choice, code, decision, native, relayed, Host};
use crate::{Answer, Binding, Config, Event, Kind, Outcome, Owner, Question, Spec};

fn receipt(host: &Host, spec: &Spec) -> String {
    let ticket = host.open(spec.clone());
    host.answer(&ticket.request_id, Outcome::AllowedOnce, "").unwrap().resolution.unwrap().receipt_id
}

#[test]
fn a_receipt_is_good_for_no_other_field_of_the_binding() {
    let changes: [fn(&mut Binding); 9] = [
        |b| b.session_id = "s2".to_string(),
        |b| b.workspace_id = "w2".to_string(),
        |b| b.invocation_id = "other".to_string(),
        |b| b.attempt_id = "a2".to_string(),
        |b| b.check_generation = 2,
        |b| b.tool_name = "other".to_string(),
        |b| b.grant_scope_key = "secret:b".to_string(),
        |b| b.target_revision = "r2".to_string(),
        |b| b.env_tag = "prod".to_string(),
    ];
    for (at, change) in changes.into_iter().enumerate() {
        let host = Host::new();
        let spec = native("s1", "a1");
        let id = receipt(&host, &spec);
        let mut other = spec.binding;
        change(&mut other);
        assert_eq!(code(host.owner.claim_receipt(&id, Kind::Confirm, &other)), Code::PermissionDenied, "field {at}");
    }
}

#[test]
fn an_expired_receipt_runs_nothing() {
    let host = Host::new();
    let mut spec = native("s1", "a1");
    spec.expires_at = Some(host.clock_in(10));
    let id = receipt(&host, &spec);
    host.clock.advance(Duration::from_secs(10));
    assert_eq!(code(host.owner.claim_receipt(&id, Kind::Confirm, &spec.binding)), Code::DeadlineExceeded);
}

#[test]
fn a_receipt_is_refused_while_the_vault_reads_locked() {
    let host = Host::new();
    let spec = native("s1", "a1");
    let id = receipt(&host, &spec);
    host.unlocked.store(false, Ordering::SeqCst);
    assert_eq!(code(host.owner.claim_receipt(&id, Kind::Confirm, &spec.binding)), Code::FailedPrecondition);
}

#[test]
fn a_receipt_from_a_grant_dies_with_the_workspace_configuration() {
    let host = Host::new();
    let ticket = host.open(native("s1", "a1"));
    host.answer(&ticket.request_id, Outcome::AllowedSession, "").unwrap();
    let granted = host.open(native("s1", "a2"));
    let id = granted.resolution.unwrap().receipt_id;
    host.owner.invalidate_workspace_grants("w1");
    let spec = native("s1", "a2");
    assert_eq!(code(host.owner.claim_receipt(&id, Kind::Confirm, &spec.binding)), Code::NotFound);
    assert_eq!(host.owner.lookup(&granted.request_id).unwrap().outcome(), Some(Outcome::Cancelled));
}

#[test]
fn another_content_under_one_operation_is_refused_in_every_part() {
    let changes: [fn(&mut Spec); 5] = [
        |spec| spec.summary = "Write".to_string(),
        |spec| spec.options.push(choice("allow_always")),
        |spec| spec.options[0].label = "Deny".repeat(2),
        |spec| spec.binding.tool_name = "Write".to_string(),
        |spec| spec.binding.workspace_id = "w9".to_string(),
    ];
    for (at, change) in changes.into_iter().enumerate() {
        let host = Host::new();
        host.open(relayed("s1", "t1", "r1", "ls"));
        let mut spec = relayed("s1", "t1", "r1", "ls");
        change(&mut spec);
        assert_eq!(code(host.owner.ensure(spec)), Code::AlreadyExists, "change {at}");
    }
}

#[test]
fn a_target_that_now_asks_every_time_loses_its_grant() {
    let host = Host::new();
    let mut spec = native("s1", "a1");
    spec.binding.has_target = true;
    spec.binding.env_tag = "dev".to_string();
    let ticket = host.open(spec.clone());
    host.answer(&ticket.request_id, Outcome::AllowedSession, "").unwrap();
    assert!(host.owner.has_grant(&spec.binding));
    host.tags.confirm.store(true, Ordering::SeqCst);
    assert!(!host.owner.has_grant(&spec.binding));
}

#[test]
fn a_grant_is_not_used_by_a_check_that_does_not_offer_one() {
    let host = Host::new();
    let ticket = host.open(native("s1", "a1"));
    host.answer(&ticket.request_id, Outcome::AllowedSession, "").unwrap();
    let mut spec = native("s1", "a2");
    spec.offers = vec![Outcome::AllowedOnce];
    assert_eq!(host.open(spec).outcome(), None);
}

#[test]
fn a_secret_answer_leaves_only_through_the_delivery_to_the_vendor() {
    let host = Host::new();
    let mut spec = relayed("s1", "t1", "r1", "");
    spec.kind = Kind::Question;
    spec.options.clear();
    spec.questions = vec![Question { id: "key".to_string(), question: "Key?".to_string(), secret: true, ..Question::default() }];
    let ticket = host.open(spec.clone());
    let mut answer = decision(&ticket.request_id, Outcome::Answered, "");
    answer.answers =
        vec![Answer { question_id: "key".to_string(), secret_value: Some(Secret::new(b"hunter2".to_vec())), ..Answer::default() }];
    let held = |ticket: crate::Ticket| ticket.resolution.unwrap().answers[0].secret_value.is_some();
    assert!(!held(host.owner.answer(answer).unwrap()));
    assert!(!held(host.owner.lookup(&ticket.request_id).unwrap()));
    assert!(!held(host.owner.ensure(spec).unwrap().0));
    assert!(held(host.owner.take_relayed(&ticket.request_id).unwrap()));
}

#[test]
fn an_option_is_chosen_at_most_once() {
    let host = Host::new();
    let mut spec = relayed("s1", "t1", "r1", "");
    spec.kind = Kind::Question;
    spec.options.clear();
    spec.questions = vec![Question {
        id: "q".to_string(),
        question: "?".to_string(),
        options: vec![choice("x"), choice("y")],
        multi_select: true,
        ..Question::default()
    }];
    let ticket = host.open(spec);
    let mut answer = decision(&ticket.request_id, Outcome::Answered, "");
    answer.answers = vec![Answer { question_id: "q".to_string(), option_ids: vec!["x".to_string(), "x".to_string()], ..Answer::default() }];
    assert_eq!(code(host.owner.answer(answer)), Code::InteractionOptionNotOffered);
}

#[test]
fn a_check_of_fugues_own_tool_is_never_delivered_to_a_vendor() {
    let host = Host::new();
    let ticket = host.open(native("s1", "a1"));
    host.answer(&ticket.request_id, Outcome::AllowedOnce, "").unwrap();
    assert_eq!(code(host.owner.take_relayed(&ticket.request_id)), Code::FailedPrecondition);
}

#[test]
fn a_deadline_passes_when_either_clock_says_so() {
    // The wall clock stands still or was set back; the time since boot goes on.
    let host = Host::new();
    let mut spec = relayed("s1", "t1", "r1", "ls");
    spec.expires_at = Some(host.clock_in(60));
    let ticket = host.open(spec);
    host.uptime.fetch_add(59, Ordering::SeqCst);
    assert_eq!(host.owner.next_expiry(), Some(Duration::from_secs(1)));
    host.uptime.fetch_add(1, Ordering::SeqCst);
    assert!(host.owner.pending().is_empty());
    assert_eq!(code(host.answer(&ticket.request_id, Outcome::Answered, "allow")), Code::DeadlineExceeded);
    // And the other way round: the wall clock alone.
    let mut spec = relayed("s1", "t1", "r2", "ls");
    spec.expires_at = Some(host.clock_in(60));
    let ticket = host.open(spec);
    host.clock.advance(Duration::from_secs(60));
    assert_eq!(code(host.answer(&ticket.request_id, Outcome::Answered, "allow")), Code::DeadlineExceeded);
    assert!(crate::since_boot() > Duration::ZERO);
}

/// A way a request is taken back, and what is said of it.
type End = (fn(&Host), &'static str);

#[test]
fn what_is_taken_back_after_an_answer_is_said() {
    let ends: [End; 4] = [
        (|host| host.owner.cancel_vendor_request("s1", "r1"), "cancelled"),
        (|host| host.owner.cancel_turn("s1", "t1"), "cancelled"),
        (|host| host.owner.on_vault_locked(), "cancelled"),
        (
            |host| {
                host.owner.ensure(relayed("s1", "t1", "r1", "other")).unwrap_err();
            },
            "cancelled",
        ),
    ];
    for (end, outcome) in ends {
        let host = Host::new();
        let ticket = host.open(relayed("s1", "t1", "r1", "ls"));
        host.answer(&ticket.request_id, Outcome::Answered, "allow").unwrap();
        host.events();
        end(&host);
        assert_eq!(host.events(), [format!("resolved {} {outcome}", ticket.request_id)]);
    }
    // Delivered too late.
    let host = Host::new();
    let mut spec = relayed("s1", "t1", "r1", "ls");
    spec.expires_at = Some(host.clock_in(10));
    let ticket = host.open(spec);
    host.answer(&ticket.request_id, Outcome::Answered, "allow").unwrap();
    host.clock.advance(Duration::from_secs(10));
    host.events();
    host.owner.take_relayed(&ticket.request_id).unwrap_err();
    assert_eq!(host.events(), [format!("resolved {} expired", ticket.request_id)]);
    // Aged out, never fetched.
    let host = Host::new();
    let ticket = host.open(relayed("s1", "t1", "r1", "ls"));
    host.answer(&ticket.request_id, Outcome::Answered, "allow").unwrap();
    host.clock.advance(crate::RESOLVED_RETENTION);
    host.events();
    assert!(host.owner.lookup(&ticket.request_id).is_none());
    assert_eq!(host.events(), [format!("resolved {} cancelled", ticket.request_id)]);
}

#[test]
fn a_sink_that_fails_leaves_nothing_half_revoked() {
    let failing = Arc::new(AtomicBool::new(false));
    let armed = Arc::clone(&failing);
    let owner = Owner::new(Config {
        clock: Arc::new(FakeClock::new(UNIX_EPOCH)),
        uptime: Box::new(|| Duration::ZERO),
        ids: Arc::new(Sequence::new("id")),
        incarnation: "host-1".to_string(),
        tags: None,
        vault_unlocked: Box::new(|| true),
        events: Box::new(move |event| {
            if matches!(event, Event::Resolved(_)) && armed.load(Ordering::SeqCst) {
                std::panic::resume_unwind(Box::new("sink"));
            }
        }),
    });
    let open = |spec| owner.ensure(spec).unwrap().0.request_id;
    let granted = native("s1", "a1");
    let first = open(granted.clone());
    owner.answer(decision(&first, Outcome::AllowedSession, "")).unwrap();
    let waiting: Vec<String> = (0..3).map(|n| open(relayed("s1", "t1", &format!("r{n}"), "ls"))).collect();
    failing.store(true, Ordering::SeqCst);
    assert!(catch_unwind(AssertUnwindSafe(|| owner.on_vault_locked())).is_err());
    failing.store(false, Ordering::SeqCst);
    assert!(owner.pending().is_empty() && !owner.has_grant(&granted.binding));
    for id in waiting {
        assert_eq!(code(owner.answer(decision(&id, Outcome::Answered, "allow"))), Code::InteractionNotFound);
    }
}

#[test]
fn a_grant_without_a_target_covers_no_target_at_revision_zero() {
    let host = Host::new();
    let plain = native("s1", "a1");
    let ticket = host.open(plain.clone());
    host.answer(&ticket.request_id, Outcome::AllowedSession, "").unwrap();
    let mut targeted = native("s1", "a2");
    targeted.binding.has_target = true;
    assert!(host.owner.has_grant(&plain.binding) && !host.owner.has_grant(&targeted.binding));
    assert_eq!(host.open(targeted).outcome(), None);
}

#[test]
fn a_replacement_that_is_refused_still_ends_the_vendor_request() {
    let host = Host::new();
    let ticket = host.open(relayed("s1", "t1", "r1", "ls"));
    host.answer(&ticket.request_id, Outcome::Answered, "allow").unwrap();
    let too_large = relayed("s1", "t1", "r1", &"x".repeat(crate::MAX_RELAYED_DETAIL_BYTES + 1));
    assert_eq!(code(host.owner.ensure(too_large)), Code::InteractionTextTooLarge);
    assert_eq!(code(host.owner.take_relayed(&ticket.request_id)), Code::InteractionNotFound);
    // The same content again, refused or not, replaces nothing.
    let ticket = host.open(relayed("s1", "t1", "r2", "ls"));
    assert!(!host.owner.ensure(relayed("s1", "t1", "r2", "ls")).unwrap().1);
    assert!(host.owner.lookup(&ticket.request_id).is_some());
}

#[test]
fn the_receipt_of_a_native_question_hands_over_its_secret() {
    let host = Host::new();
    let mut spec = native("s1", "a1");
    spec.kind = Kind::Question;
    spec.offers.clear();
    spec.questions = vec![Question { id: "key".to_string(), question: "Key?".to_string(), secret: true, ..Question::default() }];
    let ticket = host.open(spec.clone());
    let mut answer = decision(&ticket.request_id, Outcome::Answered, "");
    answer.answers =
        vec![Answer { question_id: "key".to_string(), secret_value: Some(Secret::new(b"hunter2".to_vec())), ..Answer::default() }];
    let seen = host.owner.answer(answer).unwrap().resolution.unwrap();
    assert!(seen.answers[0].secret_value.is_none());
    let receipt = host.owner.claim_receipt(&seen.receipt_id, Kind::Question, &spec.binding).unwrap();
    assert_eq!(receipt.answers[0].secret_value.as_ref().map(|value| value.reveal().as_slice()), Some(&b"hunter2"[..]));
}

#[test]
fn an_answer_without_an_incarnation_is_refused_by_a_host_without_one() {
    let owner = Owner::new(Config {
        clock: Arc::new(FakeClock::new(UNIX_EPOCH)),
        uptime: Box::new(|| Duration::ZERO),
        ids: Arc::new(Sequence::new("id")),
        incarnation: String::new(),
        tags: None,
        vault_unlocked: Box::new(|| true),
        events: Box::new(|_| {}),
    });
    let id = owner.ensure(native("s1", "a1")).unwrap().0.request_id;
    let mut answer = decision(&id, Outcome::AllowedOnce, "");
    answer.incarnation.clear();
    assert_eq!(code(owner.answer(answer)), Code::InteractionStaleIncarnation);
}

#[test]
fn a_result_ages_out_when_only_the_time_since_boot_moves() {
    let host = Host::new();
    let ticket = host.open(relayed("s1", "t1", "r1", "ls"));
    host.answer(&ticket.request_id, Outcome::Answered, "allow").unwrap();
    host.uptime.fetch_add(crate::RESOLVED_RETENTION.as_secs() - 1, Ordering::SeqCst);
    assert!(host.owner.lookup(&ticket.request_id).is_some());
    host.uptime.fetch_add(1, Ordering::SeqCst);
    assert!(host.owner.lookup(&ticket.request_id).is_none());
}

/// A native question with a secret answer, a minute to use it.
fn answered_secret(host: &Host) -> (Spec, String, String) {
    let mut spec = native("s1", "a1");
    spec.kind = Kind::Question;
    spec.offers.clear();
    spec.expires_at = Some(host.clock_in(60));
    spec.questions = vec![Question { id: "key".to_string(), question: "Key?".to_string(), secret: true, ..Question::default() }];
    let ticket = host.open(spec.clone());
    let mut answer = decision(&ticket.request_id, Outcome::Answered, "");
    answer.answers =
        vec![Answer { question_id: "key".to_string(), secret_value: Some(Secret::new(b"hunter2".to_vec())), ..Answer::default() }];
    let receipt = host.owner.answer(answer).unwrap().resolution.unwrap().receipt_id;
    host.events();
    (spec, ticket.request_id, receipt)
}

#[test]
fn an_unclaimed_receipt_expires_with_an_event_and_without_its_secret() {
    let host = Host::new();
    let (spec, request, receipt) = answered_secret(&host);
    assert_eq!(host.owner.next_expiry(), Some(Duration::from_secs(60)));
    host.clock.advance(Duration::from_secs(60));
    host.owner.expire_due();
    assert_eq!(host.events(), [format!("resolved {request} expired")]);
    let left = host.owner.lookup(&request).unwrap().resolution.unwrap();
    assert!(left.answers.is_empty() && left.receipt_id.is_empty() && left.outcome == Outcome::Expired);
    assert_eq!(code(host.owner.claim_receipt(&receipt, Kind::Question, &spec.binding)), Code::NotFound);
    assert_eq!(host.owner.next_expiry(), None);
}

#[test]
fn a_refused_late_claim_ends_the_receipt_too() {
    let host = Host::new();
    let (spec, request, receipt) = answered_secret(&host);
    host.clock.advance(Duration::from_secs(60));
    assert_eq!(code(host.owner.claim_receipt(&receipt, Kind::Question, &spec.binding)), Code::DeadlineExceeded);
    assert_eq!(host.events(), [format!("resolved {request} expired")]);
    assert!(host.owner.lookup(&request).unwrap().resolution.unwrap().answers.is_empty());
}

#[test]
fn a_refused_request_that_names_another_operation_replaces_nothing() {
    let host = Host::new();
    let ticket = host.open(relayed("s1", "t1", "r1", "ls"));
    host.answer(&ticket.request_id, Outcome::Answered, "allow").unwrap();
    let mut forged = relayed("s1", "t1", "r2", &"x".repeat(crate::MAX_RELAYED_DETAIL_BYTES + 1));
    forged.operation_id = relayed("s1", "t1", "r1", "ls").operation_id;
    host.owner.ensure(forged).unwrap_err();
    assert!(host.owner.take_relayed(&ticket.request_id).is_ok());
}
