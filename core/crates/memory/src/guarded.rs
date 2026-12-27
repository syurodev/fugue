//! What a host asks of the store around the write of an agent: whether it would be taken, before
//! anybody is asked to allow it, and whether it may still be committed, on the database thread.

use std::sync::Arc;

use fugue_storage::rusqlite::Transaction;

use crate::checks::{check, Candidate};
use crate::entry::{AddInput, AnchorInput, InvalidateInput, UpdateInput};
use crate::error::Failure;
use crate::store::{require, Memory};
use crate::write::{content_candidate, load_at, require_revision, Gate};

/// Commits the transaction of a write, or refuses it and so rolls it back. It runs on the database
/// thread, after everything a write waits for.
pub type CommitGate = Arc<dyn Fn(Transaction<'_>) -> Result<(), Failure> + Send + Sync>;

fn anchors_named(anchors: &[AnchorInput]) -> Result<(), Failure> {
    for anchor in anchors {
        require(&[&anchor.root_name, &anchor.rel_path], "anchor root_name and rel_path are required")?;
    }
    Ok(())
}

impl Memory {
    /// This memory, with every write committed by `gate`.
    #[must_use]
    pub fn committing_with(&self, gate: CommitGate) -> Self {
        Self { commit: Some(gate), ..self.clone() }
    }

    /// Counts a write the host refused against the hourly limit of its session.
    pub fn charge_refusal(&self, session_id: &str) {
        self.refused.note(session_id, self.now().millis());
    }

    pub(crate) fn commit(&self, tx: Transaction<'_>) -> Result<(), Failure> {
        match &self.commit {
            Some(gate) => gate(tx),
            None => Ok(tx.commit()?),
        }
    }

    /// What [`Memory::add`] would refuse, without writing. The files of anchors are not read.
    pub(crate) async fn preflight_add(&self, input: &AddInput) -> Result<(), Failure> {
        require(&[&input.workspace_id], "workspace_id is required")?;
        check(&*self.parts.scanner, &content_candidate(input))?;
        anchors_named(&input.anchors)?;
        let gate = Gate::content(input, "");
        self.db(move |memory, conn| memory.database_checks(conn, &gate)).await
    }

    /// What [`Memory::update`] would refuse, without writing.
    pub(crate) async fn preflight_update(&self, input: &UpdateInput) -> Result<(), Failure> {
        let UpdateInput { id, expected_revision, content } = input;
        require(&[&content.workspace_id, id], "workspace_id and id are required")?;
        require_revision(*expected_revision)?;
        check(&*self.parts.scanner, &content_candidate(content))?;
        anchors_named(&content.anchors)?;
        let gate = Gate::content(content, id);
        let (workspace_id, id, revision) = (content.workspace_id.clone(), id.clone(), *expected_revision);
        self.db(move |memory, conn| {
            memory.database_checks(conn, &gate)?;
            load_at(conn, &workspace_id, &id, revision).map(drop)
        })
        .await
    }

    /// What [`Memory::invalidate`] would refuse, without writing.
    pub(crate) async fn preflight_invalidate(&self, input: &InvalidateInput) -> Result<(), Failure> {
        require(&[&input.workspace_id, &input.id], "workspace_id and id are required")?;
        require_revision(input.expected_revision)?;
        require(&[&input.reason], "invalidation reason is required")?;
        let candidate = Candidate { invalid_reason: &input.reason, superseded_by: &input.superseded_by, ..Candidate::default() };
        check(&*self.parts.scanner, &candidate)?;
        let gate = Gate {
            workspace_id: input.workspace_id.clone(),
            entry_id: input.id.clone(),
            session_id: input.provenance.session_id.clone(),
            label: None,
        };
        let (workspace_id, id, revision) = (input.workspace_id.clone(), input.id.clone(), input.expected_revision);
        self.db(move |memory, conn| {
            memory.database_checks(conn, &gate)?;
            load_at(conn, &workspace_id, &id, revision).map(drop)
        })
        .await
    }
}
