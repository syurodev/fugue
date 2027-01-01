//! What the form's buttons do, and what the store tells of it: save, read a URL, test, copy, delete and leave.

use fugue_store::{DatabaseEvent, DbFailure, DbOp, DbSave, DbStatus};
use gpui::{Context, SharedString, Task, Window};
use ui_kit::{open_dialog, shown_file_name, BannerTone, DialogSpec};

use super::inputs::{is_blank, secret_of, set_text};
use super::{Asked, Form, FormEvent, Saving, Test};
use crate::fields::{Edit, Field};
use crate::steps::expected;
use crate::validate::{errors, stops_test, Errors};

const PASSWORD_AGAIN: &str = "Enter the password again.";
const SAVED_WITHOUT_PASSWORD: &str = "Saved without a password: the one from the URL was not kept. Enter it again, then save.";

impl Form {
    fn errors(&self, cx: &gpui::App) -> Errors {
        let choices = self.store.read(cx).state().ssh_choices(&self.workspace.0).and_then(|read| read.value());
        errors(&self.draft, choices.map_or(&[], Vec::as_slice))
    }

    /// Goes to the first setting that stops the action.
    fn show_error(&mut self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        self.show_tab(field.tab(), cx);
        let input = match field {
            Field::Name => Some(&self.inputs.name),
            Field::Host => Some(&self.inputs.host),
            Field::Port => Some(&self.inputs.port),
            Field::User => Some(&self.inputs.user),
            _ => None,
        };
        if let Some(input) = input {
            input.clone().update(cx, |input, cx| input.focus(window, cx));
        }
        // These stand at the foot of the General tab, out of sight from its top.
        if matches!(field, Field::EnvLabel | Field::Comment) {
            self.inputs.env.clone().update(cx, |select, cx| select.focus(window, cx));
            self.scroll.scroll_to_bottom();
        }
    }

    fn fail(&mut self, failure: &DbFailure, cx: &mut Context<Self>) {
        self.say(BannerTone::Danger, failure.message.into(), cx);
    }

    /// The word on a whole action. It stands at the top of the tab, so the form goes there.
    fn say(&mut self, tone: BannerTone, text: SharedString, cx: &mut Context<Self>) {
        self.message = Some((tone, text));
        self.scroll.set_offset(Default::default());
        cx.notify();
    }

    pub(super) fn can_save(&self, cx: &gpui::App) -> bool {
        let state = self.store.read(cx).state();
        !self.gone && self.saving.is_none() && state.busy().is_none() && !state.is_withheld(&self.workspace.0)
    }

    pub(super) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_save(cx) {
            return;
        }
        self.asked = Asked::Save;
        if let Some((field, _)) = self.errors(cx).first() {
            return self.show_error(*field, window, cx);
        }
        let Some(connection) = self.draft.connection() else { return };
        let secrets = self.draft.secrets(secret_of(&self.inputs.password, cx), secret_of(&self.inputs.key_password, cx));
        let sent_secret = secrets.password.is_some() || secrets.key_password.is_some() || !secrets.pending_id.is_empty();
        let save =
            DbSave { connection, secrets, clear_password: self.draft.clear_password, clear_key_password: self.draft.clear_key_password };
        // Sent: the fields do not keep it, whatever comes of the save.
        self.empty_secrets(window, cx);
        self.sync_selects(window, cx);
        self.message = None;
        let workspace = self.workspace.0.clone();
        match self.store.update(cx, |store, cx| store.save(&workspace, save, cx)) {
            Ok(ticket) => self.saving = Some(Saving { ticket, sent_secret }),
            Err(failure) => self.save_failed(&failure, sent_secret, cx),
        }
        cx.notify();
    }

    fn save_failed(&mut self, failure: &DbFailure, sent_secret: bool, cx: &mut Context<Self>) {
        // The host gives the password of a URL to one save only, also to one that then fails.
        self.draft.apply(Edit::UrlPasswordLost);
        let again = if sent_secret { format!("{} {PASSWORD_AGAIN}", failure.message) } else { failure.message.to_owned() };
        self.say(BannerTone::Danger, again.into(), cx);
    }

    pub(super) fn told(&mut self, event: &DatabaseEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            DatabaseEvent::Settled { ticket, op, result, password_missing } => match op {
                DbOp::Save if self.saving.as_ref().is_some_and(|saving| saving.ticket == *ticket) => {
                    self.saved(result.as_ref(), *password_missing, window, cx);
                }
                DbOp::Duplicate if self.copying == Some(*ticket) => {
                    self.copying = None;
                    match result {
                        Ok(id) => cx.emit(FormEvent::Open(id.clone())),
                        Err(failure) => self.fail(failure, cx),
                    }
                }
                DbOp::Delete if self.deleting == Some(*ticket) => {
                    self.deleting = None;
                    match result {
                        Ok(_) => cx.emit(FormEvent::Back),
                        Err(failure) => self.fail(failure, cx),
                    }
                }
                _ => {}
            },
            DatabaseEvent::UrlRead { ticket, result } if self.reading_url == Some(*ticket) => {
                self.reading_url = None;
                match result {
                    Ok(parsed) => {
                        self.edit(Edit::Url(parsed.clone()), cx);
                        self.fill_server(window, cx);
                    }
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
        let id = match result {
            Ok(id) => id.clone(),
            Err(failure) => return self.save_failed(failure, saving.sent_secret, cx),
        };
        let state = self.store.read(cx).state();
        if let Some(record) = state.connection(&self.workspace.0, &id).and_then(|read| read.value()).cloned() {
            self.load(record, window, cx);
        }
        let (tone, text) = if password_missing { (BannerTone::Warning, SAVED_WITHOUT_PASSWORD) } else { (BannerTone::Success, "Saved.") };
        self.say(tone, text.into(), cx);
        self.ensure_reads(cx);
    }

    /// The fields a read URL fills.
    fn fill_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.draft.clone();
        for (input, text) in [
            (&self.inputs.host, &draft.host),
            (&self.inputs.port, &draft.port),
            (&self.inputs.user, &draft.user),
            (&self.inputs.database, &draft.database),
            (&self.inputs.url, &draft.url),
        ] {
            set_text(&input.clone(), text, window, cx);
        }
        for (path, text) in [(&self.inputs.ca, &draft.ca_path), (&self.inputs.cert, &draft.cert_path), (&self.inputs.key, &draft.key_path)]
        {
            path.clone().update(cx, |path, cx| path.set_value(text.clone(), window, cx));
        }
        // It has no password in it, so it can be read.
        self.inputs.url.clone().update(cx, |input, cx| input.set_masked(false, window, cx));
        if draft.held.is_some() {
            set_text(&self.inputs.password.clone(), "", window, cx);
        }
        self.sync_selects(window, cx);
    }

    /// Sends the pasted URL to the host, which keeps its password, and empties the field.
    pub(super) fn read_url(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.reading_url.is_some() || is_blank(&self.inputs.url, cx) {
            return;
        }
        let url = secret_of(&self.inputs.url, cx);
        set_text(&self.inputs.url.clone(), "", window, cx);
        self.url_error = None;
        match self.store.update(cx, |store, cx| store.parse_url(url, cx)) {
            Ok(ticket) => self.reading_url = Some(ticket),
            Err(failure) => self.url_error = Some(failure.message),
        }
        cx.notify();
    }

    /// Runs one test of what the form shows. Nothing is saved.
    pub(super) fn test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A save that was asked for before keeps every error in view.
        if self.asked == Asked::Nothing {
            self.asked = Asked::Test;
        }
        if let Some((field, _)) = self.errors(cx).into_iter().find(|(field, _)| stops_test(*field)) {
            return self.show_error(field, window, cx);
        }
        let Some(connection) = self.draft.connection() else { return };
        // The fields keep the password: a save after the test still needs it.
        let secrets = self.draft.secrets(secret_of(&self.inputs.password, cx), secret_of(&self.inputs.key_password, cx));
        let workspace = self.workspace.0.clone();
        let steps = expected(&self.draft);
        self.message = None;
        match self.store.update(cx, |store, cx| store.test(&workspace, connection, secrets, cx)) {
            Ok(ticket) => {
                self.test = Some(Test { ticket, steps, shown: false });
                self.scroll.scroll_to_bottom();
            }
            Err(failure) => self.fail(&failure, cx),
        }
        cx.notify();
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
            Ok(ticket) => self.copying = Some(ticket),
            Err(failure) => self.fail(&failure, cx),
        }
        cx.notify();
    }

    pub(super) fn ask_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = format!("Delete \u{201c}{}\u{201d}?", shown_file_name(&self.base.name));
        let spec = DialogSpec::confirm(title, "Delete Connection")
            .message("The connection and its stored password are removed. The database itself is not touched.")
            .destructive();
        let form = cx.entity().downgrade();
        let submit = move |_: &mut Window, cx: &mut gpui::App| -> Task<Result<(), SharedString>> {
            let sent = form.update(cx, |form, cx| {
                let (workspace, id) = (form.workspace.0.clone(), form.draft.id.clone());
                form.store.update(cx, |store, cx| store.delete(&workspace, &id, cx)).map(|ticket| form.deleting = Some(ticket))
            });
            Task::ready(match sent {
                Ok(Err(failure)) => Err(failure.message.into()),
                _ => Ok(()),
            })
        };
        open_dialog(spec, submit, window, cx);
    }

    /// Leaves the form, after asking when that would throw changes away.
    pub fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.draft.is_dirty(&self.base) {
            return self.close(window, cx);
        }
        let spec = DialogSpec::confirm("Discard your changes?", "Discard Changes")
            .message("This connection has changes that are not saved. Leaving it throws them away.")
            .destructive();
        let form = cx.entity().downgrade();
        let submit = move |window: &mut Window, cx: &mut gpui::App| {
            form.update(cx, |form, cx| form.close(window, cx)).ok();
            Task::ready(Ok(()))
        };
        open_dialog(spec, submit, window, cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_test(cx);
        self.empty_secrets(window, cx);
        self.menu.clone().update(cx, |menu, cx| menu.close(window, cx));
        cx.emit(FormEvent::Back);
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
