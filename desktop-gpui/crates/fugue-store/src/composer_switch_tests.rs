//! A running session's effort, and the read that names its model (FUG-578).

use fugue_hostlink::{ComposerCommand, EffortChip, Level, SessionComposer};

use crate::composer_model::Op;
use crate::composer_tests::{draft, failure, host_in, open, open_with};

fn with_effort(read_only: bool) -> SessionComposer {
    SessionComposer {
        effort_options: vec![Level { id: "low".into(), label: "Low".into() }],
        effort_chip: EffortChip { read_only, ..EffortChip::default() },
        ..host_in("ready", "")
    }
}

#[test]
fn an_effort_level_the_host_did_not_offer_is_never_sent() {
    let mut c = open_with(with_effort(false));
    assert!(c.set_effort("max", "k1").is_none());
    assert!(matches!(c.set_effort("low", "k2"), Some(ComposerCommand::SetEffort { effort, .. }) if effort == "low"));
}

#[test]
fn a_read_only_session_takes_no_effort() {
    let mut c = open_with(with_effort(true));
    assert!(c.set_effort("low", "k1").is_none());
}

#[test]
fn a_change_the_host_refused_says_the_hosts_reason() {
    let mut c = open_with(with_effort(false));
    assert!(c.set_effort("low", "k1").is_some());
    c.on_line("s1", "The session was busy, so nothing was sent to the vendor. Try again.".into());
    c.on_written(Op::SetEffort, "s1", Err(failure("vendor.session_state")));
    assert_eq!(c.failure_line(None), Some("The session was busy, so nothing was sent to the vendor. Try again."));
    // A call that was lost says what it says for every change, not a sentence of the host.
    assert!(c.set_effort("low", "k2").is_some());
    c.on_written(Op::SetEffort, "s1", Err(failure("deadline_exceeded")));
    assert!(c.failure_line(None).is_some_and(|line| line.contains("may still apply")));
}

#[test]
fn the_models_are_read_once_for_each_model_the_session_has() {
    let mut c = open("running", "");
    assert!(matches!(c.read_label().as_slice(), [ComposerCommand::ReadDraft { .. }]));
    assert!(c.read_label().is_empty());
    c.on_state(2, "s1", Ok(host_in("running", "")));
    assert!(c.read_label().is_empty());
    // Another model was picked: its name and its mark are read, once.
    let mut other = host_in("running", "");
    other.session.model = "opus".into();
    c.on_state(3, "s1", Ok(other));
    assert_eq!(c.read_label().len(), 1);
    assert!(c.read_label().is_empty());
}

#[test]
fn a_failed_read_or_an_unlisted_id_is_not_asked_again() {
    let mut c = open("running", "");
    assert_eq!(c.read_label().len(), 1);
    c.on_draft(1, "w1", Err(failure("unavailable")));
    assert!(c.read_label().is_empty());
    // The list arrives without the session's model in it.
    c.on_draft(2, "w1", Ok(Box::new(draft(false))));
    assert!(c.read_label().is_empty());
}
