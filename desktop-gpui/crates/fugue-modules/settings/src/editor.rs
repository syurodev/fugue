//! The Raw TOML editor of a workspace: the text, Save and Reload, the issues the host found and the reason Save is
//! off. The text of a configuration is held only by the Kit field and, for one send, by the save command.
//!
//! What a replaced configuration does to the field is `rules::editor_sync`: a clean field follows the host, a
//! draft is kept, and only Reload discards a draft. Nothing here asks with a dialog.

use gpui::prelude::*;
use gpui::{div, AnyElement, Context, Window};
use gpui_component::input::{InputEvent, TextareaState};
use gpui_component::{h_flex, v_flex, ActiveTheme as _, Disableable as _};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{labeled_icon_button, textarea, Banner, BannerTone, ButtonKind, ControlSize, Tokens, TEXT_SM};

use crate::rules::{editor_actions, editor_sync, EditorFacts, EditorSync, Fingerprint};
use crate::view::SettingsView;
use fugue_store::WorkspaceConfigOp;
use ui_kit::px;

/// The editor's visible rows; longer text scrolls inside it.
pub(crate) const EDITOR_ROWS: usize = 14;
/// The host may list hundreds of issues; the banner shows the first few and counts the rest.
const MAX_ISSUES_SHOWN: usize = 8;

pub(crate) fn new_editor(window: &mut Window, cx: &mut Context<SettingsView>) -> gpui::Entity<TextareaState> {
    cx.new(|cx| TextareaState::new(window, cx).auto_grow(EDITOR_ROWS, EDITOR_ROWS).placeholder("fugue.toml"))
}

impl SettingsView {
    /// Follows the store's configuration into the field when the host's copy was replaced (see the module doc).
    pub(crate) fn sync_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.config.read(cx).state();
        if state.generation == self.seen_generation {
            if state.detail_error.is_some() {
                self.force_replace = false;
            }
            return;
        }
        self.seen_generation = state.generation;
        let Some(detail) = state.detail.as_ref() else { return };
        let incoming = Fingerprint::of(detail.raw_toml.as_str());
        let other_workspace = self.shown_workspace.as_deref() != Some(detail.id.as_str());
        self.shown_workspace = Some(detail.id.clone());
        let editor = Fingerprint::of(&self.editor.read(cx).value());
        let sync = editor_sync(editor, self.baseline, incoming, self.force_replace || other_workspace);
        self.baseline = incoming;
        self.force_replace = false;
        if sync == EditorSync::Replace {
            let text = self.config.read(cx).state().detail.as_ref().map(|d| d.raw_toml.as_str().to_owned()).unwrap_or_default();
            self.editor.update(cx, |editor, cx| editor.set_value(text, window, cx));
        }
    }

    pub(crate) fn editor_events(&mut self, event: &InputEvent, cx: &mut Context<Self>) {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    }

    pub(crate) fn raw_editor(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = Tokens::of(cx);
        let (muted, warn) = (t.fg_muted, t.tone_warning.fg);
        let text_len = self.editor.read(cx).value().len();
        let (facts, busy, issues, validate_error) = {
            let state = self.config.read(cx).state();
            let facts = EditorFacts {
                has_detail: state.detail.is_some(),
                pending: state.pending().is_some(),
                busy: state.busy.is_some(),
                validating: state.validating,
                selected: state.selected.is_some(),
                text_len,
            };
            (facts, state.busy, state.issues.clone(), state.validate_error.clone())
        };
        let actions = editor_actions(&facts);

        let (save_store, view, editor) = (self.config.clone(), cx.entity(), self.editor.clone());
        let save_label = if busy == Some(WorkspaceConfigOp::Save) { "Saving..." } else { "Save" };
        let save = labeled_icon_button("settings-config-save", save_label, ButtonKind::Primary, Lucide::Save, ControlSize::Default, cx)
            .disabled(!actions.save)
            .on_click(move |_, _, cx| {
                // The text moves into the command; the store keeps none of it.
                let text = editor.read(cx).value().to_string();
                save_store.update(cx, |store, cx| {
                    store.save(text, cx);
                });
            });
        let reload =
            labeled_icon_button("settings-config-reload", "Reload", ButtonKind::Secondary, Lucide::RotateCcw, ControlSize::Default, cx)
                .disabled(!actions.reload)
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| this.reload(cx));
                });

        let mut column = v_flex().w_full().gap_2();
        if let Some(message) = validate_error {
            column = column.child(Banner::new(BannerTone::Danger, message));
        }
        match issues {
            Some(issues) if !issues.is_empty() => {
                let mut lines: Vec<String> = issues
                    .iter()
                    .take(MAX_ISSUES_SHOWN)
                    .map(|i| {
                        let place = if i.key.is_empty() { format!("line {}", i.line) } else { format!("{}, line {}", i.key, i.line) };
                        format!("{place}: {}", i.message)
                    })
                    .collect();
                if issues.len() > MAX_ISSUES_SHOWN {
                    lines.push(format!("and {} more.", issues.len() - MAX_ISSUES_SHOWN));
                }
                column = column.child(Banner::new(BannerTone::Danger, lines.join("\n")).title("The host did not accept this text"));
            }
            Some(_) => column = column.child(Banner::new(BannerTone::Success, "The host accepted this configuration.")),
            None => {}
        }
        column = column.child(textarea(&self.editor, ControlSize::Default).font_family(cx.theme().mono_font_family.clone()));
        if let Some(hint) = actions.hint {
            column = column.child(div().text_size(px(TEXT_SM)).text_color(warn).child(hint));
        }
        column
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .items_center()
                    .child(div().text_size(px(TEXT_SM)).text_color(muted).child(format!("{text_len} bytes")))
                    .child(reload)
                    .child(save),
            )
            .into_any_element()
    }

    /// Reload: read the workspace again and let the field take the host's text, discarding a draft. Refused (nothing
    /// changes) while a write runs, so a refused reload keeps the text.
    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        let selected = {
            let state = self.config.read(cx).state();
            if state.busy.is_some() {
                None
            } else {
                state.selected.clone()
            }
        };
        let Some(id) = selected else { return };
        self.force_replace = true;
        self.config.update(cx, |store, cx| store.select(&id, cx));
    }
}
