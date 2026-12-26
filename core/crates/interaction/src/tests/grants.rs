use fugue_platform::errcode::Code;

use super::{code, native, Host};
use crate::{Kind, Outcome, Spec};

/// Opens a check, answers `allowed_session` and claims nothing.
fn grant(host: &Host, spec: Spec) {
    let ticket = host.open(spec);
    host.answer(&ticket.request_id, Outcome::AllowedSession, "").unwrap();
}

/// How the next check of the same scope opens: granted, or asking again.
fn opens(host: &Host, mut spec: Spec, attempt: &str) -> Option<Outcome> {
    spec.operation_id = format!("native:inv:{attempt}:1");
    spec.binding.attempt_id = attempt.to_string();
    let ticket = host.open(spec);
    let outcome = ticket.outcome();
    host.owner.invalidate_operation(&ticket.request.operation_id);
    outcome
}

#[test]
fn a_grant_covers_exactly_its_scope() {
    let host = Host::new();
    grant(&host, native("s1", "a1"));
    assert_eq!(opens(&host, native("s1", "x"), "same"), Some(Outcome::AllowedSession));
    let changes: [fn(&mut Spec); 5] = [
        |spec| spec.binding.session_id = "s2".to_string(),
        |spec| spec.binding.workspace_id = "w2".to_string(),
        |spec| spec.binding.grant_scope_key = "secret:a/b".to_string(),
        |spec| spec.binding.target_revision = "r2".to_string(),
        |spec| spec.binding.env_tag = "staging".to_string(),
    ];
    for (at, change) in changes.into_iter().enumerate() {
        let mut spec = native("s1", "x");
        change(&mut spec);
        assert_eq!(opens(&host, spec, &format!("other{at}")), None, "change {at}");
    }
}

#[test]
fn a_grant_ends_with_the_session_the_workspace_the_policy_and_the_vault() {
    let ends: [fn(&Host); 3] = [
        |host| host.owner.reset_session("s1"),
        |host| host.owner.invalidate_workspace_grants("w1"),
        |host| {
            host.lock_vault();
            host.unlock_vault();
        },
    ];
    for (at, end) in ends.into_iter().enumerate() {
        let host = Host::new();
        grant(&host, native("s1", "a1"));
        end(&host);
        assert_eq!(opens(&host, native("s1", "x"), "after"), None, "end {at}");
    }
    let host = Host::new();
    let mut spec = native("s1", "a1");
    spec.binding.has_target = true;
    spec.binding.env_tag = "dev".to_string();
    grant(&host, spec.clone());
    assert_eq!(opens(&host, spec.clone(), "same"), Some(Outcome::AllowedSession));
    *host.tags.revision.lock().unwrap_or_else(std::sync::PoisonError::into_inner) += 1;
    assert_eq!(opens(&host, spec, "widened"), None);
}

#[test]
fn an_answer_given_after_the_scope_changed_records_no_grant() {
    let changes: [fn(&Host); 2] = [
        |host| host.owner.invalidate_workspace_grants("w1"),
        |host| *host.tags.revision.lock().unwrap_or_else(std::sync::PoisonError::into_inner) += 1,
    ];
    for (at, change) in changes.into_iter().enumerate() {
        let host = Host::new();
        let mut spec = native("s1", "a1");
        spec.binding.has_target = true;
        let ticket = host.open(spec.clone());
        change(&host);
        host.answer(&ticket.request_id, Outcome::AllowedSession, "").unwrap();
        assert_eq!(opens(&host, spec, "next"), None, "change {at}");
    }
}

#[test]
fn a_target_that_always_asks_is_never_offered_a_grant() {
    let host = Host::new();
    host.tags.confirm.store(true, std::sync::atomic::Ordering::SeqCst);
    let mut spec = native("s1", "a1");
    spec.binding.has_target = true;
    assert_eq!(code(host.owner.ensure(spec)), Code::InvalidArgument);
}

#[test]
fn a_receipt_runs_exactly_what_was_shown_once() {
    let host = Host::new();
    let spec = native("s1", "a1");
    let ticket = host.open(spec.clone());
    let receipt = host.answer(&ticket.request_id, Outcome::AllowedOnce, "").unwrap().resolution.unwrap().receipt_id;
    let mut other = spec.binding.clone();
    other.args_digest = "d2".to_string();
    assert_eq!(code(host.owner.claim_receipt(&receipt, Kind::Confirm, &other)), Code::PermissionDenied);
    assert_eq!(code(host.owner.claim_receipt(&receipt, Kind::Question, &spec.binding)), Code::PermissionDenied);
    host.owner.claim_receipt(&receipt, Kind::Confirm, &spec.binding).unwrap();
    assert_eq!(code(host.owner.claim_receipt(&receipt, Kind::Confirm, &spec.binding)), Code::NotFound);
}

#[test]
fn a_receipt_dies_with_a_reset_a_stop_and_a_lock() {
    let ends: [fn(&Host); 3] = [
        |host| host.owner.reset_session("s1"),
        |host| host.owner.invalidate_operation("native:inv:a1:1"),
        |host| {
            host.lock_vault();
            host.unlock_vault();
        },
    ];
    for (at, end) in ends.into_iter().enumerate() {
        let host = Host::new();
        let spec = native("s1", "a1");
        let ticket = host.open(spec.clone());
        let receipt = host.answer(&ticket.request_id, Outcome::AllowedOnce, "").unwrap().resolution.unwrap().receipt_id;
        end(&host);
        assert_eq!(code(host.owner.claim_receipt(&receipt, Kind::Confirm, &spec.binding)), Code::NotFound, "end {at}");
    }
}
