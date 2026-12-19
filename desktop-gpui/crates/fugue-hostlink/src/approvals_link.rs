//! The approvals side of the link thread (FUG-416): the two commands the store sends and the answers. Same shape as
//! `composer_link.rs`. The `interaction` topic is followed by `session_tree_link.rs`; its signal is forwarded here too
//! (`ApprovalsUpdate::Signal`), and the store reads the list again.
//!
//! Nothing here keeps or logs a command, a summary or an input: the values have a redacted `Debug` (see `approvals.rs`).

use std::sync::atomic::{AtomicU64, Ordering};

use super::accounts::RpcFailure;
use super::approvals::{AnswerSpec, Pending};
use super::approvals_form::QuestionsSpec;
use super::client::HostClient;
use super::worker::Updates;
use super::Update;

/// What the store asks of the link.
#[derive(Debug)]
pub enum ApprovalsCommand {
    /// Reads every pending request.
    Read,
    /// Sends one click's answer.
    Answer(AnswerSpec),
    /// Sends the answers to a question request (FUG-418).
    AnswerQuestions(QuestionsSpec),
}

/// What the approvals link tells the UI. `seq` is taken in call order: a read that started later has a higher one, so the
/// store drops an answer that arrives after a newer one. An answer's `seq` is taken when it returned, so a read that
/// started before it (lower) may still list the request it settled.
#[derive(Debug)]
pub enum ApprovalsUpdate {
    Pending {
        seq: u64,
        result: Result<Box<Pending>, RpcFailure>,
    },
    /// `command_id` names the click this answers: the store ignores a reply that is not for the click in flight.
    Answered {
        request_id: String,
        command_id: String,
        seq: u64,
        result: Result<(), RpcFailure>,
    },
}

/// Rises with every read and every finished answer, across the whole process.
static CALL_SEQ: AtomicU64 = AtomicU64::new(0);

fn next_seq() -> u64 {
    CALL_SEQ.fetch_add(1, Ordering::Relaxed) + 1
}

fn failure() -> RpcFailure {
    RpcFailure { code: "unavailable".into() }
}

/// Runs a command on its own task and reports its answer.
pub fn dispatch(client: &HostClient, updates: &Updates, command: ApprovalsCommand) {
    let (client, updates) = (client.clone(), updates.clone());
    let read_seq = next_seq();
    tokio::spawn(async move {
        let update = match command {
            ApprovalsCommand::Read => {
                ApprovalsUpdate::Pending { seq: read_seq, result: client.list_pending().await.map(Box::new).map_err(RpcFailure::from) }
            }
            ApprovalsCommand::Answer(spec) => {
                let (request_id, command_id) = (spec.request_id.clone(), spec.command_id.clone());
                let result = client.answer(spec).await.map_err(RpcFailure::from);
                ApprovalsUpdate::Answered { request_id, command_id, seq: next_seq(), result }
            }
            ApprovalsCommand::AnswerQuestions(spec) => {
                let (request_id, command_id) = (spec.request_id.clone(), spec.command_id.clone());
                let result = client.answer_questions(spec).await.map_err(RpcFailure::from);
                ApprovalsUpdate::Answered { request_id, command_id, seq: next_seq(), result }
            }
        };
        updates.send(Update::Approvals(update));
    });
}

/// The answer a command gets when it cannot leave the app: the link is down or the link thread is gone.
pub fn refused(command: &ApprovalsCommand) -> ApprovalsUpdate {
    match command {
        ApprovalsCommand::Read => ApprovalsUpdate::Pending { seq: next_seq(), result: Err(failure()) },
        ApprovalsCommand::Answer(AnswerSpec { request_id, command_id, .. })
        | ApprovalsCommand::AnswerQuestions(QuestionsSpec { request_id, command_id, .. }) => ApprovalsUpdate::Answered {
            request_id: request_id.clone(),
            command_id: command_id.clone(),
            seq: next_seq(),
            result: Err(failure()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_read_takes_a_higher_number_than_the_one_before() {
        let (a, b, c) = (next_seq(), next_seq(), next_seq());
        assert!(a < b && b < c);
    }

    #[test]
    fn with_no_connection_a_read_and_an_answer_are_both_answered_so_the_ui_never_waits() {
        let read = refused(&ApprovalsCommand::Read);
        let ApprovalsUpdate::Pending { result, .. } = read else { panic!("a read answer") };
        assert_eq!(result.err().map(|f| f.code), Some("unavailable".to_owned()));
        let spec = AnswerSpec {
            command_id: "c".into(),
            incarnation: "i".into(),
            request_id: "r".into(),
            outcome: "allowed".into(),
            option_id: None,
        };
        let ApprovalsUpdate::Answered { request_id, command_id, result, .. } = refused(&ApprovalsCommand::Answer(spec)) else {
            panic!("an answer")
        };
        assert_eq!((request_id.as_str(), command_id.as_str(), result.is_err()), ("r", "c", true));
    }
}
