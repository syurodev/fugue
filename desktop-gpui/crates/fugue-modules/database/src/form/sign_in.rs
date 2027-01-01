//! The rest of the General tab: sign-in and password, the comment, and the environment and scope.

use fugue_store::DbAuth;
use gpui::prelude::*;
use gpui::{AnyElement, Context};
use gpui_component::v_flex;
use ui_kit::{checkbox, field_row, select, switch, text_input, textarea, ControlSize, FormField, SettingRow};

use super::Form;
use crate::fields::{Edit, Field};
use crate::words::{is_prod_like, save_mode_help, SAVE_MODES, SCOPES, SIGN_INS};

/// Said of a stored secret that the shown settings leave behind.
pub(super) const STORED_LEFT: &str = "The stored password is not used after a change of server, user, tunnel or SSL. Type it.";
const URL_PASSWORD_LOST: &str = "The password of the URL is not used after a change of server, tunnel or SSL. Type it.";

impl Form {
    pub(super) fn sign_in(&mut self, stacked: bool, cx: &mut Context<Self>) -> AnyElement {
        let pick = |this: &mut Self, auth, window: &mut gpui::Window, cx: &mut Context<Self>| {
            this.edit(Edit::SignIn(auth), cx);
            if auth == DbAuth::NoAuth {
                this.empty_secrets(window, cx);
            }
        };
        let how = FormField::new("Sign-In", self.segmented(Field::SignIn, SIGN_INS, self.draft.sign_in, pick, cx));
        let column = v_flex().w_full().gap_3().child(how);
        if self.draft.sign_in != DbAuth::UserPassword {
            return column.into_any_element();
        }
        let user = self
            .text_field("User", &self.inputs.user.clone(), Field::User, cx)
            .help("Agents read through this user. Give it a read-only database role.")
            .into_any_element();
        let stored = self.draft.has_password && !self.draft.clear_password && !self.draft.password_typed && self.draft.held.is_none();
        let left = stored && !self.draft.keeps_stored(&self.base);
        let lost = (self.draft.held_lost && !self.draft.password_typed).then_some(URL_PASSWORD_LOST);
        let lost = lost.or(left.then_some(STORED_LEFT));
        let input = text_input(&self.inputs.password, ControlSize::Default).aria_label("Password").disabled(self.draft.clear_password);
        let password = FormField::new("Password", input).error(lost);
        let password = match &self.draft.held {
            Some(_) if !self.draft.password_typed => password.help("The password of the URL will be used."),
            None if stored && !left => password.help("Leave empty to keep the stored password."),
            // A copy comes without one, and so does a save the host could not keep one for.
            None if self.draft.saved() && !self.draft.has_password && !self.draft.password_typed => {
                password.help("No password is stored for this connection.")
            }
            _ => password,
        };
        let remove = (self.draft.saved() && self.draft.has_password).then(|| {
            let form = cx.entity().downgrade();
            let change = move |on: bool, window: &mut gpui::Window, cx: &mut gpui::App| {
                form.update(cx, |form, cx| {
                    if on {
                        form.empty_secrets(window, cx);
                    }
                    form.edit(Edit::ClearPassword(on), cx);
                    form.sync_selects(window, cx);
                })
                .ok();
            };
            checkbox("database-clear-password", "Remove the Stored Password", self.draft.clear_password, ControlSize::Compact, change)
        });
        let pick = |this: &mut Self, mode, _: &mut gpui::Window, cx: &mut Context<Self>| this.edit(Edit::SaveMode(mode), cx);
        let keep = self.segmented(Field::SaveMode, SAVE_MODES, self.draft.save_mode, pick, cx);
        column
            .child(field_row(stacked, [(0.5, user), (0.5, password.into_any_element())]))
            .children(remove)
            .child(FormField::new("Keep the Password", keep).help(save_mode_help(self.draft.save_mode)))
            .into_any_element()
    }

    pub(super) fn comment_field(&self, cx: &gpui::App) -> AnyElement {
        let area = textarea(&self.inputs.comment, ControlSize::Default).aria_label("Comment");
        FormField::new("Comment", area).error(self.error(Field::Comment, cx)).into_any_element()
    }

    /// The label, the warning that goes with a production one, and where the connection is seen.
    pub(super) fn environment(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let error = self.error(Field::EnvLabel, cx);
        let drop_down =
            select(&self.inputs.env, ControlSize::Default).placeholder("Choose a label\u{2026}").accessibility_label("Environment");
        let custom = self.custom_label.then(|| text_input(&self.inputs.custom_label, ControlSize::Default).aria_label("Custom Label"));
        let control = v_flex().w_full().gap_2().child(drop_down).children(custom);
        let label = FormField::new("Environment", control).error(error).help("prod and custom labels count as production.");
        let warn = (!self.draft.env_label.is_empty() && is_prod_like(&self.draft.env_label)).then(|| {
            let form = cx.entity().downgrade();
            let change = move |on: bool, _: &mut gpui::Window, cx: &mut gpui::App| {
                form.update(cx, |form, cx| form.edit(Edit::Warn(on), cx)).ok();
            };
            let name = "Warn Before Writes";
            SettingRow::new(name).description("Asks before a statement changes data here.").control(switch(
                "database-warn",
                name,
                self.draft.warn,
                change,
            ))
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
        let pick = |this: &mut Self, scope, _: &mut gpui::Window, cx: &mut Context<Self>| this.edit(Edit::Scope(scope), cx);
        let control = self.segmented(Field::Scope, SCOPES, self.draft.scope, pick, cx);
        let help = format!("Global: every workspace. Workspace: only {}.", ui_kit::shown_file_name(&self.workspace.1));
        FormField::new("Scope", control).help(help).error(self.error(Field::Scope, cx)).into_any_element()
    }
}

fn div_text(text: &'static str, cx: &gpui::App) -> gpui::Div {
    let fg = ui_kit::Tokens::of(cx).fg;
    gpui::div().text_size(ui_kit::px(ui_kit::TEXT_BODY)).text_color(fg).child(text)
}
