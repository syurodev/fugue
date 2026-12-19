//! The workspace-configuration side of the link thread (FUG-427): the commands the settings screen sends and
//! the answers. The `workspaces` topic is followed by the session tree already; the store reads this screen
//! again when it needs to, so nothing is followed here.
//!
//! Each read carries `seq`, taken when its call starts and rising across all calls, so a late answer to an
//! older call can be told from a newer one and dropped.

use std::sync::atomic::{AtomicU64, Ordering};

use super::accounts::RpcFailure;
use super::client::HostClient;
use super::effective_config::EffectiveConfig;
use super::worker::Updates;
use super::workspace_config::{ConfigIssue, PendingPolicy, WorkspaceDetail, WorkspaceSummary, CODE_CONFIG_TOO_LARGE, MAX_SAVE_BYTES};
use super::Update;

/// A pending change's two answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Confirm,
    Reject,
}

/// What the settings screen asks of the link. None of them waits on the UI thread. A command that holds the
/// text of a configuration has no `Debug`.
pub enum WorkspaceConfigCommand {
    List,
    Detail {
        workspace_id: String,
    },
    Effective {
        workspace_id: String,
    },
    Validate {
        workspace_id: String,
        raw_toml: String,
    },
    /// Validates, then stores the text if the host still holds `expected_hash`. A text with issues is not sent.
    Save {
        workspace_id: String,
        expected_hash: String,
        raw_toml: String,
    },
    /// Answers the pending change `pending` was read from. The host applies it only while that change is the one pending.
    Decide {
        workspace_id: String,
        pending: PendingPolicy,
        decision: Decision,
    },
}

#[derive(Debug)]
pub enum SaveOutcome {
    /// The host found problems; nothing was stored.
    Invalid(Vec<ConfigIssue>),
    Saved(Box<WorkspaceDetail>),
}

#[derive(Debug)]
pub enum WorkspaceConfigUpdate {
    Listed {
        seq: u64,
        result: Result<Vec<WorkspaceSummary>, RpcFailure>,
    },
    Detail {
        seq: u64,
        workspace_id: String,
        result: Result<Box<WorkspaceDetail>, RpcFailure>,
    },
    Effective {
        seq: u64,
        workspace_id: String,
        result: Result<EffectiveConfig, RpcFailure>,
    },
    Validated {
        seq: u64,
        workspace_id: String,
        result: Result<Vec<ConfigIssue>, RpcFailure>,
    },
    Saved {
        workspace_id: String,
        result: Result<SaveOutcome, RpcFailure>,
    },
    /// The workspace as it stands after the answer.
    Decided {
        workspace_id: String,
        decision: Decision,
        result: Result<Box<WorkspaceDetail>, RpcFailure>,
    },
}

static CALL_SEQ: AtomicU64 = AtomicU64::new(0);

fn next_seq() -> u64 {
    CALL_SEQ.fetch_add(1, Ordering::Relaxed) + 1
}

fn too_large(text: &str) -> bool {
    text.len() > MAX_SAVE_BYTES
}

async fn save(client: &HostClient, id: &str, raw_toml: &str, expected_hash: &str) -> Result<SaveOutcome, RpcFailure> {
    if too_large(raw_toml) {
        return Err(RpcFailure { code: CODE_CONFIG_TOO_LARGE.into() });
    }
    let issues = client.validate_config(id, raw_toml).await.map_err(RpcFailure::from)?;
    if !issues.is_empty() {
        return Ok(SaveOutcome::Invalid(issues));
    }
    let detail = client.update_workspace_config(id, raw_toml, expected_hash).await.map_err(RpcFailure::from)?;
    Ok(SaveOutcome::Saved(Box::new(detail)))
}

/// Runs a command on its own task and reports its answer.
pub fn dispatch(client: &HostClient, updates: &Updates, command: WorkspaceConfigCommand) {
    let (client, updates) = (client.clone(), updates.clone());
    let seq = next_seq();
    tokio::spawn(async move {
        let update = match command {
            WorkspaceConfigCommand::List => {
                WorkspaceConfigUpdate::Listed { seq, result: client.workspace_summaries().await.map_err(RpcFailure::from) }
            }
            WorkspaceConfigCommand::Detail { workspace_id } => {
                let result = client.workspace_detail(&workspace_id).await.map(Box::new).map_err(RpcFailure::from);
                WorkspaceConfigUpdate::Detail { seq, workspace_id, result }
            }
            WorkspaceConfigCommand::Effective { workspace_id } => {
                let result = client.effective_config(&workspace_id).await.map_err(RpcFailure::from);
                WorkspaceConfigUpdate::Effective { seq, workspace_id, result }
            }
            WorkspaceConfigCommand::Validate { workspace_id, raw_toml } => {
                let result = if too_large(&raw_toml) {
                    Err(RpcFailure { code: CODE_CONFIG_TOO_LARGE.into() })
                } else {
                    client.validate_config(&workspace_id, &raw_toml).await.map_err(RpcFailure::from)
                };
                WorkspaceConfigUpdate::Validated { seq, workspace_id, result }
            }
            WorkspaceConfigCommand::Save { workspace_id, expected_hash, raw_toml } => {
                let result = save(&client, &workspace_id, &raw_toml, &expected_hash).await;
                WorkspaceConfigUpdate::Saved { workspace_id, result }
            }
            WorkspaceConfigCommand::Decide { workspace_id, pending, decision } => {
                let answer = match decision {
                    Decision::Confirm => client.confirm_workspace_config(&workspace_id, &pending).await,
                    Decision::Reject => client.reject_workspace_config(&workspace_id, &pending).await,
                };
                let result = answer.map(Box::new).map_err(RpcFailure::from);
                WorkspaceConfigUpdate::Decided { workspace_id, decision, result }
            }
        };
        updates.send(Update::WorkspaceConfig(update));
    });
}

/// While there is no connection a command cannot run; the UI is told so it does not wait for an answer.
pub fn refuse(updates: &Updates, command: WorkspaceConfigCommand) {
    let failure = || RpcFailure { code: "unavailable".into() };
    let seq = next_seq();
    let update = match command {
        WorkspaceConfigCommand::List => WorkspaceConfigUpdate::Listed { seq, result: Err(failure()) },
        WorkspaceConfigCommand::Detail { workspace_id } => WorkspaceConfigUpdate::Detail { seq, workspace_id, result: Err(failure()) },
        WorkspaceConfigCommand::Effective { workspace_id } => {
            WorkspaceConfigUpdate::Effective { seq, workspace_id, result: Err(failure()) }
        }
        WorkspaceConfigCommand::Validate { workspace_id, .. } => {
            WorkspaceConfigUpdate::Validated { seq, workspace_id, result: Err(failure()) }
        }
        WorkspaceConfigCommand::Save { workspace_id, .. } => WorkspaceConfigUpdate::Saved { workspace_id, result: Err(failure()) },
        WorkspaceConfigCommand::Decide { workspace_id, decision, .. } => {
            WorkspaceConfigUpdate::Decided { workspace_id, decision, result: Err(failure()) }
        }
    };
    updates.send(Update::WorkspaceConfig(update));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_call_takes_a_higher_number_than_the_one_before() {
        let (a, b, c) = (next_seq(), next_seq(), next_seq());
        assert!(a < b && b < c);
    }

    #[test]
    fn a_text_over_the_save_cap_is_too_large_and_one_at_it_is_not() {
        assert!(!too_large(&"a".repeat(MAX_SAVE_BYTES)));
        assert!(too_large(&"a".repeat(MAX_SAVE_BYTES + 1)));
    }
}
