//! The Go host's own answers (`rust_parity_test.go`), one case per function and arguments.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use serde_json::{json, Value};

use crate::composer::*;
use crate::*;

fn cases() -> Vec<Value> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../internal/vendor/testdata/rust_vectors.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().map(|v| text(v).to_owned()).collect()).unwrap_or_default()
}

fn sessions(v: &Value) -> Vec<DraftSession> {
    let one = |r: &Value| DraftSession {
        vendor: text(&r[0]).into(),
        workspace_id: text(&r[1]).into(),
        root_name: text(&r[2]).into(),
        model: text(&r[3]).into(),
        effort: text(&r[4]).into(),
        updated_at: text(&r[5]).into(),
    };
    v.as_array().unwrap().iter().map(one).collect()
}

fn listing(unavailable: &str) -> Listing {
    let model = |id: &str, label: &str, is_default| Model { id: id.into(), label: label.into(), is_default, ..Model::default() };
    let mut models = vec![model("default", "Default", true), model("opus", "Opus", false)];
    models[1].efforts = vec!["low".into()];
    models[1].efforts_known = true;
    models.extend((0..9).map(|i| model(&format!("m{i}"), "", i == 0)));
    Listing { models, unavailable_reason: unavailable.into(), refreshing: false }
}

fn answer(fn_name: &str, a: &[Value]) -> Value {
    let s = |at: usize| text(&a[at]);
    let b = |at: usize| a[at].as_bool().unwrap();
    let n = |at: usize| a[at].as_i64().unwrap();
    match fn_name {
        "sanitize_title" => json!(sanitize_title(s(0))),
        "sanitize_description" => json!(sanitize_description(s(0))),
        "sanitize_label" => json!(sanitize_label(s(0))),
        "sanitize_quota_text" => json!(sanitize_quota_text(s(0), n(1) as usize)),
        "sanitize_attachment_name" => json!(sanitize_attachment_name(s(0))),
        "format_version" => json!(format_version(s(0))),
        "normalize_media_type" => json!(normalize_media_type(s(0), s(1))),
        "queue_preview" => json!(queue_preview(s(0), n(1) as usize)),
        "is_fugue_command" => json!(is_fugue_command(s(0))),
        "validate_account_id" => json!(validate_account_id(s(0)).is_ok()),
        "format_attachment_size" => json!(format_attachment_size(n(0))),
        "decide_enter" => {
            let bits = n(2);
            let facts = ComposerFacts {
                state: s(0).into(),
                waiting_reason: s(1).into(),
                steer: bits & 1 != 0,
                stopped: bits & 2 != 0,
                send_resumes: bits & 4 != 0,
                locked_text: "locked".into(),
                queued: n(3) as usize,
            };
            let d = decide_enter(&facts);
            json!([d.action.as_str(), d.reason])
        }
        "is_stopped_state" => json!(is_stopped_state(s(0))),
        "send_resumes" => json!(send_resumes(b(0), s(1), s(2), s(3))),
        "locked_text" => json!(locked_text(s(0))),
        "stopped_notice" => {
            let notice = stopped_notice(&StoppedSession {
                state: s(0).into(),
                close_reason: s(1).into(),
                resume_block: s(2).into(),
                resumable: b(3),
                last_turn_unknown: b(4),
                exit_code: a[5].as_i64(),
                display_name: s(6).into(),
            });
            json!([notice.title, notice.reason, notice.next, notice.needs_banner])
        }
        "effort_chip" => {
            let mode = match s(1) {
                "immediate" => Some(EffortSwitch::Immediate),
                "next_turn" => Some(EffortSwitch::NextTurn),
                _ => None,
            };
            let chip = effort_chip(s(0), mode, b(2), b(3));
            json!([chip.label, chip.pending, chip.read_only, chip.tooltip])
        }
        "model_chip_label" => {
            let (model, effort) = model_chip_label(s(0), s(1), s(2), b(3));
            json!([model, effort])
        }
        "effort_reset_note" => json!(effort_reset_note(s(0), s(1), &strings(&a[2]))),
        "effort_menu" => json!(effort_menu(&strings(&a[0]), b(1)).iter().map(|l| [l.id, l.label]).collect::<Vec<_>>()),
        "command_menu" => {
            let commands: Vec<SlashCommand> =
                strings(&a[0]).into_iter().map(|name| SlashCommand { description: format!("d {name}"), name }).collect();
            let fugue =
                [FugueCommand { name: "/swarm".into(), available: true }, FugueCommand { name: "review-all".into(), available: false }];
            let options = CommandMenuOptions { draft: b(2), mid_prompt: b(3) };
            let menu = command_menu(b(4).then_some(commands.as_slice()), &fugue, s(1), options);
            let groups: Vec<Value> = menu
                .groups
                .iter()
                .map(|g| {
                    let rows: Vec<Value> =
                        g.rows.iter().map(|r| json!([r.key, r.group, r.name, r.description, r.disabled, r.reason])).collect();
                    json!([g.id, g.label, rows])
                })
                .collect();
            json!([menu.note, menu.show, groups])
        }
        "default_draft_choice" => {
            let c = default_draft_choice(s(0), &strings(&a[1]), &sessions(&a[2]));
            json!([c.vendor, c.model, c.effort, c.workspace_id, c.root_name])
        }
        "draft_send_guard" => {
            let hint = draft_send_guard(b(0), &strings(&a[1]), s(2));
            json!([hint.is_some(), hint.unwrap_or_default()])
        }
        "recent_models" => json!(recent_models(&sessions(&a[0]), s(1), s(2))),
        "efforts_for_model" => json!(efforts_for_model(&strings(&a[0]), Some(&listing(s(1))), s(2))),
        "model_menu" => {
            let input = MenuVendorInput {
                vendor: "v".into(),
                probe_known: s(0) != "ok" || !s(1).is_empty(),
                outcome: s(0).into(),
                login: s(1).into(),
                listing: Some(listing(s(2))),
                ..MenuVendorInput::default()
            };
            let choice = DraftChoice { vendor: "v".into(), model: "opus".into(), ..DraftChoice::default() };
            let rows = |list: &[MenuRow]| list.iter().map(|x| json!([x.default, x.id, x.label, x.sub, x.checked])).collect::<Vec<_>>();
            json!(model_menu(&[input], &choice, s(3))
                .iter()
                .map(|g| json!([g.vendor, g.title, g.reason, rows(&g.rows), rows(&g.more), g.loading]))
                .collect::<Vec<_>>())
        }
        "check_candidates" => {
            let files: Vec<AttachmentCandidate> = a[0]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| AttachmentCandidate { name: text(&f[0]).into(), media_type: text(&f[1]).into(), size: f[2].as_i64().unwrap() })
                .collect();
            let capability = Capability { image_input: b(1), file_input: b(2), ..Capability::default() };
            json!(check_candidates(&files, &capability).iter().map(|v| [&v.name, &v.media_type, &v.error]).collect::<Vec<_>>())
        }
        other => panic!("unknown vector function {other}"),
    }
}

#[test]
fn pure_rules_answer_as_go_does() {
    let mut failed = Vec::new();
    let mut checked = 0;
    for case in cases().iter().filter(|c| c["fn"] != "transition") {
        let name = text(&case["fn"]);
        let got = answer(name, case["args"].as_array().unwrap());
        checked += 1;
        if got != case["want"] {
            failed.push(format!("{name}{} want {} got {got}", case["args"], case["want"]));
        }
    }
    assert!(checked > 1000, "{checked}");
    assert!(failed.is_empty(), "{} differences\n{}", failed.len(), failed.iter().take(30).cloned().collect::<Vec<_>>().join("\n"));
}

/// The vectors list what Go accepts; every other combination must be refused.
#[test]
fn the_state_machine_matches_go_on_every_combination() {
    let accepted: HashMap<String, Value> =
        cases().into_iter().filter(|c| c["fn"] == "transition").map(|c| (c["args"].to_string(), c["want"].clone())).collect();
    let reasons: Vec<Option<WaitingReason>> = std::iter::once(None).chain(WaitingReason::ALL.iter().copied().map(Some)).collect();
    let word = |r: Option<WaitingReason>| r.map_or("", WaitingReason::as_str);
    let mut seen = HashSet::new();
    for &kind in SessionState::ALL {
        for &reason in &reasons {
            for &fact in FactKind::ALL {
                for &fact_reason in &reasons {
                    for code in ["", "boom"] {
                        let key = json!([kind.as_str(), word(reason), fact.as_str(), word(fact_reason), code]).to_string();
                        let got = transition(State { kind, reason }, Fact { kind: fact, reason: fact_reason, code }).ok().map(
                            |(next, effects)| {
                                let effects: Vec<Value> = effects
                                    .iter()
                                    .map(|e| json!([e.kind.as_str(), e.outcome.map_or("", Outcome::as_str), e.code, word(e.reason)]))
                                    .collect();
                                json!([next.kind.as_str(), word(next.reason), effects])
                            },
                        );
                        assert_eq!(got.as_ref(), accepted.get(&key), "{key}");
                        seen.insert(key);
                    }
                }
            }
        }
    }
    assert!(!accepted.is_empty() && accepted.keys().all(|k| seen.contains(k)));
}
