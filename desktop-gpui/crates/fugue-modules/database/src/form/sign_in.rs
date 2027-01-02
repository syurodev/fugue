//! The rest of the General tab: sign-in and password, the comment, and the environment and scope.

use fugue_store::DbAuth;
use gpui::prelude::*;
use gpui::{AnyElement, Context};
use gpui_component::{v_flex, Disableable as _};
use ui_kit::{checkbox, field_row, form_textarea, select, switch, text_input, ControlSize, FormField, SettingRow};

use super::general::control_id;
use super::Form;
use crate::fields::{Edit, Field};
use crate::secret_state::SecretKind;
use crate::words::{is_prod_like, save_mode_help, SAVE_MODES, SCOPES, SIGN_INS};

impl Form {
    pub(super) fn sign_in(&mut self, stacked: bool, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.draft.saving;
        let pick = |this: &mut Self, auth, window: &mut gpui::Window, cx: &mut Context<Self>| {
            this.edit(Edit::SignIn(auth), window, cx);
            // No sign-in takes no secret.
            if auth == DbAuth::NoAuth {
                this.empty_secret(SecretKind::Password, window, cx);
                this.empty_secret(SecretKind::KeyPassword, window, cx);
            }
        };
        let how = FormField::new("Sign-In", self.segmented(Field::SignIn, SIGN_INS, self.draft.sign_in, pick, cx));
        let open = self.draft.sign_in == DbAuth::NoAuth;
        let how = if open && self.draft.has_password { how.help("The stored password is removed when you save.") } else { how };
        let column = v_flex().w_full().gap_3().child(how);
        // The host wants a user for every sign-in.
        let user = self.text_field("User", &self.inputs.user, Field::User);
        let user = self.at(Field::User, user.help("Agents read through this user. Give it a read-only database role."));
        if open {
            return column.child(user).into_any_element();
        }
        let words = self.words_of(SecretKind::Password);
        // Enabled also while the stored one is to be removed: typing takes that tick away.
        let input = text_input(&self.inputs.password, ControlSize::Default).aria_label("Password").disabled(busy);
        let password = FormField::new("Password", input).error(words.error.or_else(|| self.error(Field::Password)));
        let password = match words.help {
            Some(help) => password.help(help),
            None => password,
        };
        let password = self.dismissable(password, words.dismiss, SecretKind::Password, cx);
        let password = v_flex().w_full().gap_1().child(self.at(Field::Password, password));
        let password = password.children(self.secret_note("database-secret-note", "password", cx)).into_any_element();
        // Where the fill takes the stored one away there is nothing to choose: saving removes it.
        let remove = (self.draft.saved() && self.draft.has_password && !self.agent.dropped.0).then(|| {
            let form = cx.entity().downgrade();
            let change = move |on: bool, window: &mut gpui::Window, cx: &mut gpui::App| {
                form.update(cx, |form, cx| {
                    if on {
                        form.empty_secret(SecretKind::Password, window, cx);
                    }
                    form.edit(Edit::ClearPassword(on), window, cx);
                })
                .ok();
            };
            let label = "Remove the Stored Password";
            checkbox("database-clear-password", label, self.draft.clear_password, ControlSize::Compact, change).disabled(busy)
        });
        let pick = |this: &mut Self, mode, window: &mut gpui::Window, cx: &mut Context<Self>| this.edit(Edit::SaveMode(mode), window, cx);
        let keep = self.segmented(Field::SaveMode, SAVE_MODES, self.draft.save_mode, pick, cx);
        column
            .child(field_row(stacked, [(0.5, user), (0.5, password)]))
            .children(remove)
            .child(FormField::new("Keep the Password", keep).help(save_mode_help(self.draft.save_mode)))
            .into_any_element()
    }

    /// Where the secret will be sent by what the form holds, while a fill is on the page.
    pub(super) fn secret_note(&self, id: &'static str, name: &str, cx: &gpui::App) -> Option<AnyElement> {
        let place = self.secret_place(cx)?;
        ui_kit::secret_note(id, name, &place, cx).map(IntoElement::into_any_element)
    }

    /// Gives the field of a lost secret its way to be closed.
    pub(super) fn dismissable(&self, field: FormField, dismiss: bool, which: SecretKind, cx: &mut Context<Self>) -> FormField {
        if !dismiss {
            return field;
        }
        let form = cx.entity().downgrade();
        field.dismiss(move |window, cx| {
            form.update(cx, |form, cx| form.edit(Edit::Dismiss(which), window, cx)).ok();
        })
    }

    pub(super) fn comment_field(&self) -> AnyElement {
        let area = form_textarea(&self.inputs.comment, ControlSize::Default).aria_label("Comment").disabled(self.draft.saving);
        let field = FormField::new("Comment", area).error(self.error(Field::Comment));
        self.at(Field::Comment, field.filled_by_agent(self.marked(Field::Comment)))
    }

    /// The label, the warning that goes with a production one, and where the connection is seen.
    pub(super) fn environment(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (error, busy) = (self.error(Field::EnvLabel), self.draft.saving);
        let drop_down = select(&self.inputs.env, ControlSize::Default)
            .placeholder("Choose a label\u{2026}")
            .accessibility_label("Environment")
            .disabled(busy);
        let custom = self
            .custom_label
            .then(|| text_input(&self.inputs.custom_label, ControlSize::Default).aria_label("Custom Label").disabled(busy));
        let control = v_flex().w_full().gap_2().child(drop_down).children(custom);
        let label = FormField::new("Environment", control).error(error).help("prod and custom labels count as production.");
        let label = self.at(Field::EnvLabel, label);
        let warn = (!self.draft.env_label.is_empty() && is_prod_like(&self.draft.env_label)).then(|| {
            let form = cx.entity().downgrade();
            let change = move |on: bool, window: &mut gpui::Window, cx: &mut gpui::App| {
                form.update(cx, |form, cx| form.edit(Edit::Warn(on), window, cx)).ok();
            };
            let name = "Warn Before Writes";
            let control = switch(control_id(Field::Warn), name, self.draft.warn, change).disabled(busy);
            SettingRow::new(name).description("Asks before a statement changes data here.").control(control)
        });
        v_flex().w_full().gap_3().child(label).children(warn).child(self.scope_field(cx)).into_any_element()
    }

    /// A choice only for a new connection made with a workspace open.
    fn scope_field(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let fixed = if self.draft.saved() {
            Some("Set when the connection was created.")
        } else {
            self.workspace.1.is_empty().then_some("No workspace is open, so the connection is global.")
        };
        if let Some(help) = fixed {
            let word = SCOPES.iter().find(|(scope, _)| *scope == self.draft.scope).map_or("Unknown", |(_, word)| word);
            return FormField::new("Scope", div_text(word, cx)).help(help).into_any_element();
        }
        let pick = |this: &mut Self, scope, window: &mut gpui::Window, cx: &mut Context<Self>| this.edit(Edit::Scope(scope), window, cx);
        let control = self.segmented(Field::Scope, SCOPES, self.draft.scope, pick, cx);
        let help = format!("Global: every workspace. Workspace: only {}.", ui_kit::shown_file_name(&self.workspace.1));
        FormField::new("Scope", control).help(help).error(self.error(Field::Scope)).into_any_element()
    }
}

fn div_text(text: &'static str, cx: &gpui::App) -> gpui::Div {
    let fg = ui_kit::Tokens::of(cx).fg;
    gpui::div().text_size(ui_kit::px(ui_kit::TEXT_BODY)).text_color(fg).child(text)
}
