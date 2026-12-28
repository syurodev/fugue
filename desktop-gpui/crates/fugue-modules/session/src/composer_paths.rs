//! Files added to the composer (FUG-689). Images and PDFs become chips (`composer_files.rs`); the path of anything
//! else goes into the prompt, at the cursor of the view it was added to, as one edit that one undo takes back.

use gpui::{Context, EntityInputHandler as _, Window};

use fugue_store::{spaced_paths, ComposerLibrary, Picked};

use crate::composer::Composer;

impl Composer {
    /// Files dropped or pasted on this composer. With paths among them the keyboard goes to the box, and they go in
    /// once the gesture is over: a paste is handled from inside the field.
    pub(crate) fn add_files(&mut self, picked: Vec<Picked>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(paths) = self.store.update(cx, |store, cx| store.add_files(picked, cx)) else { return };
        let field = self.input_focus(cx);
        window.focus(&field, cx);
        cx.defer_in(window, move |this, window, cx| this.insert_paths(&paths, window, cx));
    }

    /// The "+" menu's file dialog. The choice goes to the draft it was opened for, also when this view has moved on.
    pub(crate) fn pick_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let chosen = store.update(cx, |store, cx| store.pick_files(cx));
        cx.spawn_in(window, async move |this, cx| {
            let Some((key, picked)) = chosen.await else { return };
            let Some(paths) = store.update(cx, |store, cx| store.add_files_to(key.clone(), picked, cx)) else { return };
            let placed = this.update_in(cx, |this, window, cx| {
                let here = !this.retired && this.shown.as_deref() == Some(key.as_str());
                if here {
                    this.insert_paths(&paths, window, cx);
                }
                here
            });
            if !placed.unwrap_or(false) {
                store.update(cx, |_, cx| {
                    ComposerLibrary::global(cx).update(cx, |library, cx| library.hold_late_paths(&key, &paths, cx));
                });
            }
        })
        .detach();
    }

    /// Paths that waited for this view to show their draft go at the end of its text.
    pub(crate) fn take_late_paths(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.retired {
            return;
        }
        let Some(key) = self.shown.clone() else { return };
        let Some(paths) = ComposerLibrary::global(cx).update(cx, |library, _| library.take_late_paths(&key)) else { return };
        self.input.update(cx, |input, cx| {
            let end = input.value().len();
            input.set_selected_range(end..end, cx);
        });
        self.insert_paths(&paths, window, cx);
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
