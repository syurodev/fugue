//! GPUI entity wrapper around `SubagentsState` (FUG-555): sends reads over the hostlink handle,
//! keeps the detail view's `MessageScrollerState` in sync, and forwards `StopSessionTask`.

use fugue_hostlink::{Command, Handle, SubagentList, SubagentRowsPage, SubagentsCommand, SubagentsUpdate, Write};
use gpui::prelude::*;
use gpui::{px, Context, Entity};
use gpui_component::message_scroller::MessageScrollerState;

use crate::rows_model::Change;
use crate::subagents_model::{SubagentsRead, SubagentsState};
use crate::task_controls::TaskControls;

const ESTIMATED_ROW: f32 = 72.0;

pub struct SubagentsStore {
    host: Option<Handle>,
    state: SubagentsState,
    scroller: Entity<MessageScrollerState>,
}

impl SubagentsStore {
    pub fn live(host: Handle, session_id: String, cx: &mut Context<Self>) -> Self {
        let scroller = cx.new(|cx| MessageScrollerState::new(0, cx).with_uniform_item_height(px(ESTIMATED_ROW)));
        cx.observe(&scroller, |_, _, cx| cx.notify()).detach();
        crate::zoomed::remeasure_on_zoom(&scroller, cx);
        let mut state = SubagentsState::default();
        let reads = state.select_session(Some(session_id));
        let this = Self { host: Some(host), state, scroller };
        this.send(reads);
        this
    }

    pub fn demo(session_id: String, cx: &mut Context<Self>) -> Self {
        let scroller = cx.new(|cx| MessageScrollerState::new(0, cx).with_uniform_item_height(px(ESTIMATED_ROW)));
        cx.observe(&scroller, |_, _, cx| cx.notify()).detach();
        crate::zoomed::remeasure_on_zoom(&scroller, cx);
        let mut state = SubagentsState::default();
        state.seed(&session_id, crate::demo_subagents::list(), false, TaskControls::default());
        Self { host: None, state, scroller }
    }

    pub fn state(&self) -> &SubagentsState {
        &self.state
    }

    pub fn scroller(&self) -> &Entity<MessageScrollerState> {
        &self.scroller
    }

    /// Seeds sample list/detail state (used by offscreen screenshots).
    pub fn seed(&mut self, session_id: &str, list: SubagentList, locked: bool, task_controls: TaskControls, cx: &mut Context<Self>) {
        self.state.seed(session_id, list, locked, task_controls);
        cx.notify();
    }

    pub fn seed_detail(&mut self, run_id: &str, page: SubagentRowsPage, cx: &mut Context<Self>) {
        let change = self.state.seed_detail(run_id, page);
        self.sync_scroller(&change, cx);
        cx.notify();
    }

    pub fn on_transcript_event(&mut self, cx: &mut Context<Self>) {
        let reads = self.state.on_transcript_event();
        if !reads.is_empty() {
            self.send(reads);
            cx.notify();
        }
    }

    pub fn retry_list(&mut self, cx: &mut Context<Self>) {
        let reads = self.state.refresh_list();
        self.send(reads);
        cx.notify();
    }

    pub fn open_run(&mut self, run_id: String, cx: &mut Context<Self>) {
        // The run already shown keeps its rows and its place: a reset would empty the list with no read to fill it.
        if self.state.shows(&run_id) {
            return;
        }
        let reads = self.state.open_run(run_id);
        self.scroller.update(cx, |s, cx| s.reset(0, cx));
        self.send(reads);
        cx.notify();
    }

    pub fn back_to_list(&mut self, cx: &mut Context<Self>) {
        self.state.back_to_list();
        self.scroller.update(cx, |s, cx| s.reset(0, cx));
        cx.notify();
    }

    pub fn load_older(&mut self, cx: &mut Context<Self>) {
        let reads = self.state.request_older();
        if !reads.is_empty() {
            self.send(reads);
            cx.notify();
        }
    }

    pub fn jump_to_latest(&mut self, cx: &mut Context<Self>) {
        self.scroller.update(cx, |s, cx| s.scroll_to_end(cx));
        cx.notify();
    }

    pub fn stop_selected(&mut self, cx: &mut Context<Self>) {
        let Some(host) = &self.host else { return };
        if let Some(cmd) = self.state.request_stop_selected(uuid::Uuid::new_v4().to_string()) {
            host.send(Command::Composer(cmd));
            cx.notify();
        }
    }

    pub fn set_task_controls(&mut self, config: TaskControls, cx: &mut Context<Self>) {
        if self.state.set_task_controls(config) {
            cx.notify();
        }
    }

    pub fn on_task_control_written(&mut self, op: Write, cx: &mut Context<Self>) {
        if self.state.on_task_control_written(op) {
            cx.notify();
        }
    }

    pub fn set_vault_locked(&mut self, locked: bool, cx: &mut Context<Self>) {
        self.state.set_vault_locked(locked);
        if locked {
            self.scroller.update(cx, |s, cx| s.reset(0, cx));
        }
        cx.notify();
    }

    pub fn toggle_open(&mut self, key: &str, default: bool, ix: usize, cx: &mut Context<Self>) {
        let _ = self.state.detail_rows_mut().toggle(key, default);
        self.scroller.update(cx, |s, cx| s.remeasure_items(ix..ix + 1, cx));
        cx.notify();
    }

    pub fn apply(&mut self, update: SubagentsUpdate, cx: &mut Context<Self>) {
        match update {
            SubagentsUpdate::List { session_id, tag, result } => {
                let reads = self.state.on_list(&session_id, tag, result);
                self.send(reads);
            }
            SubagentsUpdate::Rows { session_id, subagent_item_id, before_sequence, tag, result } => {
                let (change, reads) = self.state.on_rows(&session_id, &subagent_item_id, before_sequence, tag, result);
                self.sync_scroller(&change, cx);
                self.send(reads);
            }
        }
        cx.notify();
    }

    fn sync_scroller(&mut self, change: &Change, cx: &mut Context<Self>) {
        let len = self.state.detail_rows().rows().len();
        let active = self.state.selected_run().is_some_and(|r| r.is_active());
        self.scroller.update(cx, |s, cx| {
            if change.reset {
                s.reset(len, cx);
                if active {
                    s.scroll_to_end(cx);
                }
            } else if change.prepended > 0 {
                s.prepend(change.prepended, cx);
            }
        });
    }

    fn send(&self, reads: Vec<SubagentsRead>) {
        let Some(host) = &self.host else { return };
        for read in reads {
            let cmd = match read {
                SubagentsRead::List { session_id, tag } => SubagentsCommand::List { session_id, tag },
                SubagentsRead::Rows { session_id, subagent_item_id, before_sequence, tag } => {
                    SubagentsCommand::Rows { session_id, subagent_item_id, before_sequence, tag }
                }
            };
            host.send(Command::Subagents(cmd));
        }
    }
}
