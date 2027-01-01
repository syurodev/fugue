//! The lines of a connection test: the steps the settings run, listed before the host reports them so that the
//! list does not grow while it runs, and how each one stands.

use fugue_store::{database_step_failure, DbSslMode, DbStep, DbStepStatus, DbTestStep};
use ui_kit::CheckState;

use crate::draft::Draft;
use crate::engines::engine;

/// The steps a test of these settings runs, in the host's order.
pub fn expected(draft: &Draft) -> Vec<DbStep> {
    let mut steps = Vec::new();
    if !draft.ssh_config_id.is_empty() {
        steps.push(DbStep::Tunnel);
    }
    steps.push(DbStep::Tcp);
    if engine(draft.engine).ssl && draft.ssl_mode != DbSslMode::Disable {
        steps.push(DbStep::Ssl);
    }
    steps.extend([DbStep::Auth, DbStep::Database, DbStep::Query]);
    steps
}

pub fn label(step: DbStep) -> &'static str {
    match step {
        DbStep::Tunnel => "SSH Tunnel",
        DbStep::Tcp => "Reach the Server",
        DbStep::Ssl => "SSL Handshake",
        DbStep::Auth => "Sign In",
        DbStep::Database => "Open the Database",
        DbStep::Query => "Run SELECT 1",
        DbStep::Unknown => "Another Step",
    }
}

pub struct Line {
    pub step: DbStep,
    pub state: CheckState,
    /// What a failed step asks for.
    pub note: Option<&'static str>,
}

/// `running`: no result has come yet.
pub fn lines(expected: &[DbStep], reported: &[DbTestStep], running: bool) -> Vec<Line> {
    let failed = reported.iter().any(|s| s.status == DbStepStatus::Failed);
    let mut next_runs = running && !failed;
    let mut line = |step: DbStep| {
        // A later report of a step replaces the earlier one.
        let told = reported.iter().rev().find(|s| s.step == step);
        let (state, note) = match told {
            Some(told) if told.status == DbStepStatus::Failed => (CheckState::Failed, Some(database_step_failure(told))),
            Some(_) => (CheckState::Done, None),
            None if std::mem::take(&mut next_runs) => (CheckState::Running, None),
            None if running && !failed => (CheckState::Waiting, None),
            None => (CheckState::Skipped, None),
        };
        Line { step, state, note }
    };
    let mut out: Vec<Line> = expected.iter().map(|step| line(*step)).collect();
    // A failed step that was not expected is still shown: it is what went wrong.
    for told in reported.iter().filter(|s| s.status == DbStepStatus::Failed && !expected.contains(&s.step)) {
        out.push(line(told.step));
    }
    out
}

#[cfg(test)]
#[path = "steps_tests.rs"]
mod tests;
