//! Files added to the composer (FUG-689, FUG-704): all of them become chips (`composer_files.rs`). A choice of the
//! file dialog that comes when the composer no longer shows the draft it was meant for adds nothing there, and the
//! window says so.

use gpui::{App, Context, Entity, Window};
use gpui_component::notification::Notification;
use gpui_component::WindowExt as _;

use fugue_store::{Added, ComposerStore, Picked};

use crate::composer::Composer;

impl Composer {
    /// Files dropped or pasted on this composer: the keyboard goes to the box.
    pub(crate) fn add_files(&mut self, picked: Vec<Picked>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.shown.clone() else { return };
        let field = self.input_focus(cx);
        window.focus(&field, cx);
        self.add_to(key, picked, window, cx);
    }

    /// The file `path` of a transcript's menu (FUG-715) goes to this draft as a chip.
    pub fn add_path(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        self.add_files(vec![Picked::Path(path.into())], window, cx);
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
        let added = store.update(cx, |store, cx| store.add_files_to(key, picked, cx));
        cx.spawn_in(window, async move |_, cx| {
            let Added { lost } = added.await;
            if lost > 0 {
                cx.update(|window, cx| say_not_added(lost, &store, window, cx)).ok();
            }
        })
        .detach();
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
