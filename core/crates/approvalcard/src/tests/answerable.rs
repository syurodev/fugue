//! Every button of a card is an answer the owner takes, and a list stays within its budget.

use std::sync::Arc;

use fugue_interaction::{Answer, Binding, Choice, Config, Decision, Kind, Outcome, Owner, Question, Spec};
use fugue_platform::clock::SystemClock;
use fugue_platform::ids::Sequence;

use crate::{build_card, build_cards, CardAction, View};

fn choice(id: &str, description: &str) -> Choice {
    Choice { id: id.to_string(), label: id.to_uppercase(), description: description.to_string() }
}

fn owner() -> Owner {
    Owner::new(Config {
        clock: Arc::new(SystemClock),
        uptime: Box::new(fugue_interaction::since_boot),
        ids: Arc::new(Sequence::new("id")),
        incarnation: "host".to_string(),
        tags: None,
        vault_unlocked: Box::new(|| true),
        events: Box::new(|_| {}),
    })
}

fn native(kind: Kind) -> Spec {
    Spec {
        operation_id: "native:i:a:1".to_string(),
        kind,
        summary: "Run".to_string(),
        binding: Binding {
            session_id: "s".to_string(),
            invocation_id: "i".to_string(),
            attempt_id: "a".to_string(),
            check_generation: 1,
            tool_name: "tool".to_string(),
            grant_scope_key: "k".to_string(),
            ..Binding::default()
        },
        ..Spec::default()
    }
}

fn relayed(kind: Kind) -> Spec {
    let binding =
        Binding { session_id: "s".to_string(), turn_id: "t".to_string(), vendor_request_id: "r".to_string(), ..Binding::default() };
    Spec {
        operation_id: fugue_interaction::vendor_operation_key("s", "t", "r").unwrap_or_default(),
        kind,
        relayed: true,
        binding,
        ..Spec::default()
    }
}

fn requests() -> Vec<Spec> {
    let question = Question { id: "q".to_string(), question: "Which?".to_string(), options: vec![choice("x", "")], ..Question::default() };
    let claude = vec![choice("allow", ""), choice("allow_session", ""), choice("deny", "")];
    let acp = vec![choice("a", "allow_once"), choice("r", "reject_once")];
    vec![
        Spec { offers: vec![Outcome::AllowedOnce, Outcome::AllowedSession], ..native(Kind::Confirm) },
        Spec { options: vec![choice("x", ""), choice("y", "")], ..native(Kind::Select) },
        Spec { questions: vec![question.clone()], ..native(Kind::Question) },
        Spec { options: claude, ..relayed(Kind::Confirm) },
        Spec { options: acp, ..relayed(Kind::Confirm) },
        Spec { questions: vec![question], ..relayed(Kind::Question) },
    ]
}

#[test]
fn every_button_answers_its_request() {
    for (number, spec) in requests().into_iter().enumerate() {
        let shown = owner().ensure(spec.clone()).unwrap_or_else(|err| panic!("{err}")).0;
        let card = build_card(&View::of(&shown));
        let buttons: Vec<&CardAction> = card.actions.iter().chain(&card.cancel).collect();
        assert!(!buttons.is_empty(), "request {number}");
        // A question is submitted with its form, not with a button.
        let submit =
            card.questions.first().map(|form| CardAction { outcome: "answered", id: form.question_id.clone(), ..CardAction::default() });
        for button in buttons.into_iter().chain(&submit) {
            let host = owner();
            let ticket = host.ensure(spec.clone()).unwrap_or_else(|err| panic!("{err}")).0;
            let outcome = Outcome::parse(button.outcome).unwrap_or_else(|| panic!("{}", button.outcome));
            let answers = if card.questions.is_empty() || outcome != Outcome::Answered {
                Vec::new()
            } else {
                vec![Answer { question_id: "q".to_string(), option_ids: vec!["x".to_string()], ..Answer::default() }]
            };
            let decision = Decision {
                incarnation: "host".to_string(),
                request_id: ticket.request_id,
                outcome,
                option_id: button.option_id.clone(),
                text: String::new(),
                answers,
                answered_by: String::new(),
            };
            assert!(host.answer(decision).is_ok(), "request {number}, button {}", button.id);
        }
    }
}

#[test]
fn a_list_past_its_budget_drops_full_inputs_and_says_so() {
    let detail = serde_json::json!({ "command": "a".repeat(250 << 10), "note": "\u{200b}" }).to_string();
    let view = View { kind: "confirm".to_string(), tool: "Bash".to_string(), detail, ..View::default() };
    // The requests are alike, so one card is built and listed 64 times.
    let card = build_card(&view);
    assert!(build_cards(std::slice::from_ref(&view)) == [card.clone()]);
    let cards = crate::card::within_budget(std::iter::repeat_n((&view, card), 64));
    let kept = cards.iter().filter(|card| !card.preview.full_input.is_empty()).count();
    assert!(kept > 0 && kept < 64, "{kept}");
    assert!(cards.iter().all(|card| !card.preview.full_input.is_empty() != card.preview.full_input_omitted));
}
