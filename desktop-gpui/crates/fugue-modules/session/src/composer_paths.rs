//! Files added to the composer (FUG-689). Images and PDFs become chips (`composer_files.rs`); the path of anything
//! else goes into the prompt, at the cursor of the view it was added to, as one edit that one undo takes back.

use std::path::PathBuf;

use gpui::{Context, EntityInputHandler as _, WeakEntity, Window};

use fugue_store::{spaced_paths, ComposerLibrary, ComposerStore, Picked};

use crate::composer::Composer;

/// Where paths go in the text.
#[derive(Clone, Copy)]
enum At {
    Cursor,
    /// For files that waited for the draft to be shown.
    End,
}

impl Composer {
    /// Files dropped or pasted on this composer: the keyboard goes to the box.
    pub(crate) fn add_files(&mut self, picked: Vec<Picked>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.shown.clone() else { return };
        let field = self.input_focus(cx);
        window.focus(&field, cx);
        self.add_to(key, picked, At::Cursor, window, cx);
    }

    /// The "+" menu's file dialog. The choice goes to the draft it was opened for.
    pub(crate) fn pick_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let chosen = store.update(cx, |store, cx| store.pick_files(cx));
        let asked = window.window_handle().window_id();
        cx.spawn_in(window, async move |this, cx| {
            let Some((key, paths)) = chosen.await else { return };
            let gone = this.update_in(cx, |this, window, cx| this.chosen(&key, paths.clone(), window, cx)).is_err();
            if gone {
                keep(&store, &key, asked, paths, cx);
            }
        })
        .detach();
    }

    /// What the dialog chose for the draft `key`: added while this view shows it, else kept for the view of this window
    /// that next does.
    pub(crate) fn chosen(&mut self, key: &str, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if self.shows(key) {
            self.add_to(key.to_owned(), paths.into_iter().map(Picked::Path).collect(), At::Cursor, window, cx);
        } else {
            let asked = window.window_handle().window_id();
            ComposerLibrary::global(cx).update(cx, |library, cx| library.hold_late_paths(key, asked, paths, cx));
        }
    }

    /// Files that waited for this view to show their draft.
    pub(crate) fn take_late_paths(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.shown.clone().filter(|key| self.shows(key)) else { return };
        let open: Vec<_> = cx.windows().iter().map(|w| w.window_id()).collect();
        let here = window.window_handle().window_id();
        let Some(late) = ComposerLibrary::global(cx).update(cx, |library, _| library.take_late_paths(&key, here, &open)) else { return };
        if late.cut {
            self.store.update(cx, |store, cx| store.say_too_many_files(&key, cx));
        }
        self.add_to(key, late.paths.into_iter().map(Picked::Path).collect(), At::End, window, cx);
    }

    fn shows(&self, key: &str) -> bool {
        !self.retired && self.shown.as_deref() == Some(key)
    }

    fn add_to(&mut self, key: String, picked: Vec<Picked>, at: At, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let added = store.update(cx, |store, cx| store.add_files_to(key.clone(), picked, cx));
        let asked = window.window_handle().window_id();
        cx.spawn_in(window, async move |this: WeakEntity<Self>, cx| {
            let Some(named) = added.await else { return };
            let placed = this.update_in(cx, |this, window, cx| {
                let shows = this.shows(&key);
                if shows {
                    this.insert_paths(&named.text, at, window, cx);
                }
                shows
            });
            // The view moved on while the files were looked at.
            if !placed.unwrap_or(false) {
                keep(&store, &key, asked, named.paths, cx);
            }
        })
        .detach();
    }

    /// Replaces the selection with `paths`, as typing would, without opening a caret menu.
    fn insert_paths(&mut self, paths: &str, at: At, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| {
            // A composition would be replaced by the edit: it is committed first.
            if input.is_composing() {
                input.unmark_text(window, cx);
            }
            if let At::End = at {
                let end = input.value().len();
                input.set_selected_range(end..end, cx);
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

fn keep(store: &gpui::Entity<ComposerStore>, key: &str, asked: gpui::WindowId, paths: Vec<PathBuf>, cx: &mut gpui::AsyncWindowContext) {
    store.update(cx, |_, cx| {
        ComposerLibrary::global(cx).update(cx, |library, cx| library.hold_late_paths(key, asked, paths, cx));
    });
}

#[cfg(test)]
#[path = "composer_paths_tests.rs"]
mod tests;
