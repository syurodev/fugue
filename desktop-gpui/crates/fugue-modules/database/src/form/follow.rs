//! What the store says about the form's connection, and the form taking a saved record.

use fugue_store::{DbConnection, DbStatus};
use gpui::{Context, Window};

use super::{Form, FormEvent};
use crate::draft::Draft;
use crate::fields::Edit;
use crate::secret_state::Lost;
use crate::words::is_custom_label;

impl Form {
    pub(super) fn store_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.store.read(cx).state();
        if state.is_withheld(&self.workspace.0) {
            self.forget_secrets(Lost::Locked, window, cx);
            return cx.notify();
        }
        if self.test.as_ref().is_some_and(|test| state.test_run().is_none_or(|run| run.ticket() != test.ticket)) {
            self.test = None;
        }
        // The result is drawn under the steps: it is brought into view once, when it comes.
        let done = state.test_run().is_some_and(|run| *run.status() != DbStatus::Loading);
        if let Some(test) = self.test.as_mut().filter(|test| done && !test.shown) {
            test.shown = true;
            self.scroll.scroll_to_bottom();
        }
        if self.draft.saved() {
            let gone = state.is_deleted(&self.workspace.0, &self.draft.id);
            // A record of names only, from a locked host, is not taken.
            match state.detailed(&self.workspace.0, &self.draft.id).cloned() {
                Some(record) if self.seen.as_ref() != Some(&record) => self.record_changed(record, window, cx),
                _ if gone && !self.gone => self.record_gone(window, cx),
                _ => {}
            }
        }
        if let Some(at) = self.menu_wanted {
            let read = self.store.read(cx).state().databases_of(&self.workspace.0, &self.draft.id);
            match read.map(|read| read.status().clone()) {
                Some(DbStatus::Loading) => {}
                Some(DbStatus::Loaded) => {
                    self.menu_wanted = None;
                    self.open_databases(at, window, cx);
                }
                _ => self.menu_wanted = None,
            }
        }
        self.sync_ssh(window, cx);
        self.ensure_reads(cx);
        self.refresh(cx);
        cx.notify();
    }

    /// The record was changed elsewhere. A form with no changes of its own takes it; one with changes keeps
    /// them and is compared with the new record from here on.
    fn record_changed(&mut self, record: DbConnection, window: &mut Window, cx: &mut Context<Self>) {
        // While its own save or copy runs, the record is taken when that is told: taking it now would end the hold.
        if self.saving.is_some() || self.copying.is_some() {
            return;
        }
        // An agent's draft is not saved work: the record does not take its place, also where the two say the same.
        let drafted = self.holds_draft();
        if !drafted && self.draft.takes_whole(&self.base, &record) {
            return self.load(record, window, cx);
        }
        let before = self.draft.clone();
        self.changed_elsewhere |= match drafted {
            true => self.draft.follow_keeping(&mut self.base, record.clone()),
            false => self.draft.follow(&mut self.base, record.clone()),
        };
        self.seen = Some(record);
        // A label taken from the record may be one of the user's own, or no longer one.
        if before.env_label != self.draft.env_label {
            self.custom_label = is_custom_label(&self.draft.env_label);
        }
        self.drop_test(cx);
        self.sync_inputs(Some(&before), window, cx);
    }

    fn record_gone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.gone = true;
        self.drop_test(cx);
        if self.deleted_here || !self.draft.is_dirty(&self.base) {
            self.leave(FormEvent::Removed, window, cx);
        } else {
            // Nothing can be saved any more, so no secret is of use.
            self.empty_secrets(window, cx);
        }
    }

    /// Takes a saved record as both the form and what it is compared with.
    pub(super) fn load(&mut self, record: DbConnection, window: &mut Window, cx: &mut Context<Self>) {
        self.draft = Draft::of(&record);
        self.base = self.draft.clone();
        self.seen = Some(record);
        // A URL still being read was for a new connection: the draft taken here is not waiting for it.
        self.url_error = None;
        (self.failure, self.saved_note, self.changed_elsewhere) = (None, false, false);
        self.drop_test(cx);
        self.sync_all(window, cx);
    }

    /// A new record came without its details: the form is that connection now and takes them when they come.
    pub(super) fn became(&mut self, id: String) {
        self.draft.apply(Edit::Stored(id));
        self.base = self.draft.clone();
        self.seen = None;
    }

    /// Puts the draft into every field from the start, with the secret ones empty.
    pub(super) fn sync_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.touched.clear();
        self.asked = Default::default();
        self.custom_label = is_custom_label(&self.draft.env_label);
        self.empty_secrets(window, cx);
        self.sync_inputs(None, window, cx);
        self.refresh(cx);
    }
}
