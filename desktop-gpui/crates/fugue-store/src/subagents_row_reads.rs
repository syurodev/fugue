//! The reads of a run's rows (FUG-654): which are awaited, and what their answers change in the run's own rows.

use fugue_hostlink::RowsUpdate;

use super::{SubagentsRead, SubagentsState};
use crate::rows_model::{Change, Read, Step};

impl SubagentsState {
    /// Takes the reads the run's rows ask for, so that their answers are claimed by this state.
    pub fn row_reads(&mut self, reads: Vec<Read>) -> Vec<SubagentsRead> {
        let Some(session_id) = self.session.clone() else { return Vec::new() };
        self.awaited.extend(reads.iter().cloned());
        reads.into_iter().map(|read| SubagentsRead::Row { session_id: session_id.clone(), read }).collect()
    }

    /// The reads of the run's rows that have no answer yet.
    pub fn awaited(&self) -> &[Read] {
        &self.awaited
    }

    /// Whether `update` answers one of those reads; a read is claimed once. The others are the session transcript's.
    pub fn claims(&mut self, update: &RowsUpdate) -> bool {
        let (session_id, read) = match update {
            RowsUpdate::Window { .. } => return false,
            RowsUpdate::Item { session_id, item_id, .. } => (session_id, Read::Item { item_id: item_id.clone() }),
            RowsUpdate::Detail { session_id, item_id, full, .. } => (session_id, Read::Detail { item_id: item_id.clone(), full: *full }),
            RowsUpdate::LocalImage { session_id, workspace_id, root_name, path, .. } => {
                let read = Read::LocalImage { workspace_id: workspace_id.clone(), root_name: root_name.clone(), path: path.clone() };
                (session_id, read)
            }
            RowsUpdate::RemoteImage { session_id, src, .. } => (session_id, Read::RemoteImage { src: src.clone() }),
            // Only the session's own list asks for these: a run's rows draw no picture.
            RowsUpdate::Attachment { .. } => return false,
        };
        let asked = self.awaited.iter().position(|held| *held == read);
        let Some(at) = asked.filter(|_| self.session.as_ref() == Some(session_id)) else { return false };
        self.awaited.remove(at);
        true
    }

    /// Applies an answer that `claims` took.
    pub fn on_row_update(&mut self, update: RowsUpdate) -> (Change, Vec<SubagentsRead>) {
        // An answer that left the host before the vault locked brings nothing back in.
        if self.vault_locked {
            return (Change::default(), Vec::new());
        }
        let rows = &mut self.detail_rows;
        let step = match update {
            RowsUpdate::Window { .. } | RowsUpdate::Attachment { .. } => Step::default(),
            RowsUpdate::Item { session_id, item_id, result } => rows.on_item(&session_id, &item_id, result),
            RowsUpdate::Detail { session_id, item_id, full, result } => rows.on_detail(&session_id, &item_id, full, result),
            RowsUpdate::LocalImage { session_id, workspace_id, root_name, path, result } => {
                rows.on_local_image(&session_id, &workspace_id, &root_name, &path, result)
            }
            RowsUpdate::RemoteImage { session_id, src, result } => rows.on_remote_image(&session_id, &src, result),
        };
        let next = self.row_reads(step.reads);
        (step.change, next)
    }
}
