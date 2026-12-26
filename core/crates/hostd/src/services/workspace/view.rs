//! The shapes a workspace leaves the host in: the response of a lifecycle call, the summary of
//! the list and of the `workspaces` topic.

use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::workspace::v1 as pb;
use fugue_workspace::Workspace;
use serde::Serialize;

use crate::services::gojson;

/// The payload of an event and an entry of the topic's snapshot. The fields are in Go's order.
#[derive(Serialize)]
pub(super) struct Summary<'a> {
    id: &'a str,
    name: &'a str,
    missing_roots: &'a [String],
    config_revision: i64,
    pending_policy_confirmation: bool,
}

impl<'a> Summary<'a> {
    pub(super) fn of(workspace: &'a Workspace) -> Self {
        Self {
            id: &workspace.id,
            name: &workspace.name,
            missing_roots: &workspace.missing_roots,
            config_revision: workspace.config_revision,
            pending_policy_confirmation: workspace.pending_confirmation,
        }
    }
}

pub(super) fn payload(value: &impl Serialize) -> Result<Vec<u8>, Error> {
    gojson::marshal(value).map_err(|_| Error::new(Code::Internal, "marshal workspace summaries"))
}

pub(super) fn summary(workspace: &Workspace) -> pb::WorkspaceSummary {
    pb::WorkspaceSummary {
        id: workspace.id.clone(),
        name: workspace.name.clone(),
        missing_roots: workspace.missing_roots.clone(),
        config_revision: workspace.config_revision,
        pending_policy_confirmation: workspace.pending_confirmation,
        ..Default::default()
    }
}

/// The workspace of a response, with the bytes of its `fugue.toml`.
pub(super) fn workspace(workspace: &Workspace, raw_toml: Vec<u8>) -> pb::Workspace {
    let roots = workspace
        .roots
        .iter()
        .map(|root| pb::Root {
            name: root.name.clone(),
            path: root.path.clone(),
            access: root.access.clone(),
            missing: workspace.missing_roots.contains(&root.name),
            ..Default::default()
        })
        .collect();
    let policy_diff = workspace
        .policy_diff
        .iter()
        .map(|diff| pb::PolicyDiffEntry {
            key: diff.key.to_owned(),
            old_value: diff.old.clone(),
            new_value: diff.new.clone(),
            ..Default::default()
        })
        .collect();
    let error = workspace.config_error.as_ref();
    let position = error.and_then(|error| error.position).unwrap_or_default();
    pb::Workspace {
        id: workspace.id.clone(),
        name: workspace.name.clone(),
        roots,
        missing_roots: workspace.missing_roots.clone(),
        raw_toml,
        config_hash: workspace.config_hash.clone(),
        config_revision: workspace.config_revision,
        policy_revision: workspace.policy_revision,
        pending_policy_confirmation: workspace.pending_confirmation,
        policy_diff,
        created_at: workspace.created_at.clone(),
        config_error_key: error.and_then(|error| error.key.clone()).unwrap_or_default(),
        config_error_line: position.0.into(),
        config_error_column: position.1.into(),
        ..Default::default()
    }
}
