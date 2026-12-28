//! Host-gated task control state for running tool/subagent rows and stoppable notices (FUG-556).
//!
//! Pure state + double-gating: checks vault lock, host `ComposerSession.background_task_control`,
//! per-row `can_background` / `can_stop` + non-empty `task_id`, and in-flight deduplication before
//! returning a `ComposerCommand`.

use fugue_hostlink::{ComposerCommand, Write};

use crate::rows_model::RowsState;

/// Host capability and button labels propagated from `ComposerSession` (FUG-548).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskControls {
    pub enabled: bool,
    pub background_label: String,
    pub stop_label: String,
}

/// In-flight state and host capability for task control RPCs on one session transcript.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct TaskControlsState {
    pub(super) config: TaskControls,
    inflight_background: Option<String>,
    inflight_stop: Option<String>,
    inflight_interrupt: bool,
    /// "Send now" on a waiting message (`send_now.rs`): the host's words and the calls out.
    pub(super) send_now: crate::send_now::SendNowState,
}

impl TaskControlsState {
    pub(super) fn set_config(&mut self, config: TaskControls) -> bool {
        if self.config == config {
            return false;
        }
        self.config = config;
        true
    }

    pub(super) fn clear_inflight(&mut self) -> bool {
        let had = self.inflight_background.is_some() || self.inflight_stop.is_some() || self.inflight_interrupt;
        self.inflight_background = None;
        self.inflight_stop = None;
        self.inflight_interrupt = false;
        self.send_now.clear_inflight();
        had
    }

    pub(super) fn on_written(&mut self, op: Write) -> bool {
        match op {
            Write::BackgroundTask => self.inflight_background.take().is_some(),
            Write::StopTask => self.inflight_stop.take().is_some(),
            Write::Interrupt => std::mem::replace(&mut self.inflight_interrupt, false),
            _ => false,
        }
    }

    pub(super) fn background_pending(&self) -> bool {
        self.inflight_background.is_some()
    }

    pub(super) fn stop_pending(&self) -> bool {
        self.inflight_stop.is_some()
    }

    pub(super) fn interrupt_pending(&self) -> bool {
        self.inflight_interrupt
    }
}

impl RowsState {
    /// Returns the host's task control capability and button labels for this session.
    pub fn task_controls(&self) -> &TaskControls {
        &self.task_controls.config
    }

    /// Updates task control capability and labels from `ComposerSession`. Returns true if changed.
    pub fn set_task_controls(&mut self, config: TaskControls) -> bool {
        self.task_controls.set_config(config)
    }

    /// True while a `BackgroundSessionTask` RPC is in flight for this session.
    pub fn background_pending(&self) -> bool {
        self.task_controls.background_pending()
    }

    /// True while a `StopSessionTask` RPC is in flight for this session.
    pub fn stop_pending(&self) -> bool {
        self.task_controls.stop_pending()
    }

    /// True while an `Interrupt` RPC is in flight for this session.
    pub fn interrupt_pending(&self) -> bool {
        self.task_controls.interrupt_pending()
    }

    /// Clears all in-flight task control markers (vault lock or reconnect). Returns true if any cleared.
    pub fn clear_task_controls_inflight(&mut self) -> bool {
        self.task_controls.clear_inflight()
    }

    /// Marks the matching task control op as completed when `ComposerUpdate::Written` arrives.
    pub fn on_task_control_written(&mut self, op: Write) -> bool {
        self.task_controls.on_written(op)
    }

    /// Validates and builds a `BackgroundSessionTask` command.
    ///
    /// Refused when: no session is open, vault is locked, host capability is off,
    /// item is missing or `can_background` is false, or a background call is already in flight.
    pub fn request_background_task(&mut self, item_id: &str, command_id: String) -> Option<ComposerCommand> {
        let session_id = self.session()?.to_owned();
        if self.locked() || !self.task_controls.config.enabled || self.task_controls.background_pending() {
            return None;
        }
        let item = self.item(item_id)?;
        if !item.spec.running || !item.spec.can_background {
            return None;
        }
        self.task_controls.inflight_background = Some(item_id.to_owned());
        Some(ComposerCommand::BackgroundTask { command_id, session_id, tool_use_id: item_id.to_owned() })
    }

    /// Validates and builds a `StopSessionTask` command.
    ///
    /// Refused when: no session is open, vault is locked, host capability is off,
    /// `task_id` is empty, no item holds that `task_id` with `can_stop == true`,
    /// or a stop call is already in flight.
    pub fn request_stop_task(&mut self, task_id: &str, command_id: String) -> Option<ComposerCommand> {
        let session_id = self.session()?.to_owned();
        if task_id.is_empty() || self.locked() || !self.task_controls.config.enabled || self.task_controls.stop_pending() {
            return None;
        }
        if !self.has_stoppable_task(task_id) {
            return None;
        }
        self.task_controls.inflight_stop = Some(task_id.to_owned());
        Some(ComposerCommand::StopTask { command_id, session_id, task_id: task_id.to_owned() })
    }

    /// Validates and builds a session `Interrupt` command (used by stoppable notice rows).
    ///
    /// Refused when: no session is open, vault is locked, or an interrupt is already in flight.
    pub fn request_interrupt_session(&mut self, command_id: String) -> Option<ComposerCommand> {
        let session_id = self.session()?.to_owned();
        if self.locked() || self.task_controls.interrupt_pending() {
            return None;
        }
        self.task_controls.inflight_interrupt = true;
        Some(ComposerCommand::Interrupt { command_id, session_id })
    }
}

#[cfg(test)]
#[path = "task_controls_tests.rs"]
mod tests;
