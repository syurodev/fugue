//! Every bound, and what a request is refused for.

use fugue_platform::errcode::Code;

use super::{choice, code, decision, native, relayed, Host};
use crate::{Kind, Outcome, Question, Spec, MAX_CANCELLED_TURNS, MAX_GRANTS, MAX_ID_BYTES, MAX_SUMMARY_BYTES};

#[test]
fn grants_and_stopped_turns_are_bounded() {
    let host = Host::new();
    for n in 0..=MAX_GRANTS {
        let mut spec = native(&format!("s{n}"), "a1");
        spec.operation_id = format!("native:inv:{n}:1");
        let ticket = host.open(spec);
        host.answer(&ticket.request_id, Outcome::AllowedSession, "").unwrap();
    }
    assert!(host.owner.has_grant(&native("s0", "a1").binding));
    assert!(!host.owner.has_grant(&native(&format!("s{MAX_GRANTS}"), "a1").binding));

    for n in 0..=MAX_CANCELLED_TURNS {
        host.owner.cancel_turn("v", &format!("t{n}"));
    }
    assert_eq!(host.open(relayed("v", "t0", "r", "ls")).outcome(), None);
    assert_eq!(host.open(relayed("v", "t1", "r", "ls")).outcome(), Some(Outcome::Cancelled));
}

#[test]
fn a_native_binding_needs_every_part() {
    let changes: [fn(&mut Spec); 6] = [
        |s| s.binding.session_id.clear(),
        |s| s.binding.invocation_id.clear(),
        |s| s.binding.attempt_id.clear(),
        |s| s.binding.tool_name.clear(),
        |s| s.binding.check_generation = 0,
        |s| s.binding.turn_id = "t".to_string(),
    ];
    for (at, change) in changes.into_iter().enumerate() {
        let mut spec = native("s1", "a1");
        change(&mut spec);
        assert_eq!(code(Host::new().owner.ensure(spec)), Code::InvalidArgument, "part {at}");
    }
}

#[test]
fn a_vendor_request_offers_no_outcome_of_fugues() {
    let mut spec = relayed("s1", "t1", "r1", "ls");
    spec.offers = vec![Outcome::AllowedOnce];
    assert_eq!(code(Host::new().owner.ensure(spec)), Code::InvalidArgument);
}

#[test]
fn labels_are_neither_blank_nor_two_alike() {
    for (first, second) in [
        ("Yes", "Yes"),
        ("Yes", " Yes  "),
        ("Caf\u{e9}", "Cafe\u{200b}\u{301}"),
        ("Yes", "Ye\u{200b}s"),
        ("Caf\u{e9}", "Cafe\u{301}"),
        ("Yes", "   "),
        ("Yes", "\u{3164}"),
        ("Yes", "\u{200b}"),
    ] {
        let mut spec = relayed("s1", "t1", "r1", "ls");
        spec.options = vec![choice("a"), choice("b")];
        spec.options[0].label = first.to_string();
        spec.options[1].label = second.to_string();
        assert_eq!(code(Host::new().owner.ensure(spec)), Code::InvalidArgument, "{first:?} {second:?}");
    }
    let mut spec = relayed("s1", "t1", "r1", "ls");
    spec.options = vec![choice("a"), choice("b")];
    (spec.options[0].label, spec.options[1].label) = ("-v".to_string(), "-V".to_string());
    Host::new().open(spec);
    let mut spec = relayed("s1", "t1", "r1", "ls");
    spec.options = vec![choice("a"), choice("a")];
    spec.options[1].label = "Other".to_string();
    assert_eq!(code(Host::new().owner.ensure(spec)), Code::InvalidArgument);
}

#[test]
fn summaries_and_identifiers_have_a_size() {
    let changes: [fn(&mut Spec); 3] = [
        |s| s.summary = "x".repeat(MAX_SUMMARY_BYTES + 1),
        |s| s.binding.tool_name = "x".repeat(MAX_ID_BYTES + 1),
        |s| s.binding.worker_id = "x".repeat(MAX_ID_BYTES + 1),
    ];
    for change in changes {
        let mut spec = relayed("s1", "t1", "r1", "ls");
        change(&mut spec);
        assert_eq!(code(Host::new().owner.ensure(spec)), Code::InteractionTextTooLarge);
    }
}

/// A question request of `questions` times 20 options of `description` bytes.
fn large(session: &str, request: &str, questions: usize, description: usize) -> Spec {
    let mut spec = relayed(session, "t1", request, "");
    spec.kind = Kind::Question;
    spec.options.clear();
    spec.questions = (0..questions)
        .map(|n| Question {
            id: format!("q{n}"),
            question: "?".to_string(),
            options: (0..20)
                .map(|o| {
                    let mut option = choice(&format!("o{o}"));
                    option.description = "d".repeat(description);
                    option
                })
                .collect(),
            ..Question::default()
        })
        .collect();
    spec
}

#[test]
fn a_request_has_a_total_size() {
    let host = Host::new();
    assert_eq!(code(host.owner.ensure(large("s", "r", 4, 8 << 10))), Code::InteractionTextTooLarge);
    host.open(large("s", "r", 4, 6 << 10));
}

#[test]
fn what_waits_has_a_total_size() {
    // Each is just under 500 KiB, so the seventh passes the 3 MiB.
    let host = Host::new();
    for n in 0..6 {
        host.open(large(&format!("s{n}"), "r", 4, 6200));
    }
    assert_eq!(code(host.owner.ensure(large("s6", "r", 4, 6200))), Code::FailedPrecondition);
}

#[test]
fn what_is_kept_has_a_total_size() {
    let host = Host::new();
    let mut ids = Vec::new();
    for n in 0..40 {
        let ticket = host.open(large(&format!("s{n}"), "r", 4, 6200));
        host.owner.answer(decision(&ticket.request_id, Outcome::Denied, "")).unwrap();
        host.clock.advance(std::time::Duration::from_millis(1));
        ids.push(ticket.request_id);
    }
    let kept = ids.iter().filter(|id| host.owner.lookup(id).is_some()).count();
    assert!((30..=34).contains(&kept), "{kept}");
    assert!(host.owner.lookup(&ids[0]).is_none() && host.owner.lookup(&ids[39]).is_some());
}

#[test]
fn a_selection_has_a_bounded_body_and_no_questions() {
    let mut select = native("s1", "a1");
    select.kind = Kind::Select;
    select.offers.clear();
    select.options = vec![choice("a")];
    let mut long = select.clone();
    long.body = "x".repeat(crate::MAX_PROMPT_BYTES + 1);
    assert_eq!(code(Host::new().owner.ensure(long)), Code::InteractionTextTooLarge);
    let mut asked = select.clone();
    asked.questions = vec![Question { id: "q".to_string(), question: "?".to_string(), ..Question::default() }];
    assert_eq!(code(Host::new().owner.ensure(asked)), Code::InvalidArgument);
    select.body = "which".to_string();
    Host::new().open(select);
}

#[test]
fn one_session_holds_no_more_than_its_share() {
    // Each is just under 500 KiB, so the fourth passes the 1.5 MiB of a session.
    let host = Host::new();
    for n in 0..3 {
        host.open(large("s", &format!("r{n}"), 4, 6200));
    }
    assert_eq!(code(host.owner.ensure(large("s", "r3", 4, 6200))), Code::FailedPrecondition);
    host.open(large("other", "r", 4, 6200));
}

#[test]
fn what_nothing_can_use_goes_before_a_waiting_answer() {
    let host = Host::new();
    let first = host.open(relayed("first", "t1", "r", "ls"));
    host.owner.answer(decision(&first.request_id, Outcome::Answered, "allow")).unwrap();
    for n in 0..40 {
        host.clock.advance(std::time::Duration::from_millis(1));
        let ticket = host.open(large(&format!("s{n}"), "r", 4, 6200));
        host.owner.answer(decision(&ticket.request_id, Outcome::Denied, "")).unwrap();
    }
    assert!(host.owner.take_relayed(&first.request_id).is_ok());
}
