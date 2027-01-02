//! The SSH & SSL tab: the tunnel the connection goes through and how it is encrypted.

use fugue_store::{DbRead, DbScope, DbSshChoice, DbSslMode, DbStatus};
use gpui::prelude::*;
use gpui::{AnyElement, Context, SharedString, Window};
use gpui_component::{v_flex, Disableable as _};
use ui_kit::{button, checkbox, field_row, select, shown_file_name, text_input, Banner, BannerTone, ButtonKind, ControlSize, FormField};

use super::inputs::Choice;
use super::Form;
use crate::engines::engine;
use crate::fields::{Edit, Field};
use crate::secret_state::SecretKind;
use crate::words::ssl_help;

/// The rows of the SSH drop-down: none first, then the host's, and the saved one when the host no longer has it.
fn ssh_rows(choices: &[DbSshChoice], chosen: &str) -> Vec<Choice> {
    let mut rows = vec![Choice { value: String::new(), label: "No tunnel, connect directly".into() }];
    for choice in choices {
        let name = shown_file_name(&choice.name);
        let label = if choice.scope == DbScope::Global { name } else { format!("{name} (workspace)") };
        rows.push(Choice { value: choice.id.clone(), label: label.into() });
    }
    if !chosen.is_empty() && !choices.iter().any(|choice| choice.id == chosen) {
        rows.push(Choice { value: chosen.to_owned(), label: "A configuration that is not listed".into() });
    }
    rows
}

impl Form {
    /// Gives the drop-down the rows there are now, when they changed.
    pub(super) fn sync_ssh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let read = self.store.read(cx).state().ssh_choices(&self.workspace.0);
        let rows = ssh_rows(read.and_then(DbRead::value).map_or(&[], Vec::as_slice), &self.draft.ssh_config_id);
        let chosen = self.draft.ssh_config_id.clone();
        if rows == self.inputs.ssh_rows && self.inputs.ssh.read(cx).selected_value() == Some(&chosen) {
            return;
        }
        self.inputs.ssh_rows.clone_from(&rows);
        self.inputs.ssh.clone().update(cx, |select, cx| {
            select.set_items(rows, window, cx);
            select.set_selected_value(&chosen, window, cx);
        });
    }

    pub(super) fn security(&mut self, stacked: bool, cx: &mut Context<Self>) -> AnyElement {
        let row = engine(self.draft.engine);
        let column = v_flex().w_full().gap_3().child(self.tunnel(cx));
        if !row.ssl {
            return column.into_any_element();
        }
        let (busy, off) = (self.draft.saving, self.draft.ssl_mode == DbSslMode::Disable);
        let mode = select(&self.inputs.ssl, ControlSize::Default).accessibility_label("SSL Mode").disabled(busy);
        // What saving with SSL off would take away is said before it does.
        let takes = off && (!self.base.cert_path.is_empty() || !self.base.ca_path.is_empty() || self.base.has_key_password);
        let help =
            if takes { "No encryption. Saving removes the certificate files and the key password." } else { ssl_help(self.draft.ssl_mode) };
        let mode = FormField::new("SSL Mode", mode).help(help).filled_by_agent(self.marked(Field::SslMode));
        let column = column.child(self.at(Field::SslMode, mode));
        if off {
            return column.into_any_element();
        }
        let column = column.child(self.at(Field::CaPath, self.inputs.ca.clone()));
        if !row.client_cert {
            return column.into_any_element();
        }
        let cert = self.at(Field::CertPath, self.inputs.cert.clone());
        let key = self.at(Field::KeyPath, self.inputs.key.clone());
        column.child(field_row(stacked, [(0.5, cert), (0.5, key)])).children(self.key_password(cx)).into_any_element()
    }

    /// The key's password, where the connection takes one.
    fn key_password(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.draft.takes_key_password() {
            return None;
        }
        let busy = self.draft.saving;
        let input = text_input(&self.inputs.key_password, ControlSize::Default).aria_label("Client Key Password").disabled(busy);
        let words = self.words_of(SecretKind::KeyPassword);
        let field = FormField::new("Client Key Password", input).error(words.error.or_else(|| self.error(Field::KeyPassword)));
        let field = match words.help {
            Some(help) => field.help(help),
            None => field,
        };
        let field = self.dismissable(field, words.dismiss, SecretKind::KeyPassword, cx);
        let remove = (self.draft.saved() && self.draft.has_key_password && !self.agent.dropped.1).then(|| {
            let form = cx.entity().downgrade();
            let change = move |on: bool, window: &mut Window, cx: &mut gpui::App| {
                form.update(cx, |form, cx| {
                    if on {
                        form.empty_secret(SecretKind::KeyPassword, window, cx);
                    }
                    form.edit(Edit::ClearKeyPassword(on), window, cx);
                })
                .ok();
            };
            let label = "Remove the Stored Key Password";
            checkbox("database-clear-key-password", label, self.draft.clear_key_password, ControlSize::Compact, change).disabled(busy)
        });
        let field = v_flex().w_full().gap_1().child(self.at(Field::KeyPassword, field));
        let field = field.children(self.secret_note("database-key-secret-note", "key password", cx));
        Some(v_flex().w_full().gap_3().child(field).children(remove).into_any_element())
    }

    fn tunnel(&self, cx: &mut Context<Self>) -> AnyElement {
        let read = self.store.read(cx).state().ssh_choices(&self.workspace.0);
        let failed = read.and_then(|read| match read.status() {
            DbStatus::Failed(failure) => Some(SharedString::from(failure.message)),
            _ => None,
        });
        let none_yet = read.and_then(DbRead::value).is_some_and(Vec::is_empty);
        let drop_down = select(&self.inputs.ssh, ControlSize::Default).accessibility_label("SSH Tunnel").disabled(self.draft.saving);
        let help = if none_yet {
            "There is no SSH configuration yet."
        } else if self.draft.ssh_config_id.is_empty() {
            "Choose an SSH server to reach a database that is not open to this machine."
        } else {
            "The connection goes through this SSH server to reach the database."
        };
        let field = FormField::new("SSH Tunnel", drop_down).help(help).error(self.error(Field::SshConfig));
        let field = self.at(Field::SshConfig, field.filled_by_agent(self.marked(Field::SshConfig)));
        let retry = button("database-ssh-retry", "Retry", ButtonKind::Secondary, ControlSize::Compact)
            .on_click(cx.listener(|this, _, _, cx| this.retry_reads(cx)));
        let banner = failed.map(|message| Banner::new(BannerTone::Danger, message).title("SSH configurations").trailing(retry));
        v_flex().w_full().gap_2().child(field).children(banner).into_any_element()
    }
}
