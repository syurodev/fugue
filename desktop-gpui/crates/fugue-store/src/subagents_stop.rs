//! Stopping the open run (FUG-555): when it may be asked for, and the one request on its way.

use fugue_hostlink::{ComposerCommand, Write};

use super::SubagentsState;

impl SubagentsState {
    /// True only when vault is unlocked, session has capability, run is active, and `task_id` is non-empty.
    pub fn can_stop_selected(&self) -> bool {
        if self.locked() || !self.task_controls.enabled || self.stop_inflight {
            return false;
        }
        let Some(run) = self.selected_run() else { return false };
        run.is_active() && !run.task_id.is_empty()
    }

    pub fn request_stop_selected(&mut self, command_id: String) -> Option<ComposerCommand> {
        if !self.can_stop_selected() {
            return None;
        }
        let session_id = self.session.clone()?;
        let task_id = self.selected_run()?.task_id.clone();
        self.stop_inflight = true;
        Some(ComposerCommand::StopTask { command_id, session_id, task_id })
    }

    pub fn on_task_control_written(&mut self, op: Write) -> bool {
        if op == Write::StopTask && self.stop_inflight {
            self.stop_inflight = false;
            return true;
        }
        false
    }
}
