use fugue_store::{DbStep, DbStepStatus, DbTestStep};
use ui_kit::CheckState;

use super::*;
use crate::fields::Edit;

fn told(step: DbStep, status: DbStepStatus) -> DbTestStep {
    DbTestStep { step, status, error_code: String::new(), tunnel_error_code: String::new() }
}

fn states(expected: &[DbStep], reported: &[DbTestStep], running: bool) -> Vec<CheckState> {
    lines(expected, reported, running).iter().map(|line| line.state).collect()
}

#[test]
fn the_steps_are_those_the_settings_run() {
    let mut draft = Draft::new("");
    assert_eq!(expected(&draft), [DbStep::Tcp, DbStep::Ssl, DbStep::Auth, DbStep::Database, DbStep::Query]);
    draft.apply(Edit::Host("localhost".into()));
    assert_eq!(expected(&draft), [DbStep::Tcp, DbStep::Auth, DbStep::Database, DbStep::Query]);
    draft.apply(Edit::SshConfig("ssh-1".into()));
    assert_eq!(expected(&draft)[..2], [DbStep::Tunnel, DbStep::Tcp]);
}

#[test]
fn while_it_runs_the_first_untold_step_runs_and_the_rest_wait() {
    let all = [DbStep::Tcp, DbStep::Auth, DbStep::Query];
    use CheckState::{Done, Running, Waiting};
    assert_eq!(states(&all, &[], true), [Running, Waiting, Waiting]);
    assert_eq!(states(&all, &[told(DbStep::Tcp, DbStepStatus::Ok)], true), [Done, Running, Waiting]);
}

#[test]
fn after_a_failure_the_rest_are_not_run_and_the_failed_one_says_why() {
    use CheckState::{Done, Failed, Skipped};
    let all = [DbStep::Tcp, DbStep::Auth, DbStep::Query];
    let reported = [told(DbStep::Tcp, DbStepStatus::Ok), told(DbStep::Auth, DbStepStatus::Failed)];
    for running in [true, false] {
        assert_eq!(states(&all, &reported, running), [Done, Failed, Skipped]);
    }
    let notes: Vec<bool> = lines(&all, &reported, false).iter().map(|line| line.note.is_some()).collect();
    assert_eq!(notes, [false, true, false]);
}

#[test]
fn a_failure_nobody_expected_is_still_listed() {
    let out = lines(&[DbStep::Tcp], &[told(DbStep::Tunnel, DbStepStatus::Failed)], false);
    let seen: Vec<(DbStep, CheckState)> = out.iter().map(|line| (line.step, line.state)).collect();
    assert_eq!(seen, [(DbStep::Tcp, CheckState::Skipped), (DbStep::Tunnel, CheckState::Failed)]);
}
