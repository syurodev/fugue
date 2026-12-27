//! Pure state model for the Subagents slot (FUG-555): run ordering, paging, live refresh,
//! host wording, vault lock gating, and stop guards. Tested without a GPUI window.

use fugue_hostlink::{ComposerCommand, RpcFailure, SubagentList, SubagentRowsPage, SubagentRun, SubagentWording, Write};

use crate::rows_model::{Change, Read, RowsState};
use crate::task_controls::TaskControls;

/// Monotonic tag across all subagent reads so stale responses are dropped.
fn fresh_tag() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SubagentsPhase {
    #[default]
    NoSession,
    Loading,
    Ready,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubagentsRead {
    List {
        session_id: String,
        tag: u64,
    },
    Rows {
        session_id: String,
        subagent_item_id: String,
        before_sequence: u64,
        tag: u64,
    },
    /// A read one of the run's rows needs: a detail, a message's text or an image.
    Row {
        session_id: String,
        read: Read,
    },
}

#[derive(Default)]
pub struct SubagentsState {
    session: Option<String>,
    list: SubagentList,
    list_phase: SubagentsPhase,
    list_inflight: Option<u64>,
    list_dirty: bool,
    selected_id: Option<String>,
    detail_phase: SubagentsPhase,
    detail_rows: RowsState,
    detail_wording: SubagentWording,
    detail_inflight: Option<(u64, u64)>, // (tag, before_sequence)
    detail_dirty: bool,
    vault_locked: bool,
    task_controls: TaskControls,
    stop_inflight: bool,
    /// The row reads not yet answered: the session's transcript hears the same updates, and these are not for it.
    awaited: Vec<Read>,
}

impl SubagentsState {
    pub fn session(&self) -> Option<&str> {
        self.session.as_deref()
    }

    pub fn list(&self) -> &SubagentList {
        &self.list
    }

    pub fn list_phase(&self) -> SubagentsPhase {
        self.list_phase
    }

    pub fn detail_phase(&self) -> SubagentsPhase {
        self.detail_phase
    }

    pub fn selected_id(&self) -> Option<&str> {
        self.selected_id.as_deref()
    }

    pub fn detail_rows(&self) -> &RowsState {
        &self.detail_rows
    }

    pub fn detail_rows_mut(&mut self) -> &mut RowsState {
        &mut self.detail_rows
    }

    pub fn detail_has_more(&self) -> bool {
        self.detail_rows.has_more()
    }

    pub fn locked(&self) -> bool {
        self.vault_locked || self.detail_rows.locked()
    }

    pub fn stop_pending(&self) -> bool {
        self.stop_inflight
    }

    /// Host wording: prefers detail wording when set, falls back to list wording.
    pub fn wording(&self) -> &SubagentWording {
        if !self.detail_wording.is_empty() {
            &self.detail_wording
        } else {
            &self.list.wording
        }
    }

    /// Runs ordered with active runs first, then preserving the host's newest-first order.
    pub fn ordered_runs(&self) -> Vec<&SubagentRun> {
        let mut active = Vec::new();
        let mut done = Vec::new();
        for run in &self.list.runs {
            if run.is_active() {
                active.push(run);
            } else {
                done.push(run);
            }
        }
        active.extend(done);
        active
    }

    pub fn selected_run(&self) -> Option<&SubagentRun> {
        let id = self.selected_id.as_deref()?;
        self.list.runs.iter().find(|r| r.id == id)
    }

    pub fn select_session(&mut self, session_id: Option<String>) -> Vec<SubagentsRead> {
        if self.session == session_id {
            return Vec::new();
        }
        let vault_locked = self.vault_locked;
        let task_controls = self.task_controls.clone();
        *self = Self { session: session_id, vault_locked, task_controls, ..Self::default() };
        self.detail_rows.set_locked(vault_locked);
        if self.session.is_some() {
            self.list_phase = SubagentsPhase::Loading;
            self.pump_list()
        } else {
            Vec::new()
        }
    }

    /// Seeds a complete state for offscreen screenshots and tests.
    pub fn seed(&mut self, session_id: &str, list: SubagentList, locked: bool, task_controls: TaskControls) {
        self.session = Some(session_id.to_owned());
        self.list = list;
        self.list_phase = SubagentsPhase::Ready;
        self.task_controls = task_controls;
        self.set_vault_locked(locked);
    }

    pub fn seed_detail(&mut self, run_id: &str, page: SubagentRowsPage) -> Change {
        self.selected_id = Some(run_id.to_owned());
        self.detail_phase = SubagentsPhase::Ready;
        if !page.wording.is_empty() {
            self.detail_wording = page.wording;
        }
        if self.vault_locked {
            self.detail_rows.clear_subagent(true);
            return Change { reset: true, ..Change::default() };
        }
        let session = self.session.clone().unwrap_or_default();
        self.detail_rows.apply_subagent_page(&session, page.rows, page.items, page.has_more, page.next_before_sequence, false)
    }

    /// Called on `transcript:<id>` events to refresh the list (and active detail view).
    pub fn on_transcript_event(&mut self) -> Vec<SubagentsRead> {
        let mut reads = self.refresh_list();
        if self.selected_id.is_some() {
            reads.extend(self.refresh_detail());
        }
        reads
    }

    pub fn refresh_list(&mut self) -> Vec<SubagentsRead> {
        if self.session.is_none() {
            return Vec::new();
        }
        if self.list_inflight.is_some() {
            self.list_dirty = true;
            return Vec::new();
        }
        self.pump_list()
    }

    pub fn refresh_detail(&mut self) -> Vec<SubagentsRead> {
        if self.session.is_none() || self.selected_id.is_none() {
            return Vec::new();
        }
        if self.detail_inflight.is_some() {
            self.detail_dirty = true;
            return Vec::new();
        }
        self.pump_detail(0)
    }

    /// Whether this run's detail is already loaded and shown: opening it again reads nothing and keeps the list.
    pub fn shows(&self, run_id: &str) -> bool {
        self.selected_id.as_deref() == Some(run_id) && self.detail_phase == SubagentsPhase::Ready
    }

    pub fn open_run(&mut self, run_id: String) -> Vec<SubagentsRead> {
        if self.shows(&run_id) {
            return Vec::new();
        }
        self.selected_id = Some(run_id);
        self.detail_phase = SubagentsPhase::Loading;
        self.detail_inflight = None;
        self.detail_dirty = false;
        self.detail_rows.clear_subagent(self.vault_locked);
        self.pump_detail(0)
    }

    pub fn back_to_list(&mut self) {
        self.selected_id = None;
        self.detail_phase = SubagentsPhase::NoSession;
        self.detail_inflight = None;
        self.detail_dirty = false;
        self.detail_rows.clear_subagent(self.vault_locked);
    }

    pub fn request_older(&mut self) -> Vec<SubagentsRead> {
        if !self.detail_has_more() || self.detail_inflight.is_some() {
            return Vec::new();
        }
        let before = self.detail_rows.next_before_sequence();
        if before == 0 {
            return Vec::new();
        }
        self.pump_detail(before)
    }

    pub fn on_list(&mut self, session_id: &str, tag: u64, result: Result<Box<SubagentList>, RpcFailure>) -> Vec<SubagentsRead> {
        if self.session.as_deref() != Some(session_id) || self.list_inflight != Some(tag) {
            return Vec::new();
        }
        self.list_inflight = None;
        match result {
            Ok(mut list) => {
                if self.vault_locked {
                    for run in &mut list.runs {
                        run.clear_content();
                    }
                }
                self.list = *list;
                self.list_phase = SubagentsPhase::Ready;
            }
            Err(_) if self.list_phase == SubagentsPhase::Loading => {
                self.list_phase = SubagentsPhase::Failed;
            }
            Err(_) => {}
        }
        if self.list_dirty {
            self.list_dirty = false;
            self.pump_list()
        } else {
            Vec::new()
        }
    }

    pub fn on_rows(
        &mut self,
        session_id: &str,
        run_id: &str,
        before_sequence: u64,
        tag: u64,
        result: Result<Box<SubagentRowsPage>, RpcFailure>,
    ) -> (Change, Vec<SubagentsRead>) {
        let matches = self.session.as_deref() == Some(session_id)
            && self.selected_id.as_deref() == Some(run_id)
            && self.detail_inflight == Some((tag, before_sequence));
        if !matches {
            return (Change::default(), Vec::new());
        }
        self.detail_inflight = None;
        let change = match result {
            Ok(page) => {
                if !page.wording.is_empty() {
                    self.detail_wording = page.wording;
                }
                self.detail_phase = SubagentsPhase::Ready;
                if self.vault_locked {
                    self.detail_rows.clear_subagent(true);
                    Change { reset: true, ..Change::default() }
                } else {
                    self.detail_rows.apply_subagent_page(
                        session_id,
                        page.rows,
                        page.items,
                        page.has_more,
                        page.next_before_sequence,
                        before_sequence > 0,
                    )
                }
            }
            Err(_) if self.detail_phase == SubagentsPhase::Loading && before_sequence == 0 => {
                self.detail_phase = SubagentsPhase::Failed;
                Change::default()
            }
            Err(_) => Change::default(),
        };
        let mut next = if self.detail_dirty {
            self.detail_dirty = false;
            self.pump_detail(0)
        } else {
            Vec::new()
        };
        // A new page can name a row that opens by default, or one whose detail was not stored before.
        let reads = self.detail_rows.follow_reads();
        next.extend(self.row_reads(reads));
        (change, next)
    }

    /// An unlock reads again what a lock wiped, or what was asked for while it held (FUG-662).
    pub fn set_vault_locked(&mut self, locked: bool) -> Vec<SubagentsRead> {
        let unlocked = self.vault_locked && !locked;
        self.vault_locked = locked;
        if locked {
            for run in &mut self.list.runs {
                run.clear_content();
            }
            self.detail_rows.clear_subagent(true);
            self.stop_inflight = false;
        } else {
            self.detail_rows.set_locked(false);
        }
        if unlocked {
            self.on_transcript_event()
        } else {
            Vec::new()
        }
    }

    pub fn set_task_controls(&mut self, config: TaskControls) -> bool {
        if self.task_controls == config {
            return false;
        }
        self.task_controls = config;
        true
    }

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

    fn pump_list(&mut self) -> Vec<SubagentsRead> {
        let Some(session_id) = self.session.clone() else { return Vec::new() };
        let tag = fresh_tag();
        self.list_inflight = Some(tag);
        vec![SubagentsRead::List { session_id, tag }]
    }

    fn pump_detail(&mut self, before_sequence: u64) -> Vec<SubagentsRead> {
        let (Some(session_id), Some(subagent_item_id)) = (self.session.clone(), self.selected_id.clone()) else {
            return Vec::new();
        };
        let tag = fresh_tag();
        self.detail_inflight = Some((tag, before_sequence));
        vec![SubagentsRead::Rows { session_id, subagent_item_id, before_sequence, tag }]
    }
}

#[path = "subagents_row_reads.rs"]
mod row_reads;

#[cfg(test)]
#[path = "subagents_model_tests.rs"]
mod tests;
