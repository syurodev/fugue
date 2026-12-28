//! Files added to the composer (FUG-689). Images and PDFs become chips (`composer_files.rs`); the path of anything
//! else goes into the prompt, at the cursor, as one edit that one undo takes back. An answer that comes when the
//! composer no longer shows the draft it was meant for adds nothing there, and the window says so.

use gpui::{App, Context, Entity, EntityInputHandler as _, Window};
use gpui_component::notification::Notification;
use gpui_component::WindowExt as _;

use fugue_store::{spaced_paths, Added, ComposerStore, Picked};

use crate::composer::Composer;

impl Composer {
    /// Files dropped or pasted on this composer: the keyboard goes to the box.
    pub(crate) fn add_files(&mut self, picked: Vec<Picked>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.shown.clone() else { return };
        let field = self.input_focus(cx);
        window.focus(&field, cx);
        self.add_to(key, picked, window, cx);
    }

    /// The "+" menu's file dialog. The choice goes to the draft it was opened for.
    pub(crate) fn pick_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let chosen = store.update(cx, |store, cx| store.pick_files(cx));
        cx.spawn_in(window, async move |this, cx| {
            let Some((key, paths)) = chosen.await else { return };
            let count = paths.len();
            let picked = paths.into_iter().map(Picked::Path).collect();
            // A view that is gone cannot take them; a window that is gone has nobody to tell.
            if this.update_in(cx, |this, window, cx| this.chosen(key, picked, window, cx)).is_err() {
                cx.update(|window, cx| say_not_added(count, &store, window, cx)).ok();
            }
        })
        .detach();
    }

    /// What the dialog chose for the draft `key`.
    pub(crate) fn chosen(&mut self, key: String, picked: Vec<Picked>, window: &mut Window, cx: &mut Context<Self>) {
        if self.shows(&key, cx) {
            self.add_to(key, picked, window, cx);
        } else {
            say_not_added(picked.len(), &self.store, window, cx);
        }
    }

    fn shows(&self, key: &str, cx: &App) -> bool {
        !self.retired && self.shown.as_deref() == Some(key) && !self.store.read(cx).vault_locked()
    }

    fn add_to(&mut self, key: String, picked: Vec<Picked>, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let added = store.update(cx, |store, cx| store.add_files_to(key.clone(), picked, cx));
        cx.spawn_in(window, async move |this, cx| {
            let Added { named, mut lost } = added.await;
            if let Some(named) = named {
                let placed = this.update_in(cx, |this, window, cx| {
                    let shows = this.shows(&key, cx);
                    if shows {
                        this.insert_paths(&named.text, window, cx);
                    }
                    shows
                });
                if !placed.unwrap_or(false) {
                    lost += named.count;
                }
            }
            if lost > 0 {
                cx.update(|window, cx| say_not_added(lost, &store, window, cx)).ok();
            }
        })
        .detach();
    }

    /// Replaces the selection with `paths`, as typing would, without opening a caret menu.
    fn insert_paths(&mut self, paths: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| {
            // A composition would be replaced by the edit: it is committed first.
            if input.is_composing() {
                input.unmark_text(window, cx);
            }
            let text = spaced_paths(&input.value(), input.selected_range(), paths);
            input.replace(text, window, cx);
        });
        self.report_typed(cx);
        self.sync_menu(window, cx);
        self.menu.state.dismiss();
        cx.notify();
    }
}

/// Tells the window that asked that `count` files or folders did not reach the draft of `store` they were meant for.
fn say_not_added(count: usize, store: &Entity<ComposerStore>, window: &mut Window, cx: &mut App) {
    let said = not_added(count, store.read(cx).vault_locked());
    window.push_notification(Notification::warning(said), cx);
}

fn not_added(count: usize, locked: bool) -> String {
    let why = if locked { "the vault was locked" } else { "the session changed" };
    match count {
        1 => format!("1 item was not added because {why}. Add it again."),
        n => format!("{n} items were not added because {why}. Add them again."),
    }
}

#[cfg(test)]
#[path = "composer_paths_tests.rs"]
mod tests;
