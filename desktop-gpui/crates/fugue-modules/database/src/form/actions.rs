//! What the form's buttons do, and what the store tells of it: save, read a URL, test, copy, delete and leave.

use std::rc::Rc;

use fugue_store::{DatabaseEvent, DbFailure, DbOp, DbSave, DbStatus};
use gpui::{App, Context, Task, Window};
use ui_kit::{open_dialog, DialogSpec};

use super::inputs::{is_blank, secret_of, set_text};
use super::{Form, FormEvent, Saving, Test};
use crate::delete::ask_delete;
use crate::fields::{Edit, Field};
use crate::secret_state::Lost;
use crate::steps::expected;

/// A yes that came after the form it was asked in was replaced or emptied.
const FORM_GONE: &str = "This form is not open any more, so nothing was deleted. Delete the connection from the list.";

impl Form {
    fn fail(&mut self, failure: &DbFailure, cx: &mut Context<Self>) {
        self.say_failed(failure.message, cx);
    }

    /// How an action went wrong. It stands at the top of the tab, so the form goes there.
    fn say_failed(&mut self, message: &'static str, cx: &mut Context<Self>) {
        self.failure = Some(message.into());
        self.scroll.set_offset(Default::default());
        cx.notify();
    }

    /// Says why something asked of this form from outside was not done.
    pub(crate) fn refuse(&mut self, why: &'static str, cx: &mut Context<Self>) {
        self.say_failed(why, cx);
    }

    /// A saved connection with nothing changed has nothing to save; a new one can always be tried, which shows
    /// what is missing.
    pub(super) fn can_save(&self, cx: &gpui::App) -> bool {
        let state = self.store.read(cx).state();
        let free = self.saving.is_none() && self.draft.url_read.is_none() && state.busy().is_none();
        let changed = !self.draft.saved() || self.draft.is_dirty(&self.base);
        free && changed && !self.gone && !state.is_withheld(&self.workspace.0)
    }

    pub(super) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_save(cx) {
            return;
        }
        self.asked.save = true;
        self.refresh(cx);
        cx.notify();
        if let Some((field, _)) = self.found.first() {
            return self.show_error(*field, window, cx);
        }
        let Some(connection) = self.draft.connection() else { return };
        let secrets = self.draft.secrets(secret_of(&self.inputs.password, cx), secret_of(&self.inputs.key_password, cx));
        let password = secrets.password.is_some() || !secrets.pending_id.is_empty();
        let key_password = secrets.key_password.is_some();
        // A stored secret the fill moved goes, unless a new one is typed.
        let (drop_password, drop_key) = self.drops(password, key_password, cx);
        let clear_password = self.draft.clear_password || drop_password;
        let clear_key_password = self.draft.clear_key_password || drop_key;
        let save = DbSave { connection, secrets, clear_password, clear_key_password };
        (self.failure, self.saved_note) = (None, false);
        let workspace = self.workspace.0.clone();
        match self.store.update(cx, |store, cx| store.save(&workspace, save, cx)) {
            Ok(ticket) => {
                // Sent: the fields do not keep it, whatever comes of the save.
                self.empty_secrets(window, cx);
                self.draft.apply(Edit::Saving(true));
                self.saving = Some(Saving { ticket, password, key_password });
                self.sync_selects(window, cx);
                self.sync_paths(cx);
            }
            // Nothing was sent, so the fields keep what they hold.
            Err(failure) => self.fail(&failure, cx),
        }
    }

    fn save_failed(&mut self, failure: &DbFailure, saving: &Saving, window: &mut Window, cx: &mut Context<Self>) {
        // The host gives the password of a URL to one save only, also to one that then fails.
        self.draft.apply(Edit::NotKept { password: saving.password, key_password: saving.key_password, why: Lost::SaveFailed });
        // A typed secret that is gone leaves the stored one where it was.
        self.refresh(cx);
        // Sending emptied the URL's input. The read URL has no password, so it comes back.
        self.show_url(window, cx);
        // A name that is taken is said under its field, until the name changes.
        if failure.code == "database.name_taken" {
            self.draft.apply(Edit::NameRefused(failure.message));
            cx.notify();
        } else {
            self.say_failed(failure.message, cx);
        }
        let wrong = match (failure.code.as_str(), saving.password, saving.key_password) {
            ("database.name_taken", ..) => Some(Field::Name),
            ("database.db_not_found", ..) => Some(Field::Database),
            (_, true, _) => Some(Field::Password),
            (_, false, true) => Some(Field::KeyPassword),
            _ => None,
        };
        if let Some(field) = wrong {
            self.show_error(field, window, cx);
        }
    }

    pub(super) fn told(&mut self, event: &DatabaseEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            DatabaseEvent::Settled { ticket, op, result, password_missing } => match op {
                DbOp::Save if self.saving.as_ref().is_some_and(|saving| saving.ticket == *ticket) => {
                    self.saved(result.as_ref(), *password_missing, window, cx);
                }
                DbOp::Duplicate if self.copying == Some(*ticket) => {
                    self.copying = None;
                    self.draft.apply(Edit::Saving(false));
                    self.sync_paths(cx);
                    match result {
                        Ok(id) => self.leave(FormEvent::Open(id.clone()), window, cx),
                        Err(failure) => self.fail(failure, cx),
                    }
                }
                DbOp::Delete if self.deleting == Some(*ticket) => {
                    self.deleting = None;
                    match result {
                        Ok(_) => self.leave(FormEvent::Removed, window, cx),
                        Err(failure) => {
                            self.deleted_here = false;
                            self.fail(failure, cx);
                        }
                    }
                }
                _ => {}
            },
            DatabaseEvent::UrlRead { ticket, result } if self.draft.url_read == Some(*ticket) => {
                self.draft.apply(Edit::UrlReading(None));
                match result {
                    // Only a new connection takes a URL: one saved meanwhile keeps what it was saved with.
                    Ok(parsed) if !self.draft.saved() => {
                        self.edit(Edit::Url(parsed.clone()), window, cx);
                        // Also when it is the URL read before: the input was emptied when this one was sent.
                        self.show_url(window, cx);
                    }
                    Ok(_) => {}
                    Err(failure) => self.url_error = Some(failure.message),
                }
                cx.notify();
            }
            DatabaseEvent::Available => self.retry_reads(cx),
            DatabaseEvent::UrlRead { .. } => {}
        }
    }

    fn saved(&mut self, result: Result<&String, &DbFailure>, password_missing: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(saving) = self.saving.take() else { return };
        // What was refused while it ran is no longer so.
        self.failure = None;
        if result.is_ok() {
            self.agent.saved();
            // A mode the user saved is their choice.
            self.draft.agent_ssl = false;
        }
        self.draft.apply(Edit::Saving(false));
        self.sync_paths(cx);
        let id = match result {
            Ok(id) => id.clone(),
            Err(failure) => return self.save_failed(failure, &saving, window, cx),
        };
        match self.store.read(cx).state().detailed(&self.workspace.0, &id).cloned() {
            Some(record) => self.load(record, window, cx),
            None => self.became(id),
        }
        self.refresh(cx);
        cx.emit(FormEvent::Saved(self.draft.id.clone()));
        if password_missing {
            self.draft.apply(Edit::NotKept { password: true, key_password: false, why: Lost::UrlNotKept });
            self.show_error(Field::Password, window, cx);
        } else {
            self.saved_note = true;
        }
        self.ensure_reads(cx);
        cx.notify();
    }

    /// Sends the pasted URL to the host, which keeps its password, and empties the field.
    pub(super) fn read_url(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.draft.url_read.is_some() || self.draft.saving || self.draft.saved() || is_blank(&self.inputs.url, cx) {
            return;
        }
        let url = secret_of(&self.inputs.url, cx);
        set_text(&self.inputs.url.clone(), "", window, cx);
        self.url_error = None;
        match self.store.update(cx, |store, cx| store.parse_url(url, cx)) {
            Ok(ticket) => self.draft.apply(Edit::UrlReading(Some(ticket))),
            Err(failure) => self.url_error = Some(failure.message),
        }
        cx.notify();
    }

    /// Runs one test of what the form shows. Nothing is saved.
    pub(super) fn test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.asked.test = true;
        self.refresh(cx);
        cx.notify();
        if let Some((field, _)) = self.stopping.first() {
            return self.show_error(*field, window, cx);
        }
        let Some(connection) = self.draft.connection() else { return };
        // The fields keep the password: a save after the test still needs it.
        let secrets = self.draft.secrets(secret_of(&self.inputs.password, cx), secret_of(&self.inputs.key_password, cx));
        // A test sends the stored secret with the form's values, and has no way to leave it out.
        if let Some((field, why)) = self.untestable(&secrets, cx) {
            self.drop_test(cx);
            self.say_failed(why, cx);
            self.show_tab(field.tab(), cx);
            return self.focus_field(field, window, cx);
        }
        let workspace = self.workspace.0.clone();
        let steps = expected(&self.draft);
        self.failure = None;
        match self.store.update(cx, |store, cx| store.test(&workspace, connection, secrets, cx)) {
            Ok(ticket) => {
                self.test = Some(Test { ticket, steps, shown: false });
                self.scroll.scroll_to_bottom();
            }
            Err(failure) => self.fail(&failure, cx),
        }
    }

    pub(super) fn testing(&self, cx: &gpui::App) -> bool {
        let run = self.store.read(cx).state().test_run();
        self.test.as_ref().is_some_and(|test| run.is_some_and(|run| run.ticket() == test.ticket && *run.status() == DbStatus::Loading))
    }

    /// Ends a running test and clears a result.
    pub(super) fn drop_test(&mut self, cx: &mut Context<Self>) {
        if let Some(test) = self.test.take() {
            self.store.update(cx, |store, cx| store.cancel_test(test.ticket, cx));
        }
    }

    pub(super) fn duplicate(&mut self, cx: &mut Context<Self>) {
        let (workspace, id) = (self.workspace.0.clone(), self.draft.id.clone());
        match self.store.update(cx, |store, cx| store.duplicate(&workspace, &id, cx)) {
            Ok(ticket) => {
                self.copying = Some(ticket);
                // The copy takes the place of this form, so it is held as for a save: an edit made now would be lost.
                // The store answers every write, also one that a lost host or a lock cuts off.
                self.draft.apply(Edit::Saving(true));
                self.sync_paths(cx);
            }
            Err(failure) => self.fail(&failure, cx),
        }
        cx.notify();
    }

    /// Whether the question about deleting is open, or the delete it sent is not answered.
    pub(crate) fn is_deleting(&self) -> bool {
        self.deleting.is_some() || self.question.strong_count() > 0
    }

    pub(super) fn ask_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = cx.entity().downgrade();
        let open = Rc::new(());
        self.question = Rc::downgrade(&open);
        let delete = move |cx: &mut gpui::App| {
            let _held_while_open = &open;
            let sent = form.update(cx, |form, cx| {
                let (workspace, id) = (form.workspace.0.clone(), form.draft.id.clone());
                let sent = form.store.update(cx, |store, cx| store.delete(&workspace, &id, cx));
                sent.map(|ticket| (form.deleting, form.deleted_here) = (Some(ticket), true))
            });
            sent.unwrap_or_else(|_| Err(DbFailure { code: String::new(), message: FORM_GONE }))
        };
        ask_delete(&self.base.name, delete, window, cx);
    }

    /// Leaves for the start page, after asking when that would throw something away.
    pub fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_for(FormEvent::Back, window, cx);
    }

    /// Leaves for `to`, after asking when that would throw something away: changes, or a URL typed or being read.
    /// Nothing leaves while a save or a copy is on its way.
    pub(crate) fn leave_for(&mut self, to: FormEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_unless(to, |_| None, window, cx);
    }

    /// `leave_for`, for a request that may not hold any more by the time the question is answered: with a reason
    /// from `refused` then, nothing is thrown away and the form says it. Not asked when there is no question.
    pub(crate) fn leave_unless(
        &mut self,
        to: FormEvent,
        refused: impl Fn(&App) -> Option<&'static str> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.draft.may_leave() {
            return;
        }
        if self.draft.is_untouched(&self.base, &self.inputs.url.read(cx).value()) {
            return self.leave(to, window, cx);
        }
        let spec = DialogSpec::confirm("Discard your changes?", "Discard Changes")
            .message("This connection has changes that are not saved. Leaving it throws them away.")
            .destructive();
        let form = cx.entity().downgrade();
        let submit = move |window: &mut Window, cx: &mut gpui::App| {
            let why = refused(cx);
            form.update(cx, |form, cx| match why {
                Some(why) => form.refuse(why, cx),
                None => form.leave(to.clone(), window, cx),
            })
            .ok();
            Task::ready(Ok(()))
        };
        open_dialog(spec, submit, window, cx);
    }

    pub(super) fn retry_reads(&mut self, cx: &mut Context<Self>) {
        let workspace = self.workspace.0.clone();
        let (id, database) = (self.draft.id.clone(), self.schema_database());
        let state = self.store.read(cx).state();
        let failed = |status: &DbStatus| matches!(status, DbStatus::Failed(_) | DbStatus::NotRead);
        let ssh = state.ssh_choices(&workspace).is_none_or(|read| failed(read.status()));
        let schemas = state.all_schemas(&workspace, &id, &database).is_some_and(|read| failed(read.status()));
        self.store.update(cx, |store, cx| {
            if ssh {
                store.read_ssh_choices(&workspace, cx);
            }
            if schemas {
                store.read_all_schemas(&workspace, &id, &database, cx);
            }
        });
        self.ensure_reads(cx);
    }
}
