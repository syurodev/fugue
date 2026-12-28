//! The transcript of a real host session (FUG-409): the rows the host projects, kept by `rows_model.rs`, and the glue
//! that sends its reads to the link and keeps the scroller in step with what each answer changed.

use fugue_hostlink::{Command, Handle, Live, RowsCommand, RowsUpdate};
use gpui::{Context, Task};

use crate::hold::view_of;
use crate::row_motion::Target as AnchorTarget;
use crate::rows_model::{Change, Phase, Read, RowsState, Step};
use crate::transcript::Transcript;

#[path = "live_wait.rs"]
mod wait;

/// A view whose first row is this close to the top starts the next older page.
pub const NEAR_TOP_ROWS: usize = 3;

/// More touched rows than this are measured again as a whole list instead of one by one.
const REMEASURE_ALL: usize = 24;

pub struct LiveState {
    pub(crate) handle: Handle,
    pub(crate) rows: RowsState,
    /// The pause before the first read is made again; dropped with the view, which cancels it.
    pause: Option<Task<()>>,
}

impl LiveState {
    pub(crate) fn new(handle: Handle, rows: RowsState) -> Self {
        Self { handle, rows, pause: None }
    }

    /// What replaces the list while there is nothing to list.
    pub fn message(&self) -> Option<&'static str> {
        let empty = self.rows.rows().is_empty();
        match self.rows.phase() {
            Phase::NoSession => Some("Select a session to read its transcript."),
            Phase::Loading if empty => Some("Loading the transcript..."),
            Phase::Failed if empty => Some("The transcript could not be read."),
            Phase::Ready if empty => Some("Nothing in this session yet."),
            Phase::Loading | Phase::Ready | Phase::Failed => None,
        }
    }

    fn send(&self, reads: Vec<Read>) {
        let Some(session_id) = self.rows.session().map(str::to_owned) else { return };
        for read in reads {
            self.handle.send(Command::Rows(command(session_id.clone(), read)));
        }
    }
}

/// The link's command for one read of a session's rows.
pub(crate) fn command(session_id: String, read: Read) -> RowsCommand {
    match read {
        Read::Rows { tag, request } => RowsCommand::Read { session_id, tag, request },
        Read::Item { item_id } => RowsCommand::Item { session_id, item_id },
        Read::Detail { item_id, full } => RowsCommand::Detail { session_id, item_id, full },
        Read::LocalImage { workspace_id, root_name, path } => RowsCommand::LocalImage { session_id, workspace_id, root_name, path },
        Read::RemoteImage { src } => RowsCommand::RemoteImage { session_id, src },
        Read::Attachment { item_id, index, read } => RowsCommand::Attachment { session_id, item_id, index, read },
    }
}

impl Transcript {
    pub fn live(handle: Handle, cx: &mut Context<Self>) -> Self {
        // A pane that closes takes the textures of its pictures with it.
        cx.on_release(Self::drop_pictures).detach();
        Self::build(Vec::new(), crate::generator::Generator::new(), Some(LiveState::new(handle, RowsState::default())), cx)
    }

    /// Applies a first window made here, as if the host had answered the read of the newest rows (the demo).
    pub(crate) fn seed(&mut self, session_id: &str, window: fugue_hostlink::RowsWindow, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else { return };
        let first = live.rows.select(Some(session_id.to_owned()));
        let tag = first.reads.iter().find_map(|read| if let Read::Rows { tag, .. } = read { Some(*tag) } else { None });
        let Some(tag) = tag else { return };
        let step = live.rows.on_window(session_id, tag, Ok(Box::new(window)));
        self.finish(step, cx);
    }

    /// The rows the host projected, for the view.
    pub fn rows(&self) -> Option<&RowsState> {
        self.live.as_ref().map(|live| &live.rows)
    }

    /// Shows another session (or none): the list empties and the host is asked for its newest rows. The link follows
    /// the session's topics because the store told it so with `Command::Follow`, not because of this call.
    pub fn select(&mut self, session_id: Option<String>, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut().filter(|live| live.rows.session() != session_id.as_deref()) else { return };
        live.pause = None;
        let step = live.rows.select(session_id);
        self.actions.clear();
        self.finish(step, cx);
    }

    /// The view's first row changed (or the list did): message text is read around it, and the next older window when
    /// it is near the top. An answer redraws the view when it arrives; here it is redrawn only when room was made for a
    /// picture that was held back, so that its row asks for it.
    pub fn viewport(&mut self, top: usize, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else { return };
        let reads = live.rows.viewport(top, NEAR_TOP_ROWS);
        let freed = live.rows.pictures_freed();
        live.send(reads);
        if freed {
            cx.notify();
        }
    }

    /// Reads the older page now, wherever the view is (the scripted demo).
    pub(crate) fn request_older(&mut self) {
        let Some(live) = self.live.as_mut() else { return };
        let reads = live.rows.request_older();
        live.send(reads);
    }

    /// "Show more" on a message the host cut: its whole text is read, and the row is measured again when it arrives.
    pub fn show_more(&mut self, item_id: &str, cx: &mut Context<Self>) {
        self.hold_view(cx);
        let Some(live) = self.live.as_mut() else { return };
        let reads = live.rows.show_more(item_id);
        live.send(reads);
    }

    /// Asks the host for the whole `TranscriptItemDetail` of an opened row (FUG-553).
    pub fn request_full_detail(&mut self, item_id: &str, cx: &mut Context<Self>) {
        self.hold_view(cx);
        let Some(live) = self.live.as_mut() else { return };
        let reads = live.rows.request_detail(item_id, true);
        live.send(reads);
    }

    /// Flips wrap mode for a detail block.
    pub fn toggle_detail_wrap(&mut self, item_id: &str, ix: usize, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else { return };
        live.rows.keep_open_at(ix);
        live.rows.detail_cache_mut().toggle_wrap(item_id);
        self.toggled(ix, true, cx);
    }

    /// Flips Table vs Raw mode for a table detail body.
    pub fn toggle_detail_table_raw(&mut self, item_id: &str, ix: usize, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else { return };
        live.rows.keep_open_at(ix);
        live.rows.detail_cache_mut().toggle_table_raw(item_id);
        self.toggled(ix, true, cx);
    }

    /// Flips MCP error details/raw disclosure.
    pub fn toggle_detail_mcp_details(&mut self, item_id: &str, ix: usize, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else { return };
        live.rows.keep_open_at(ix);
        live.rows.detail_cache_mut().toggle_mcp_details(item_id);
        self.toggled(ix, true, cx);
    }

    /// Sets the workspace/root scope for local image reads (FUG-554).
    pub fn set_image_scope(&mut self, workspace_id: String, root_name: String) {
        if let Some(live) = self.live.as_mut() {
            live.rows.set_image_scope(workspace_id, root_name);
        }
    }

    /// Auto-loads a local workspace image if not already cached or in flight.
    pub fn request_local_image(&mut self, item_id: &str, path: &str) {
        let Some(live) = self.live.as_mut() else { return };
        let reads = live.rows.request_local_image(item_id, path);
        live.send(reads);
    }

    /// Loads a remote allowed image. Must be called ONLY from an explicit user click (FUG-549).
    pub fn request_remote_image(&mut self, item_id: &str, src: &str, cx: &mut Context<Self>) {
        self.hold_view(cx);
        let Some(live) = self.live.as_mut() else { return };
        let reads = live.rows.request_remote_image(item_id, src);
        live.send(reads);
        cx.notify();
    }

    /// Clears all cached images (used when the vault locks).
    pub fn clear_images(&mut self, cx: &mut Context<Self>) {
        if let Some(live) = self.live.as_mut() {
            live.rows.clear_images();
            live.rows.clear_task_controls_inflight();
            live.rows.clear_send_now_inflight();
            self.release_pictures(cx);
            cx.notify();
        }
    }

    /// Updates task control capability and button wording from `ComposerSession` (FUG-556).
    pub fn set_task_controls(&mut self, config: crate::task_controls::TaskControls, cx: &mut Context<Self>) {
        if let Some(live) = self.live.as_mut() {
            if live.rows.set_task_controls(config) {
                cx.notify();
            }
        }
    }

    /// Sends a `BackgroundSessionTask` RPC if allowed by vault lock, capability, row flag, and dedup.
    pub fn background_task(&mut self, item_id: &str, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else { return };
        if let Some(cmd) = live.rows.request_background_task(item_id, uuid::Uuid::new_v4().to_string()) {
            live.handle.send(Command::Composer(cmd));
            cx.notify();
        }
    }

    /// Sends a `StopSessionTask` RPC if allowed by vault lock, capability, row flag, `task_id`, and dedup.
    pub fn stop_task(&mut self, task_id: &str, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else { return };
        if let Some(cmd) = live.rows.request_stop_task(task_id, uuid::Uuid::new_v4().to_string()) {
            live.handle.send(Command::Composer(cmd));
            cx.notify();
        }
    }

    /// Sends a session `Interrupt` RPC for a stoppable notice row if allowed by vault lock and dedup.
    pub fn interrupt_session(&mut self, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else { return };
        if let Some(cmd) = live.rows.request_interrupt_session(uuid::Uuid::new_v4().to_string()) {
            live.handle.send(Command::Composer(cmd));
            cx.notify();
        }
    }

    /// Clears the matching in-flight task control marker when `ComposerUpdate::Written` arrives.
    pub fn on_task_control_written(&mut self, op: fugue_hostlink::Write, cx: &mut Context<Self>) {
        if let Some(live) = self.live.as_mut() {
            if live.rows.on_task_control_written(op) {
                cx.notify();
            }
        }
    }

    /// Reads the newest window again after it failed.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else { return };
        let reads = live.rows.retry();
        live.send(reads);
        cx.notify();
    }

    /// True when the answer shows a compaction that finished since the session was first read.
    pub fn apply_rows(&mut self, update: RowsUpdate, cx: &mut Context<Self>) -> bool {
        let Some(live) = self.live.as_mut() else { return false };
        let step = match update {
            RowsUpdate::Window { session_id, tag, result } => live.rows.on_window(&session_id, tag, result),
            RowsUpdate::Item { session_id, item_id, result } => live.rows.on_item(&session_id, &item_id, result),
            RowsUpdate::Detail { session_id, item_id, full, result } => live.rows.on_detail(&session_id, &item_id, full, result),
            RowsUpdate::LocalImage { session_id, workspace_id, root_name, path, result } => {
                live.rows.on_local_image(&session_id, &workspace_id, &root_name, &path, result)
            }
            RowsUpdate::RemoteImage { session_id, src, result } => live.rows.on_remote_image(&session_id, &src, result),
            // Decoded off the UI thread first.
            RowsUpdate::Attachment { session_id, item_id, index, read, result } => {
                self.attachment_answered((session_id, item_id, index, read), result, cx);
                return false;
            }
        };
        let compacted = step.change.compacted;
        self.finish(step, cx);
        compacted
    }

    pub fn apply_live(&mut self, session_id: &str, change: Live, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else { return };
        let step = live.rows.on_live(session_id, change);
        self.finish(step, cx);
    }

    /// Opens or closes a group, fold, thought, or tool row; the row at `ix` changes height.
    pub fn toggle_open(&mut self, key: &str, default: bool, ix: usize, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else { return };
        live.rows.keep_open_at(ix);
        let opened = !live.rows.is_open(key, default);
        let mut reads = live.rows.toggle(key, default);
        if let Some(item_id) = key.strip_prefix("tool:") {
            if live.rows.tool_is_open(item_id) {
                reads.extend(live.rows.request_detail(item_id, false));
            }
        }
        live.send(reads);
        self.toggled(ix, opened, cx);
    }

    /// The vault locked or unlocked: a lock drops the cached images, an unlock reads again what was held back.
    pub(crate) fn set_vault_locked(&mut self, locked: bool, cx: &mut Context<Self>) {
        if locked {
            self.clear_images(cx);
        }
        let Some(live) = self.live.as_mut() else { return };
        if locked {
            live.pause = None;
        }
        let step = live.rows.vault(locked);
        if !step.reads.is_empty() {
            self.finish(step, cx);
        }
    }

    pub(crate) fn finish(&mut self, step: Step, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_ref() else { return };
        live.send(step.reads);
        if let Some(pause) = step.pause {
            self.wait(pause, cx);
        }
        let Some(live) = self.live.as_ref() else { return };
        let (len, ready) = (live.rows.rows().len(), live.rows.phase() == Phase::Ready);
        self.release_pictures(cx);
        self.follow(step.change, len, ready, cx);
        cx.notify();
    }

    /// Keeps the scroller's row count and heights in step with what changed.
    fn follow(&mut self, change: Change, len: usize, ready: bool, cx: &mut Context<Self>) {
        if change.reset {
            self.hold.release();
        }
        let held = self.hold.pin(&self.scroller, cx);
        self.scroller.update(cx, |scroller, cx| {
            if change.reset {
                scroller.reset(len, cx);
                return;
            }
            if change.dropped > 0 {
                scroller.splice(0..change.dropped, 0, cx);
            }
            if change.prepended > 0 {
                scroller.prepend(change.prepended, cx);
            }
            if let Some(s) = change.splice {
                let (changed, removed, inserted) = s.parts();
                // A row put in anew takes a reader inside it to its start, so one that only changed is measured again.
                scroller.remeasure_items(changed, cx);
                if removed.is_empty() && removed.start + inserted >= len {
                    scroller.append(inserted, cx);
                } else {
                    scroller.splice(removed, inserted, cx);
                }
            }
        });
        self.anchor.dropped(change.dropped);
        if held {
            let top = self.hold.moved(&self.scroller, cx);
            self.anchor.parked(top);
            self.message_place_moved(change.dropped, change.prepended, Some(top));
        } else {
            self.message_place_moved(change.dropped, change.prepended, None);
        }
        if let Some(s) = &change.splice {
            self.forget_heights(s.at..s.at + s.inserted, cx);
        }
        self.move_view(&change, ready, cx);
        if change.touched.is_empty() {
            return;
        }
        let Some(live) = self.live.as_ref() else { return };
        let touched = live.rows.rows_naming(&change.touched);
        self.forget_heights(touched.iter().copied(), cx);
        self.scroller.update(cx, |scroller, cx| {
            if touched.len() > REMEASURE_ALL {
                scroller.remeasure(cx);
            }
            for ix in touched.into_iter().take(REMEASURE_ALL) {
                scroller.remeasure_items(ix..ix + 1, cx);
            }
        });
    }

    /// Tells the fade-in which rows are new, and moves the view where `Anchor` says (FUG-559).
    fn move_view(&mut self, change: &Change, ready: bool, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_ref() else { return };
        let rows = live.rows.rows();
        let keys = |range: std::ops::Range<usize>| rows.get(range).unwrap_or_default().iter().map(|row| row.key.as_str());
        if change.reset {
            self.enter.baseline(keys(0..rows.len()));
            self.landing = None;
            self.room = None;
            self.anchor.reset();
        }
        self.enter.quiet(keys(0..change.prepended));
        if let Some(s) = &change.splice {
            self.enter.arrive(keys(s.at..s.at + s.inserted), crate::transcript::now_ms());
        }
        let target = self.anchor.on_rows(rows, ready, view_of(self.scroller.read(cx)));
        match target {
            AnchorTarget::Row(ix) => self.land_on(ix, cx),
            AnchorTarget::Sent(ix) => self.send_to(ix, cx),
            AnchorTarget::End => self.scroller.update(cx, |scroller, cx| scroller.scroll_to_end(cx)),
            AnchorTarget::Stay => {}
        }
    }
}

#[path = "live_attachments.rs"]
mod attachments;

#[cfg(test)]
#[path = "live_tests.rs"]
mod tests;
