//! GPUI entity wrapper around `SubagentsState` (FUG-555): sends reads over the hostlink handle,
//! keeps the detail view's `MessageScrollerState` in sync, and forwards `StopSessionTask`.

use fugue_hostlink::{Command, Handle, SubagentList, SubagentRowsPage, SubagentsCommand, SubagentsUpdate, Write};
use gpui::prelude::*;
use gpui::{px, Context, Entity, WeakEntity};
use gpui_component::message_scroller::MessageScrollerState;

use crate::hold::{scroll_to, view_of, AppMove, Hold};
use crate::row_motion::Top;
use crate::rows_model::Change;
use crate::subagents_model::{SubagentsRead, SubagentsState};
use crate::task_controls::TaskControls;

const ESTIMATED_ROW: f32 = 72.0;

pub struct SubagentsStore {
    host: Option<Handle>,
    state: SubagentsState,
    scroller: Entity<MessageScrollerState>,
    /// The place a press at the end of the list keeps (FUG-644).
    hold: Hold,
    /// The slot stores that follow a run of this session (FUG-712); only the pane's own store has any.
    followers: Vec<WeakEntity<SubagentsStore>>,
    /// The pane's store a slot store takes the list from; `None` for that store itself.
    source: Option<WeakEntity<SubagentsStore>>,
    /// The workspace and root its local images are read in.
    scope: (String, String),
    /// What was sent, for a test to count.
    #[cfg(any(test, feature = "test-support"))]
    sent: Vec<SubagentsRead>,
}

impl SubagentsStore {
    pub fn live(host: Handle, session_id: String, cx: &mut Context<Self>) -> Self {
        let mut state = SubagentsState::default();
        let reads = state.select_session(Some(session_id));
        let mut this = Self::of(Some(host), state, cx);
        this.send(reads);
        this
    }

    pub fn demo(session_id: String, cx: &mut Context<Self>) -> Self {
        let mut state = SubagentsState::default();
        state.seed(&session_id, crate::demo_subagents::list(), false, TaskControls::default());
        Self::of(None, state, cx)
    }

    fn of(host: Option<Handle>, state: SubagentsState, cx: &mut Context<Self>) -> Self {
        let scroller = cx.new(|cx| MessageScrollerState::new(0, cx).with_uniform_item_height(px(ESTIMATED_ROW)));
        cx.observe(&scroller, |_, _, cx| cx.notify()).detach();
        crate::zoomed::remeasure_on_zoom(&scroller, cx);
        Self {
            host,
            state,
            scroller,
            hold: Hold::default(),
            followers: Vec::new(),
            source: None,
            scope: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            sent: Vec::new(),
        }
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
        self.hand_on_list(cx);
        cx.notify();
    }

    pub fn seed_detail(&mut self, run_id: &str, page: SubagentRowsPage, cx: &mut Context<Self>) {
        let change = self.state.seed_detail(run_id, page);
        self.sync_scroller(&change, None, cx);
        cx.notify();
    }

    pub fn on_transcript_event(&mut self, cx: &mut Context<Self>) {
        let reads = self.state.on_transcript_event();
        if !reads.is_empty() {
            self.send(reads);
            cx.notify();
        }
        self.each_follower(cx, Self::on_transcript_event);
    }

    pub fn retry_list(&mut self, cx: &mut Context<Self>) {
        // The list is the session's: a slot's store asks the one that reads it.
        if let Some(source) = &self.source {
            source.update(cx, Self::retry_list).ok();
            return;
        }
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
        self.each_follower(cx, |store, cx| store.set_task_controls(config.clone(), cx));
        if self.state.set_task_controls(config) {
            cx.notify();
        }
    }

    pub fn on_task_control_written(&mut self, op: Write, cx: &mut Context<Self>) {
        if self.state.on_task_control_written(op) {
            cx.notify();
        }
        self.each_follower(cx, |store, cx| store.on_task_control_written(op, cx));
    }

    pub fn set_vault_locked(&mut self, locked: bool, cx: &mut Context<Self>) {
        let reads = self.state.set_vault_locked(locked);
        if locked {
            self.scroller.update(cx, |s, cx| s.reset(0, cx));
        }
        self.send(reads);
        self.each_follower(cx, |store, cx| store.set_vault_locked(locked, cx));
        self.hand_on_list(cx);
        cx.notify();
    }

    pub fn toggle_open(&mut self, key: &str, default: bool, ix: usize, cx: &mut Context<Self>) {
        self.state.detail_rows_mut().keep_open_at(ix);
        let opened = !self.state.detail_rows().is_open(key, default);
        let mut reads = self.state.detail_rows_mut().toggle(key, default);
        if let Some(item_id) = key.strip_prefix("tool:").filter(|id| self.state.detail_rows().tool_is_open(id)) {
            reads.extend(self.state.detail_rows_mut().request_detail(item_id, false));
        }
        self.ask(reads);
        self.hold.toggled(ix, opened, &self.scroller, cx);
        cx.notify();
    }

    /// As `Transcript::hold_view`, for this list.
    pub fn hold_view(&mut self, cx: &mut Context<Self>) {
        self.state.detail_rows_mut().keep_open();
        self.hold.press_on(&self.scroller, cx);
    }

    /// As `Transcript::app_moves`, for this list.
    pub fn app_moves(&mut self, step: AppMove, cx: &mut Context<Self>) {
        if step == AppMove::End {
            self.hold.release();
            self.scroller.update(cx, |s, cx| s.scroll_to_end(cx));
        }
        self.hold.app_moves(step, &self.scroller, cx);
    }

    /// As `Transcript::keep_view`, for this list.
    pub fn keep_view(&mut self, cx: &mut Context<Self>) {
        self.hold.pin(&self.scroller, cx);
    }

    /// The row at the top of a view that does not follow the tail, by its key: a running run's rows are read again as
    /// a whole, so its index says nothing after the answer.
    fn reading(&mut self, cx: &mut Context<Self>) -> Option<(String, f32)> {
        self.hold.pin(&self.scroller, cx);
        let view = view_of(self.scroller.read(cx));
        let row = self.state.detail_rows().rows().get(view.top.item_ix).filter(|_| !view.following_tail)?;
        Some((row.key.clone(), view.top.offset))
    }

    pub fn apply(&mut self, update: SubagentsUpdate, cx: &mut Context<Self>) {
        match update {
            SubagentsUpdate::List { session_id, tag, result } => {
                let reads = self.state.on_list(&session_id, tag, result);
                self.send(reads);
                self.hand_on_list(cx);
            }
            SubagentsUpdate::Rows { session_id, subagent_item_id, before_sequence, tag, result } => {
                // A slot's read is answered to the session: it goes to the store that waits for that tag, and no other.
                if let Some(follower) = self.follower_that(cx, |store| store.state.expects(tag)) {
                    let update = SubagentsUpdate::Rows { session_id, subagent_item_id, before_sequence, tag, result };
                    follower.update(cx, |store, cx| store.apply(update, cx));
                    return;
                }
                let reading = self.reading(cx);
                let (change, reads) = self.state.on_rows(&session_id, &subagent_item_id, before_sequence, tag, result);
                self.sync_scroller(&change, reading, cx);
                self.send(reads);
            }
        }
        cx.notify();
    }

    fn sync_scroller(&mut self, change: &Change, reading: Option<(String, f32)>, cx: &mut Context<Self>) {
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
        let Some((key, offset)) = reading else { return };
        let Some(item_ix) = self.state.detail_rows().rows().iter().position(|row| row.key == key) else { return };
        if change.reset {
            scroll_to(Top { item_ix, offset }, &self.scroller, cx);
        }
        if self.hold.is_held() {
            self.hold.moved(&self.scroller, cx);
        }
    }

    fn send(&mut self, reads: Vec<SubagentsRead>) {
        #[cfg(any(test, feature = "test-support"))]
        self.sent.extend(reads.iter().cloned());
        let Some(host) = &self.host else { return };
        for read in reads {
            let cmd = match read {
                SubagentsRead::List { session_id, tag } => Command::Subagents(SubagentsCommand::List { session_id, tag }),
                SubagentsRead::Rows { session_id, subagent_item_id, before_sequence, tag } => {
                    Command::Subagents(SubagentsCommand::Rows { session_id, subagent_item_id, before_sequence, tag })
                }
                SubagentsRead::Row { session_id, read } => Command::Rows(crate::live::command(session_id, read)),
            };
            host.send(cmd);
        }
    }
}

#[path = "subagents_followers.rs"]
mod followers;

#[path = "subagents_row_actions.rs"]
mod row_actions;

#[cfg(test)]
mod tests {
    use fugue_hostlink::pb::transcript::{TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec};
    use fugue_hostlink::{ItemDetail, RowsUpdate};
    use gpui::TestAppContext;

    use super::*;
    use crate::detail_model::DetailState;

    fn page(keys: std::ops::Range<usize>) -> SubagentRowsPage {
        let rows = keys.map(|n| TranscriptRowRecord { key: format!("k{n}"), r#type: "work".into(), ..Default::default() }).collect();
        SubagentRowsPage { rows, ..Default::default() }
    }

    fn answer(store: &mut SubagentsStore, keys: std::ops::Range<usize>, cx: &mut Context<SubagentsStore>) {
        let reads = store.state.refresh_detail();
        let Some(SubagentsRead::Rows { session_id, subagent_item_id, before_sequence, tag }) = reads.into_iter().next() else {
            panic!("no read of the run's rows");
        };
        let result = Ok(Box::new(page(keys)));
        store.apply(SubagentsUpdate::Rows { session_id, subagent_item_id, before_sequence, tag, result }, cx);
    }

    #[gpui::test]
    fn a_running_runs_new_rows_leave_a_reader_who_is_not_at_the_end_on_their_row(cx: &mut TestAppContext) {
        let store = cx.new(|cx| SubagentsStore::demo("s1".into(), cx));
        store.update(cx, |store, cx| {
            store.seed_detail("demo-sub-1", page(0..10), cx);
            assert!(store.state.selected_run().is_some_and(|run| run.is_active()));
            answer(store, 0..12, cx);
            assert!(store.scroller.read(cx).is_following_tail());
            scroll_to(Top { item_ix: 6, offset: 14.0 }, &store.scroller, cx);
            // The answer starts two rows later: the row being read is the fourth now.
            answer(store, 2..14, cx);
            let view = view_of(store.scroller.read(cx));
            assert_eq!(view, crate::row_motion::View { top: Top { item_ix: 4, offset: 14.0 }, following_tail: false });
            // The row being read is gone: the end is the only place left.
            answer(store, 8..20, cx);
            assert!(store.scroller.read(cx).is_following_tail());
        });
    }

    #[gpui::test]
    fn an_opened_tool_line_of_a_run_asks_for_its_detail(cx: &mut TestAppContext) {
        let store = cx.new(|cx| SubagentsStore::demo("s1".into(), cx));
        store.update(cx, |store, cx| {
            let spec = TranscriptRowSpec { opens: true, ..Default::default() };
            let item = TranscriptRowItem { item_id: "t1".into(), sequence: 1, revision: 1, spec: Some(spec), ..Default::default() };
            let row = TranscriptRowRecord { key: "k1".into(), item_id: "t1".into(), r#type: "tool".into(), ..Default::default() };
            store.seed_detail("demo-sub-1", SubagentRowsPage { rows: vec![row], items: vec![item], ..Default::default() }, cx);
            store.toggle_open("tool:t1", false, 0, cx);
            // The answer to the read the press sent reaches the run's rows, and is taken once.
            let answer = || {
                let detail = ItemDetail {
                    item_id: "t1".into(),
                    revision: 1,
                    content_locked: false,
                    locked_note: String::new(),
                    title: "output".into(),
                    reason: String::new(),
                    labels: Default::default(),
                    cut: None,
                    input: None,
                    body: None,
                };
                let result = Ok(Box::new(detail));
                RowsUpdate::Detail { session_id: "s1".into(), item_id: "t1".into(), full: false, result }
            };
            assert!(store.claim_rows(answer(), cx).is_none());
            assert!(matches!(store.state.detail_rows().detail("t1"), Some(DetailState::Loaded(_))));
            assert!(store.claim_rows(answer(), cx).is_some());
        });
    }

    #[gpui::test]
    fn a_view_taken_back_to_its_end_is_held_no_more(cx: &mut TestAppContext) {
        let store = gpui::AppContext::new(cx, |cx| SubagentsStore::demo("s".into(), cx));
        store.update(cx, |s, cx| {
            s.hold.keep(crate::row_motion::Top { item_ix: 0, offset: 0.0 });
            s.app_moves(AppMove::End, cx);
            assert!(!s.hold.is_held());
        });
    }
}
