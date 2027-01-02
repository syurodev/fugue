//! What is wrong with the form, when it is said, and where the keyboard goes for it.

use gpui::prelude::*;
use gpui::{div, AnyElement, Context, Window};

use super::inputs::Inputs;
use super::Form;
use crate::fields::Field;
use crate::validate::{error_of, errors, said, said_at_once, secret_errors, test_errors};

impl Form {
    /// What is drawn from the draft and the store, worked out once for each change and not for each frame.
    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.tell_raised();
        self.agent.dropped = self.drops_now(cx);
        self.agent.moved = self.drops(false, false, cx);
        let state = self.store.read(cx).state();
        let choices = state.ssh_choices(&self.workspace.0).and_then(|read| read.value()).map_or(&[][..], Vec::as_slice);
        self.found = errors(&self.draft, choices);
        self.stopping = test_errors(&self.draft, choices);
        let Inputs { password, key_password, .. } = &self.inputs;
        self.long = secret_errors(&self.draft, password.read(cx).text().len(), key_password.read(cx).text().len());
        self.found.extend(self.long.iter().copied());
        self.stopping.extend(self.long.iter().copied());
        // Only a save waits for the label: a test sends none.
        if self.needs_label(cx) {
            self.found.push((Field::EnvLabel, super::agent::CONFIRM_LABEL));
        }
        self.sync_paths(cx);
        self.refresh_schemas(cx);
    }

    /// The error of a setting as it is said now: at once for some, otherwise after it was left, after a save, or
    /// after a test that it stops.
    pub(super) fn error(&self, field: Field) -> Option<&'static str> {
        let refused = self.draft.name_refused.filter(|_| field == Field::Name);
        let left = self.asked.save || self.touched.contains(&field) || said_at_once(&self.draft, field);
        let settled = refused.or_else(|| error_of(&self.long, field));
        settled.or_else(|| said(&self.found, &self.stopping, field, self.asked.test, left))
    }

    /// The path fields draw their own error and are told of it, and of a save on its way.
    pub(super) fn sync_paths(&mut self, cx: &mut Context<Self>) {
        let busy = self.draft.saving;
        let paths = [(&self.inputs.ca, Field::CaPath), (&self.inputs.cert, Field::CertPath), (&self.inputs.key, Field::KeyPath)];
        let wanted = paths.map(|(path, field)| (path.clone(), self.error(field), self.marked(field)));
        let told = (wanted.each_ref().map(|(_, error, filled)| (*error, *filled)), busy);
        if self.inputs.paths_told == Some(told) {
            return;
        }
        self.inputs.paths_told = Some(told);
        for (path, error, filled) in wanted {
            path.update(cx, |path, cx| {
                path.set_error(error.map(Into::into), cx);
                path.set_filled(filled, cx);
                path.set_disabled(busy, cx);
            });
        }
    }

    /// Goes to a setting that stops the action: its tab, its field with the keyboard, and into view.
    pub(super) fn show_error(&mut self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        self.show_tab(field.tab(), cx);
        self.focus_field(field, window, cx);
        self.wanted = Some(field);
        self.reveal.set(true);
    }

    pub(super) fn focus_field(&self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        let inputs = &self.inputs;
        let line = match field {
            Field::Name => &inputs.name,
            Field::Host => &inputs.host,
            Field::Port => &inputs.port,
            Field::User => &inputs.user,
            Field::Password => &inputs.password,
            Field::Database => &inputs.database,
            Field::KeyPassword => &inputs.key_password,
            Field::Schemas => &inputs.pattern,
            Field::EnvLabel if self.custom_label => &inputs.custom_label,
            Field::EnvLabel => return inputs.env.clone().update(cx, |select, cx| select.focus(window, cx)),
            Field::SshConfig => return inputs.ssh.clone().update(cx, |select, cx| select.focus(window, cx)),
            Field::SslMode => return inputs.ssl.clone().update(cx, |select, cx| select.focus(window, cx)),
            Field::Comment => return inputs.comment.clone().update(cx, |area, cx| area.focus(window, cx)),
            Field::Sensitive => return inputs.sensitive.clone().update(cx, |area, cx| area.focus(window, cx)),
            Field::CaPath => return inputs.ca.clone().update(cx, |path, cx| path.focus(window, cx)),
            Field::CertPath => return inputs.cert.clone().update(cx, |path, cx| path.focus(window, cx)),
            Field::KeyPath => return inputs.key.clone().update(cx, |path, cx| path.focus(window, cx)),
            _ => return,
        };
        line.clone().update(cx, |input, cx| input.focus(window, cx));
    }

    /// `part`, which is scrolled into view when the keyboard was sent to `field`.
    pub(super) fn at(&self, field: Field, part: impl IntoElement) -> AnyElement {
        let seek = (self.wanted == Some(field)).then(|| ui_kit::bring_into_view(self.scroll.clone(), self.reveal.clone()));
        let place = div().relative().w_full().min_w_0().debug_selector(move || super::general::control_id(field).to_string());
        place.child(part).children(seek).into_any_element()
    }
}
