//! The window's saved layout: a GPUI model that reads the stored layout when the link is Connected, hands it out once for the
//! frame to restore, and writes the grid back, debounced and coalesced (FUG-436). The rules are in `layout_sync.rs`, the
//! document in `layout_doc.rs`; this file sends the commands, keeps the debounce timer and folds the answers in.
//!
//! The window id names this window's record on the host. The host requires a UUID; each main window passes the id it holds from
//! `WINDOW_IDS` (the first is `MAIN_WINDOW_ID`, a fixed UUID no other client uses).

use std::time::Duration;

use fugue_hostlink::{Command, Handle, LayoutCommand, LayoutUpdate, LAYOUT_CONFLICT, LAYOUT_TOO_LARGE};
use gpui::{Context, Task};

use crate::grid_model::GridSnapshot;
use crate::layout_doc::{self, Decoded, Restored};
use crate::layout_sync::{Failure, LayoutSync, Loaded, Send};
use crate::GridModel;

/// The record of the one main window: a fixed UUID. The Electron client keys its records by a UUID it makes per window and
/// claims them with a browser lock, so it has no fixed id this one could share.
pub const MAIN_WINDOW_ID: &str = "f0a6e2c4-5b1d-4c7e-8a39-1d2b6c9e4f70";

/// The fixed pool of window ids (FUG-430): slot 0 is the main window, slots 1 to 7 are the other windows a user may open. A
/// window takes the lowest id no open window holds, so its record (and layout) comes back when it is opened again.
pub const WINDOW_IDS: [&str; 8] = [
    MAIN_WINDOW_ID,
    "35400bd5-e4c8-4343-8656-eac787aef76d",
    "22ccc58a-272a-41d0-b626-9aab9e0cda99",
    "19639594-e795-451c-9d72-492942acdc31",
    "0e62398b-8a05-4567-bd9e-438d8028fb52",
    "e98fb065-072c-47b2-b8d1-79bd93652ef7",
    "2db1f549-db63-401a-b9ef-200ad1041a47",
    "ab0571e9-f24c-46d0-b777-47471e871c6f",
];

/// How long the layout must stay unchanged before it is written.
const DEBOUNCE: Duration = Duration::from_millis(750);
/// How long after a first read that failed for a reason that may pass the read is asked once more.
const READ_RETRY: Duration = Duration::from_secs(5);
/// How long after a write that failed for a reason that may pass it is sent again (once, until the next change or connection).
const WRITE_RETRY: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutEvent {
    /// The first read landed and a layout waits to be restored (`take_restore`).
    RestoreReady,
}

/// What a failed call's code means: the host's refusals of the document are permanent, a conflict is a moved revision, and
/// anything else (the link down, a timeout, an unknown failure) may pass. What is retried, and when, is `layout_sync`'s rule.
fn classify(code: &str) -> Failure {
    match code {
        LAYOUT_CONFLICT => Failure::Conflict,
        LAYOUT_TOO_LARGE
        | "appstate.invalid_document"
        | "appstate.too_large"
        | "appstate.too_many_windows"
        | "invalid_argument"
        | "permission_denied"
        | "unimplemented" => Failure::Permanent,
        _ => Failure::Transient,
    }
}

pub struct LayoutStore {
    window_id: String,
    /// Names this store in its commands; answers for another token (a closed window's store with the same id) are ignored.
    owner: u64,
    /// `None` in demo mode and when the link thread did not start: nothing is read or written.
    host: Option<Handle>,
    /// A test has the store wait for a stored layout with no link behind it.
    #[cfg(any(test, feature = "test-support"))]
    awaited: bool,
    sync: LayoutSync,
    /// The grid last reported, so a Settings pane change can be saved without the frame.
    grid: Option<GridSnapshot>,
    settings_pane: Option<String>,
    /// The pane the stored document named, as the host holds it (for the baseline after a restore).
    stored_pane: Option<String>,
    /// Set when the user chose a pane before the stored one was read: theirs stays.
    pane_chosen: bool,
    sidebar_width: Option<f32>,
    /// The width the stored document named, for the baseline after a restore, as `stored_pane`.
    stored_width: Option<f32>,
    /// Set when the user resized the sidebar before the stored width was read: theirs stays.
    width_chosen: bool,
    debounce: Option<Task<()>>,
    read_retry: Option<Task<()>>,
    write_retry: Option<Task<()>>,
}

impl gpui::EventEmitter<LayoutEvent> for LayoutStore {}

impl LayoutStore {
    pub fn new(window_id: &str, host: Option<Handle>) -> Self {
        Self {
            window_id: window_id.to_owned(),
            owner: crate::requester::next_token(),
            host,
            #[cfg(any(test, feature = "test-support"))]
            awaited: false,
            sync: LayoutSync::new(),
            grid: None,
            settings_pane: None,
            stored_pane: None,
            pane_chosen: false,
            sidebar_width: None,
            stored_width: None,
            width_chosen: false,
            debounce: None,
            read_retry: None,
            write_retry: None,
        }
    }

    /// The token this store's commands carry.
    pub fn owner(&self) -> u64 {
        self.owner
    }

    /// The id of the record this store reads and writes.
    pub fn window_id(&self) -> &str {
        &self.window_id
    }

    pub fn settings_pane(&self) -> Option<&str> {
        self.settings_pane.as_deref()
    }

    /// The Database workspace of the grid last handed to `changed`, which is what gets written.
    #[cfg(any(test, feature = "test-support"))]
    pub fn saved_database_workspace(&self) -> Option<&str> {
        self.grid.as_ref()?.database_workspace.as_deref()
    }

    /// True once there is no restore still to come: taken, refused, given up, nothing stored, or no host. Until then a
    /// change of the grid gives the restore up, so nothing but the user should change it.
    pub fn restore_settled(&self) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        if self.awaited {
            return self.sync.restore_settled();
        }
        self.host.is_none() || self.sync.restore_settled()
    }

    /// The store of a window whose stored layout the host has not answered yet, for the tests of the app.
    #[cfg(any(test, feature = "test-support"))]
    pub fn await_stored(&mut self, cx: &mut Context<Self>) {
        (self.awaited, self.sync) = (true, LayoutSync::new());
        self.sync.connected();
        cx.notify();
    }

    /// The host's answer to that read: nothing is stored.
    #[cfg(any(test, feature = "test-support"))]
    pub fn report_nothing_stored(&mut self, cx: &mut Context<Self>) {
        let nothing = Loaded { revision: 0, document: Vec::new(), higher_schema: false };
        let generation = self.sync.generation();
        self.sync.loaded(generation, Ok(nothing));
        cx.notify();
    }

    /// True while a read stored layout waits for `take_restore`.
    pub fn restore_ready(&self) -> bool {
        self.sync.restore_ready()
    }

    /// The link is Connected, for the first time or again.
    pub fn connected(&mut self, cx: &mut Context<Self>) {
        self.write_retry = None;
        let next = self.sync.connected();
        self.send(next, cx);
    }

    /// The user changed the grid (a gesture), so a restore that has not happened is given up. Call before `changed`.
    pub fn touch(&mut self) {
        self.sync.touch();
    }

    /// The grid is `grid` now, by whatever cause. Saved after the debounce when it differs from what the host holds.
    pub fn changed(&mut self, grid: &GridModel, cx: &mut Context<Self>) {
        let snapshot = grid.snapshot();
        if self.grid.as_ref() == Some(&snapshot) {
            return;
        }
        self.grid = Some(snapshot);
        self.encode_and_wait(cx);
    }

    /// The user chose the Settings pane with this key; saved with the layout.
    pub fn set_settings_pane(&mut self, key: &str, cx: &mut Context<Self>) {
        self.pane_chosen = true;
        if self.settings_pane.as_deref() == Some(key) {
            return;
        }
        self.settings_pane = Some(key.to_owned());
        // After a refused restore the stored layout stays as it is until the grid itself changes; the pane is written with it then.
        if !self.sync.is_unwritten() {
            self.encode_and_wait(cx);
        }
    }

    /// The user gave the sidebar this width; saved with the layout.
    pub fn set_sidebar_width(&mut self, width: f32, cx: &mut Context<Self>) {
        self.width_chosen = true;
        if self.sidebar_width == Some(width) {
            return;
        }
        self.sidebar_width = Some(width);
        // As for the pane: a layout whose restore was refused is left alone until the grid changes.
        if !self.sync.is_unwritten() {
            self.encode_and_wait(cx);
        }
    }

    fn encode_and_wait(&mut self, cx: &mut Context<Self>) {
        let Some(snapshot) = &self.grid else { return };
        let Some(document) = layout_doc::encode_snapshot(snapshot, self.settings_pane.as_deref(), self.sidebar_width) else { return };
        if self.sync.changed(document) {
            self.arm_debounce(cx);
        }
    }

    /// (Re)starts the wait before the waiting document is written. A newer change replaces a delayed retry.
    fn arm_debounce(&mut self, cx: &mut Context<Self>) {
        self.write_retry = None;
        self.debounce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DEBOUNCE).await;
            this.update(cx, |store, cx| {
                store.debounce = None;
                let next = store.sync.take_write();
                store.send(next, cx);
            })
            .ok();
        }));
    }

    /// Takes in `grid` and sends a waiting write now, for the app quitting or the window closing: what changed with no
    /// gesture to save it, such as a scroll, goes too. Best effort: it does not wait for the answer, and a quit may
    /// exit before the link thread has written it.
    pub fn flush(&mut self, grid: &GridModel, cx: &mut Context<Self>) {
        self.changed(grid, cx);
        self.debounce = None;
        let next = self.sync.take_write();
        self.send(next, cx);
    }

    /// The stored layout to restore, once; `None` when there is nothing usable (the default stands). The pane the user already
    /// chose is not replaced by the stored one. Call `restored` afterwards either way.
    pub fn take_restore(&mut self) -> Option<Restored> {
        let bytes = self.sync.take_restore()?;
        match layout_doc::decode(&bytes) {
            Decoded::Restored(mut restored) => {
                self.stored_pane = restored.settings_pane.clone();
                if self.pane_chosen {
                    restored.settings_pane = None;
                } else {
                    self.settings_pane = restored.settings_pane.clone();
                }
                self.stored_width = restored.sidebar_width;
                if self.width_chosen {
                    restored.sidebar_width = None;
                } else {
                    self.sidebar_width = restored.sidebar_width;
                }
                Some(*restored)
            }
            Decoded::Default | Decoded::HigherSchema => None,
        }
    }

    /// The restore was refused: `grid` stands instead of the stored layout, and that layout stays on the host. Nothing is written
    /// until the user changes the grid to something other than `grid` (a Settings pane choice alone writes nothing).
    pub fn declined(&mut self, grid: &GridModel) {
        let snapshot = grid.snapshot();
        let document = layout_doc::encode_snapshot(&snapshot, self.settings_pane.as_deref(), self.sidebar_width);
        self.grid = Some(snapshot);
        self.sync.leave_unwritten(document);
    }

    /// The restore is over. `applied` is true when the grid is the stored layout: what the host holds then equals it (with the
    /// pane the document named), so it is not written back; a pane the user chose before the restore, or a grid that is not the
    /// stored layout (nothing usable was stored), differs and is saved through the usual debounce.
    pub fn restored(&mut self, grid: &GridModel, applied: bool, cx: &mut Context<Self>) {
        self.grid = Some(grid.snapshot());
        if applied {
            let held = layout_doc::encode_snapshot(&grid.snapshot(), self.stored_pane.as_deref(), self.stored_width);
            self.sync.baseline(held);
        }
        self.encode_and_wait(cx);
        // A document that waited while the restore was open has its debounce long over: start one, or it would wait for a gesture.
        if self.sync.has_wanted() && self.debounce.is_none() {
            self.arm_debounce(cx);
        }
    }

    pub fn apply(&mut self, update: LayoutUpdate, cx: &mut Context<Self>) {
        match update {
            LayoutUpdate::Loaded { generation, window_id, result, owner } if owner == self.owner && window_id == self.window_id => {
                let result = result
                    .map(|saved| Loaded {
                        higher_schema: matches!(layout_doc::decode(&saved.document), Decoded::HigherSchema),
                        revision: saved.revision,
                        document: saved.document,
                    })
                    .map_err(|failure| {
                        let class = classify(&failure.code);
                        if class == Failure::Permanent {
                            eprintln!(
                                "layout read refused ({}): the layout is neither restored nor saved until the link reconnects",
                                failure.code
                            );
                        } else {
                            eprintln!("layout read failed: {}", failure.code);
                        }
                        class
                    });
                let next = self.sync.loaded(generation, result);
                if self.sync.restore_ready() {
                    cx.emit(LayoutEvent::RestoreReady);
                }
                self.send(next, cx);
            }
            LayoutUpdate::Saved { window_id, result, owner } if owner == self.owner && window_id == self.window_id => {
                let result = result.map_err(|failure| {
                    // No message to the user: a transient failure is sent again on the next connection or change.
                    if failure.code == "appstate.too_many_windows" {
                        eprintln!("layout save refused: the host already holds 16 saved windows (stale records)");
                    } else {
                        eprintln!("layout save failed: {}", failure.code);
                    }
                    classify(&failure.code)
                });
                let next = self.sync.saved(result);
                self.send(next, cx);
            }
            LayoutUpdate::Loaded { .. } | LayoutUpdate::Saved { .. } => {}
        }
        cx.notify();
    }

    /// Sends `next`. A command that cannot leave the app is answered as a failed one, so the line is not left waiting.
    fn send(&mut self, next: Option<Send>, cx: &mut Context<Self>) {
        let window_id = self.window_id.clone();
        let command = match next {
            None => return,
            Some(Send::Load { generation }) => LayoutCommand::Load { window_id, generation, owner: self.owner },
            Some(Send::LoadLater) => {
                self.read_retry = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(READ_RETRY).await;
                    this.update(cx, |store, cx| {
                        store.read_retry = None;
                        let next = store.sync.retry_read();
                        store.send(next, cx);
                    })
                    .ok();
                }));
                return;
            }
            Some(Send::PutLater) => {
                self.write_retry = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(WRITE_RETRY).await;
                    this.update(cx, |store, cx| {
                        store.write_retry = None;
                        let next = store.sync.take_write();
                        store.send(next, cx);
                    })
                    .ok();
                }));
                return;
            }
            Some(Send::Put { expected_revision, document }) => LayoutCommand::Put {
                command_id: uuid::Uuid::new_v4().to_string(),
                window_id,
                expected_revision,
                document,
                owner: self.owner,
            },
        };
        if !self.host.as_ref().is_some_and(|host| host.send(Command::Layout(command))) {
            // Not sent again at once: the next change or reconnect does it.
            self.sync.send_failed();
        }
    }
}

#[cfg(test)]
#[path = "layout_tests.rs"]
mod tests;
