//! The question form's mapping and the answer's wire shape (FUG-418).

use super::*;
use crate::pb::interaction as pb;

fn reply(id: &str, secret: Option<SecretReply>) -> QuestionReply {
    QuestionReply { question_id: id.into(), option_ids: vec!["o1".into()], text: "hi".into(), secret }
}

fn spec(replies: Vec<QuestionReply>) -> QuestionsSpec {
    QuestionsSpec { command_id: "c".into(), incarnation: "i".into(), request_id: "r".into(), replies }
}

#[test]
fn an_unknown_requirement_and_a_secret_without_a_form_can_only_be_cancelled() {
    assert_eq!(Requirement::of("something_new"), Requirement::Unanswerable);
    let q: QuestionForm = pb::QuestionForm { secret: true, requirement: "secret".into(), ..Default::default() }.into();
    assert_eq!(q.requirement, Requirement::Unanswerable);
    let q: QuestionForm = pb::QuestionForm {
        secret: true,
        requirement: "secret".into(),
        secret_form: Some(pb::SecretForm { workspace_id: "w".into(), ..Default::default() }),
        ..Default::default()
    }
    .into();
    assert_eq!(q.requirement, Requirement::Secret);
    assert_eq!(q.secret_form.map(|s| s.workspace_id), Some("w".to_owned()));
}

#[test]
fn host_text_is_forced_left_to_right_and_the_option_id_stays_raw() {
    let q: QuestionForm = pb::QuestionForm {
        prompt: "p".into(),
        prompt_truncated: true,
        options: vec![pb::QuestionOption { id: "raw".into(), label: "l".into(), ..Default::default() }],
        ..Default::default()
    }
    .into();
    assert!(q.prompt.starts_with('\u{200E}') && q.prompt.contains('\u{2026}'));
    assert_eq!(q.options[0].id, "raw");
    assert!(q.options[0].label.starts_with('\u{200E}'));
}

#[test]
fn a_saved_secret_sends_its_id_and_a_one_time_value_sends_bytes_with_the_save_target() {
    let saved = spec(vec![reply("a", Some(SecretReply::Saved { secret_id: "s1".into() }))]).into_request();
    assert_eq!(saved.outcome, "answered");
    assert_eq!((saved.answers[0].secret_id.as_str(), saved.answers[0].secret_value.len()), ("s1", 0));
    let save = SaveTarget { name: "API".into(), scope: SecretScope::Workspace, scope_id: "ws".into() };
    let direct = spec(vec![reply("a", Some(SecretReply::Direct { value: SecretText::new("v".into()), save: Some(save) }))]).into_request();
    let a = &direct.answers[0];
    assert_eq!(
        (a.secret_value.as_slice(), a.save_secret_name.as_str(), a.save_scope_kind.as_str(), a.save_scope_id.as_str()),
        (&b"v"[..], "API", "workspace", "ws")
    );
    let global = SaveTarget { name: "N".into(), scope: SecretScope::Global, scope_id: "ignored".into() };
    let one = spec(vec![reply("a", Some(SecretReply::Direct { value: SecretText::new("v".into()), save: Some(global) }))]).into_request();
    assert_eq!((one.answers[0].save_scope_kind.as_str(), one.answers[0].save_scope_id.as_str()), ("global", ""));
}

#[test]
fn only_an_answer_without_a_one_time_value_has_a_key_and_the_key_ignores_the_command_id() {
    let a = spec(vec![reply("a", None)]);
    let mut b = spec(vec![reply("a", None)]);
    b.command_id = "other".into();
    assert!(a.key().is_some() && a.key() == b.key());
    let mut c = spec(vec![reply("a", None)]);
    c.replies[0].text = "changed".into();
    assert_ne!(a.key(), c.key());
    assert!(spec(vec![reply("a", Some(SecretReply::Direct { value: SecretText::new("v".into()), save: None }))]).key().is_none());
}

#[test]
fn no_debug_output_holds_an_answer() {
    let s = spec(vec![reply("a", Some(SecretReply::Direct { value: SecretText::new("topsecret".into()), save: None }))]);
    let text = format!("{s:?}");
    assert!(!text.contains("topsecret") && !text.contains("\"hi\""));
    let key = format!("{:?}", spec(vec![reply("a", None)]).key());
    assert!(!key.contains("hi"));
    let wire = s.into_request();
    assert!(!format!("{wire:?}").contains("topsecret"));
}

#[test]
fn a_secret_requirement_without_a_form_or_a_flag_that_disagrees_can_only_be_cancelled() {
    let no_form: QuestionForm = pb::QuestionForm { secret: false, requirement: "secret".into(), ..Default::default() }.into();
    assert_eq!(no_form.requirement, Requirement::Unanswerable);
    let flagged: QuestionForm = pb::QuestionForm { secret: true, requirement: "text".into(), ..Default::default() }.into();
    assert_eq!(flagged.requirement, Requirement::Unanswerable);
}

#[test]
fn an_unknown_card_kind_is_read_only_with_no_action_and_no_form() {
    let wire = pb::PendingRequest {
        card: Some(pb::ApprovalCard {
            kind: "from_the_future".into(),
            actions: vec![pb::CardAction { id: "allow_once".into(), ..Default::default() }],
            cancel_action: Some(pb::CardAction { id: "cancel".into(), ..Default::default() }),
            questions: vec![pb::QuestionForm { requirement: "text".into(), ..Default::default() }],
            ..Default::default()
        }),
        ..Default::default()
    };
    let request: crate::ApprovalRequest = wire.into();
    let card = &request.card;
    assert_eq!(card.kind, CardKind::Unknown);
    assert!(card.actions.is_empty() && card.cancel_action.is_none() && card.questions.is_empty());
    assert!(request.is_read_only());
}

#[test]
fn secret_form_wording_labels_are_decoded_and_forced_ltr() {
    let q: QuestionForm = pb::QuestionForm {
        secret: true,
        requirement: "secret".into(),
        secret_form: Some(pb::SecretForm {
            enter_mode_label: "Enter value".into(),
            saved_mode_label: "Saved secret".into(),
            no_saved_secrets_text: "No saved secrets are available for this request.".into(),
            ..Default::default()
        }),
        ..Default::default()
    }
    .into();
    let sf = q.secret_form.as_ref();
    assert!(sf.is_some());
    if let Some(sf) = sf {
        assert!(sf.enter_mode_label.starts_with('\u{200E}') && sf.enter_mode_label.contains("Enter value"));
        assert!(sf.saved_mode_label.starts_with('\u{200E}') && sf.saved_mode_label.contains("Saved secret"));
        assert!(
            sf.no_saved_secrets_text.starts_with('\u{200E}')
                && sf.no_saved_secrets_text.contains("No saved secrets are available for this request.")
        );
    }
}
