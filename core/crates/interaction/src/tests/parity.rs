//! `testdata/answers.json` is what a client of the Go host gets for each answer
//! (`internal/app/interaction_rust_parity_test.go`), `testdata/decide.json` the Go policy table
//! (`internal/interaction/rust_decide_parity_test.go`).

use fugue_platform::redact::Secret;
use serde_json::Value;

use super::{choice, decision, Host};
use crate::{
    decide, vendor_operation_key, Answer, ApprovalMode, Binding, Call, Confirm, Descriptor, Kind, Outcome, Question, RiskLevel, Spec,
    TagPolicy, Verdict,
};

/// The specs the Go test builds under the same names.
fn request(name: &str) -> Spec {
    let relayed = Spec {
        operation_id: vendor_operation_key("s", "t", "r").unwrap_or_default(),
        relayed: true,
        summary: "Bash".to_string(),
        binding: Binding {
            session_id: "s".to_string(),
            turn_id: "t".to_string(),
            vendor_request_id: "r".to_string(),
            tool_name: "Bash".to_string(),
            ..Binding::default()
        },
        ..Spec::default()
    };
    let native = Spec {
        operation_id: "native:i:a:1".to_string(),
        summary: "Run".to_string(),
        binding: Binding {
            session_id: "s".to_string(),
            invocation_id: "i".to_string(),
            attempt_id: "a".to_string(),
            check_generation: 1,
            tool_name: "tool".to_string(),
            grant_scope_key: "k".to_string(),
            args_digest: "d".to_string(),
            ..Binding::default()
        },
        ..Spec::default()
    };
    let question = |id: &str, text: &str, multi_select, secret| Question {
        id: id.to_string(),
        question: text.to_string(),
        options: if secret { Vec::new() } else { vec![choice("x"), choice("y")] },
        multi_select,
        secret,
        ..Question::default()
    };
    let questions =
        vec![question("one", "One?", false, false), question("many", "Many?", true, false), question("key", "Key?", false, true)];
    match name {
        "relayed_confirm" => Spec {
            kind: Kind::Confirm,
            detail: r#"{"command":"ls"}"#.to_string(),
            options: vec![choice("allow"), choice("deny")],
            ..relayed
        },
        "relayed_question" => Spec { kind: Kind::Question, questions, ..relayed },
        "native_confirm" => Spec { offers: vec![Outcome::AllowedOnce, Outcome::AllowedSession], ..native },
        "native_once" => Spec { offers: vec![Outcome::AllowedOnce], ..native },
        "select" => Spec { kind: Kind::Select, options: vec![choice("x"), choice("y")], ..native },
        "native_question" => Spec { kind: Kind::Question, questions: questions[..2].to_vec(), ..native },
        other => panic!("unknown request {other}"),
    }
}

fn answer(entry: &str) -> Answer {
    let (head, length) = entry.split_once(':').unwrap_or((entry, "0"));
    let (id, options) = head.split_once('=').unwrap_or((head, ""));
    let digits = length.trim_end_matches('t');
    let filled = "t".repeat(digits.parse().unwrap_or(0));
    let secret = id == "key" && digits == length;
    Answer {
        question_id: id.to_string(),
        option_ids: options.split(',').filter(|o| !o.is_empty()).map(str::to_string).collect(),
        text: if secret { String::new() } else { filled.clone() },
        secret_value: (secret && !filled.is_empty()).then(|| Secret::new(filled.into_bytes())),
    }
}

#[test]
fn every_answer_ends_as_on_the_go_host() {
    let vectors: Value =
        serde_json::from_str(include_str!("../../testdata/answers.json")).unwrap_or_else(|err| panic!("answers.json: {err}"));
    let mut wrong = Vec::new();
    let mut cases = 0;
    for request_case in vectors.as_array().into_iter().flatten() {
        let name = request_case["name"].as_str().unwrap_or_default();
        for step in request_case["answers"].as_array().into_iter().flatten() {
            cases += 1;
            let host = Host::new();
            let ticket = host.open(request(name));
            let text = |field: &str| step[field].as_str().unwrap_or_default();
            // An outcome this host does not know never reaches the owner.
            let outcome = Outcome::parse(text("outcome"));
            let mut sent = decision(&ticket.request_id, outcome.unwrap_or(Outcome::Unavailable), text("option"));
            sent.text = "t".repeat(step["text"].as_u64().unwrap_or(0) as usize);
            sent.answers = step["answers"].as_array().into_iter().flatten().filter_map(Value::as_str).map(answer).collect();
            if step["stale"] == true {
                sent.incarnation = "earlier".to_string();
            }
            if step["unknown"] == true {
                sent.request_id = "never".to_string();
            }
            let got = match host.owner.answer(sent) {
                Ok(_) => (String::new(), String::new()),
                Err(err) => (err.code().as_str().to_string(), err.message().to_string()),
            };
            let resolved = host.owner.lookup(&ticket.request_id).and_then(|t| t.outcome()).map_or("", Outcome::as_str);
            // Codes and the outcome are the same everywhere; where Go's message comes from
            // checks this owner words itself, the code is what a client reads.
            if got.0 != text("code") || resolved != text("resolved") {
                wrong.push(format!("{name} {step}: got {got:?} {resolved}"));
            } else if got.0 != "invalid_argument" && got.1 != text("message") {
                wrong.push(format!("{name} {step}: message {:?}", got.1));
            }
        }
    }
    assert!(cases > 80, "{cases}");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

struct Tags(bool);

impl TagPolicy for Tags {
    fn requires_confirmation(&self, _: &str) -> bool {
        self.0
    }

    fn policy_revision(&self, _: &str) -> u64 {
        0
    }
}

#[test]
fn the_policy_table_is_the_go_hosts() {
    let vectors: Value =
        serde_json::from_str(include_str!("../../testdata/decide.json")).unwrap_or_else(|err| panic!("decide.json: {err}"));
    let mut want = vectors["table"].as_str().unwrap_or_default().chars();
    let risks = [RiskLevel::Read, RiskLevel::Write, RiskLevel::Destructive, RiskLevel::External];
    let confirms = [Confirm::Never, Confirm::EnvTag, Confirm::Always, Confirm::Custom];
    let mut shapes = Vec::new();
    for confirm in confirms {
        if confirm == Confirm::Custom {
            shapes.extend(risks.iter().flat_map(|risk| confirms.map(|effective| (confirm, Some((*risk, effective))))));
        } else {
            shapes.push((confirm, None));
        }
    }
    let (yes, no) = (Tags(true), Tags(false));
    let mut rows = 0;
    for mode in [ApprovalMode::Plan, ApprovalMode::Ask, ApprovalMode::Auto, ApprovalMode::Full] {
        for risk in risks {
            for (confirm, effective) in &shapes {
                for bits in 0..64_u8 {
                    for tags in [None, Some(&no as &dyn TagPolicy), Some(&yes as &dyn TagPolicy)] {
                        let call = Call {
                            has_target: bits & 1 != 0,
                            critical: bits & 2 != 0,
                            needs_escalation: bits & 4 != 0,
                            shell_ask: bits & 8 != 0,
                            effective: *effective,
                            grant_scope_key: if bits & 32 != 0 { "k".to_string() } else { String::new() },
                            env_tag: String::new(),
                        };
                        let verdict = decide(mode, Descriptor { risk, confirm: *confirm }, &call, tags, |_| bits & 16 != 0);
                        let letter = match verdict.unwrap_or_else(|err| panic!("{err}")) {
                            Verdict::Run => 'R',
                            Verdict::RunGranted => 'G',
                            Verdict::RefusePlanMode => 'P',
                            Verdict::Ask { offers, .. } if offers.len() == 1 => 'O',
                            Verdict::Ask { escalation: true, .. } => 'E',
                            Verdict::Ask { .. } => 'S',
                        };
                        assert_eq!(Some(letter), want.next(), "{mode:?} {risk:?} {confirm:?} {effective:?} bits {bits} row {rows}");
                        rows += 1;
                    }
                }
            }
        }
    }
    assert_eq!(want.next(), None);
}
