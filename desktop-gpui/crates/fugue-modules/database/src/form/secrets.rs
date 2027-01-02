//! Every way a secret leaves its field. The secrets are only ever in the masked inputs: emptying an input is what
//! removes one from the form.

use gpui::{Context, Window};

use super::inputs::set_text;
use super::{Form, FormEvent};
use crate::fields::Edit;
use crate::secret_state::{Lost, SecretKind};

const URL_CLEARED: &str = "The URL that was not read was cleared. Paste it again.";

impl Form {
    /// Empties one secret's field, and only that one.
    pub(super) fn empty_secret(&mut self, which: SecretKind, window: &mut Window, cx: &mut Context<Self>) {
        let (input, edit) = match which {
            SecretKind::Password => (self.inputs.password.clone(), Edit::Password(false)),
            SecretKind::KeyPassword => (self.inputs.key_password.clone(), Edit::KeyPassword(false)),
        };
        set_text(&input, "", window, cx);
        input.update(cx, |input, cx| input.set_masked(true, window, cx));
        self.draft.apply(edit);
        // What was said of the emptied text's length is over.
        self.refresh(cx);
    }

    /// Empties every field that holds a secret, the URL's too while it was not read.
    pub(super) fn empty_secrets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.empty_secret(SecretKind::Password, window, cx);
        self.empty_secret(SecretKind::KeyPassword, window, cx);
        let url = self.inputs.url.clone();
        set_text(&url, "", window, cx);
        url.update(cx, |input, cx| input.set_masked(true, window, cx));
    }

    /// The secrets go without the user asking, and the form says so where one was typed.
    pub(crate) fn forget_secrets(&mut self, why: Lost, window: &mut Window, cx: &mut Context<Self>) {
        // A URL that was sent and not answered left its input empty: it is said to be gone too.
        let unread = self.draft.url_read.is_some() || self.draft.holds_unread_url(&self.inputs.url.read(cx).value());
        self.draft.apply(Edit::Gone(why));
        self.menu_wanted = None;
        self.empty_secrets(window, cx);
        if unread {
            self.url_error = Some(URL_CLEARED);
        }
        self.drop_test(cx);
        self.menu.update(cx, |menu, cx| menu.close(window, cx));
        self.sync_selects(window, cx);
    }

    /// The one way out of the form: nothing secret goes with it or stays behind.
    pub(super) fn leave(&mut self, to: FormEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.put_away(window, cx);
        cx.emit(to);
    }

    /// Ends the form from outside, when nothing would be lost with it. False, and nothing is done, otherwise.
    pub fn discard_if_untouched(&mut self, cx: &mut Context<Self>) -> bool {
        let untouched = !self.has_work(cx);
        if untouched {
            self.drop_test(cx);
        }
        untouched
    }

    /// Whether something here is not saved: a change, a typed secret or URL, a save on its way, or an agent's draft.
    pub(crate) fn has_work(&self, cx: &gpui::App) -> bool {
        self.holds_draft() || !self.draft.is_untouched(&self.base, &self.inputs.url.read(cx).value())
    }

    /// Whether a setting differs from the saved record, or from the new form as it opened. Typed secrets aside.
    pub(crate) fn changed_settings(&self) -> bool {
        self.draft.settings() != self.base.settings()
    }

    /// The form goes: its secrets first, and what is open over it.
    pub(crate) fn put_away(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_test(cx);
        self.empty_secrets(window, cx);
        self.menu.update(cx, |menu, cx| menu.close(window, cx));
    }

    /// The slot was closed or given to another module: the form and what was changed in it stay for its return,
    /// the secrets do not.
    pub fn hidden(&mut self, cx: &mut Context<Self>) {
        let (window, form) = (self.window, cx.weak_entity());
        // The window is being updated now; its inputs can be reached right after.
        cx.defer(move |cx| {
            let forget = |_: gpui::AnyView, window: &mut Window, cx: &mut gpui::App| {
                form.update(cx, |form, cx| {
                    form.forget_secrets(Lost::Closed, window, cx);
                    cx.notify();
                })
                .ok();
            };
            // A window that is gone took its inputs with it.
            window.update(cx, forget).ok();
        });
    }
}
