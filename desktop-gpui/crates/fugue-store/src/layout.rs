//! The window's saved layout: a GPUI model that reads the stored layout when the link is Connected, hands it out once for the
//! frame to restore, and writes the grid back, debounced and coalesced (FUG-436). The rules are in `layout_sync.rs`, the
//! document in `layout_doc.rs`; this file sends the commands, keeps the debounce timer and folds the answers in.
//!
//! The window id names this window's record on the host. The host requires a UUID; one main window exists today, so the
//! app passes `MAIN_WINDOW_ID`, a fixed UUID no other client uses; a second window (FUG-430) passes its own.

use std::time::Duration;

use fugue_hostlink::{Command, Handle, LayoutCommand, LayoutUpdate, LAYOUT_CONFLICT};
use gpui::{Context, Task};

use crate::grid_model::GridSnapshot;
use crate::layout_doc::{self, Decoded, Restored};
use crate::layout_sync::{LayoutSync, Loaded, Send};
use crate::GridModel;

/// The record of the one main window: a fixed UUID. The Electron client keys its records by a UUID it makes per window and
/// claims them with a browser lock, so it has no fixed id this one could share.
pub const MAIN_WINDOW_ID: &str = "f0a6e2c4-5b1d-4c7e-8a39-1d2b6c9e4f70";

/// How long the layout must stay unchanged before it is written.
const DEBOUNCE: Duration = Duration::from_millis(750);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutEvent {
    /// The first read landed and a layout waits to be restored (`take_restore`).
    RestoreReady,
}

pub struct LayoutStore {
    window_id: String,
    /// `None` in demo mode and when the link thread did not start: nothing is read or written.
    host: Option<Handle>,
    sync: LayoutSync,
    /// The grid last reported, so a Settings pane change can be saved without the frame.
    grid: Option<GridSnapshot>,
    settings_pane: Option<String>,
    /// Set when the user chose a pane before the stored one was read: theirs stays.
    pane_chosen: bool,
    debounce: Option<Task<()>>,
}

impl gpui::EventEmitter<LayoutEvent> for LayoutStore {}

impl LayoutStore {
    pub fn new(window_id: &str, host: Option<Handle>) -> Self {
        Self {
            window_id: window_id.to_owned(),
            host,
            sync: LayoutSync::new(),
            grid: None,
            settings_pane: None,
            pane_chosen: false,
            debounce: None,
        }
    }

    pub fn settings_pane(&self) -> Option<&str> {
        self.settings_pane.as_deref()
    }

    /// True while a read stored layout waits for `take_restore`.
    pub fn restore_ready(&self) -> bool {
        self.sync.restore_ready()
    }

    /// The link is Connected, for the first time or again.
    pub fn connected(&mut self) {
        let next = self.sync.connected();
        self.send(next);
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
        self.encode_and_wait(grid, cx);
    }

    /// The user chose the Settings pane with this key; saved with the layout.
    pub fn set_settings_pane(&mut self, key: &str, cx: &mut Context<Self>) {
        self.pane_chosen = true;
        if self.settings_pane.as_deref() == Some(key) {
            return;
        }
        self.settings_pane = Some(key.to_owned());
        if let Some(grid) = self.grid.clone().and_then(GridModel::restore) {
            self.encode_and_wait(&grid, cx);
        }
    }

    fn encode_and_wait(&mut self, grid: &GridModel, cx: &mut Context<Self>) {
        let Some(document) = layout_doc::encode(grid, self.settings_pane.as_deref()) else { return };
        if self.sync.changed(document) {
            self.debounce = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(DEBOUNCE).await;
                this.update(cx, |store, _| {
                    store.debounce = None;
                    let next = store.sync.take_write();
                    store.send(next);
                })
                .ok();
            }));
        }
    }

    /// The stored layout to restore, once; `None` when there is nothing usable (the default stands). Either way the layout the
    /// grid has afterwards is the baseline, set by `restored`.
    pub fn take_restore(&mut self) -> Option<Restored> {
        let bytes = self.sync.take_restore()?;
        match layout_doc::decode(&bytes) {
            Decoded::Restored(restored) => {
                if !self.pane_chosen && self.settings_pane.is_none() {
                    self.settings_pane = restored.settings_pane.clone();
                }
                Some(restored)
            }
            Decoded::Default | Decoded::HigherSchema => None,
        }
    }

    /// The grid after the restore (or the default after a restore that gave none): what the host holds, so it is not written back.
    pub fn restored(&mut self, grid: &GridModel) {
        self.grid = Some(grid.snapshot());
        self.sync.baseline(layout_doc::encode(grid, self.settings_pane.as_deref()));
    }

    pub fn apply(&mut self, update: LayoutUpdate, cx: &mut Context<Self>) {
        match update {
            LayoutUpdate::Loaded { seq, window_id, result } if window_id == self.window_id => {
                let result = result.map_err(|failure| eprintln!("layout read failed: {}", failure.code)).map(|saved| Loaded {
                    higher_schema: matches!(layout_doc::decode(&saved.document), Decoded::HigherSchema),
                    revision: saved.revision,
                    document: saved.document,
                });
                let next = self.sync.loaded(seq, result);
                if self.sync.restore_ready() {
                    cx.emit(LayoutEvent::RestoreReady);
                }
                self.send(next);
            }
            LayoutUpdate::Saved { window_id, result } if window_id == self.window_id => {
                let result = result.map_err(|failure| {
                    // No message to the user: the next change tries again.
                    eprintln!("layout save failed: {}", failure.code);
                    failure.code == LAYOUT_CONFLICT
                });
                let next = self.sync.saved(result);
                self.send(next);
            }
            LayoutUpdate::Loaded { .. } | LayoutUpdate::Saved { .. } => {}
        }
        cx.notify();
    }

    /// Sends `next`. A command that cannot leave the app is answered as a failed one, so the line is not left waiting.
    fn send(&mut self, next: Option<Send>) {
        let Some(next) = next else { return };
        let window_id = self.window_id.clone();
        let command = match next {
            Send::Load => LayoutCommand::Load { window_id },
            Send::Put { expected_revision, document } => {
                LayoutCommand::Put { command_id: uuid::Uuid::new_v4().to_string(), window_id, expected_revision, document }
            }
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
