//! The Workspaces pane: the workspace selector, the `config_error` banner, the policy-confirmation card and the
//! Effective / Raw TOML tabs of the chosen workspace.

use fugue_store::WorkspaceSummary;
use gpui::prelude::*;
use gpui::{div, AnyElement, Context, SharedString, Window};
use gpui_component::searchable_list::SearchableListItem;
use gpui_component::select::SelectState;
use gpui_component::v_flex;
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{
    delayed, panel_card, select, Banner, BannerTone, ControlSize, EmptyState, SegmentedTabs, SettingRow, TabItem, Tokens, TEXT_SM,
};

use crate::view::SettingsView;
use ui_kit::px;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConfigTab {
    Effective,
    Raw,
}

/// One entry of the workspace selector: the id is the value, the name is what is read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WorkspaceChoice {
    pub id: String,
    pub name: SharedString,
}

impl SearchableListItem for WorkspaceChoice {
    type Value = String;

    fn title(&self) -> SharedString {
        self.name.clone()
    }

    fn value(&self) -> &String {
        &self.id
    }
}

impl WorkspaceChoice {
    fn of(summary: &WorkspaceSummary) -> Self {
        let name = if summary.name.is_empty() { summary.id.clone() } else { summary.name.clone() };
        Self { id: summary.id.clone(), name: name.into() }
    }
}

impl SettingsView {
    /// Puts the store's workspace list into the selector when it changed, and shows the chosen one.
    pub(crate) fn sync_workspaces(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (choices, selected): (Vec<WorkspaceChoice>, Option<String>) = {
            let state = self.config.read(cx).state();
            (state.workspaces.iter().map(WorkspaceChoice::of).collect(), state.selected.clone())
        };
        if choices != self.choices {
            self.choices.clone_from(&choices);
            self.select.update(cx, |select, cx| select.set_items(choices, window, cx));
        }
        if let Some(id) = selected {
            let shown = self.select.read(cx).selected_value().cloned();
            if shown.as_deref() != Some(id.as_str()) {
                self.select.update(cx, |select, cx| select.set_selected_value(&id, window, cx));
            }
        }
    }

    pub(crate) fn workspaces(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let muted = Tokens::of(cx).fg_muted;
        let (list_loaded, list_error, empty, selected, detail_error, config_error, failure, has_detail) = {
            let state = self.config.read(cx).state();
            (
                state.list_loaded,
                state.list_error.clone(),
                state.workspaces.is_empty(),
                state.selected.clone(),
                state.detail_error.clone(),
                state.detail.as_ref().and_then(|d| d.config_error.clone()),
                state.failure.clone(),
                state.detail.is_some(),
            )
        };
        let mut column = v_flex().w_full().gap_4();

        if let Some(message) = list_error {
            let config = self.config.clone();
            return column
                .child(Banner::new(BannerTone::Danger, message).action("settings-workspaces-retry", "Retry", move |_, _, cx| {
                    config.update(cx, |store, cx| store.open(cx));
                }))
                .into_any_element();
        }
        if !list_loaded {
            let note = div().text_size(px(TEXT_SM)).text_color(muted).child("Reading the workspaces...");
            return column.child(delayed("settings-workspaces-wait", note)).into_any_element();
        }
        if empty {
            return column
                .child(EmptyState::new(Lucide::FolderCog, "No workspaces").description("Add a workspace to configure it here."))
                .into_any_element();
        }

        let selector = SettingRow::new("Workspace")
            .icon(Lucide::Folder)
            .description("Each workspace has its own fugue.toml.")
            .control(select(&self.select, ControlSize::Default).w(px(240.0)));
        column = column.child(panel_card(cx).child(selector));

        if let Some(message) = detail_error {
            let (config, id) = (self.config.clone(), selected.clone());
            let banner = Banner::new(BannerTone::Danger, message);
            column = column.child(match id {
                Some(id) => banner.action("settings-workspace-retry", "Retry", move |_, _, cx| {
                    config.update(cx, |store, cx| store.select(&id, cx));
                }),
                None => banner,
            });
        }
        if let Some(error) = config_error {
            let place = match (error.key.is_empty(), error.line) {
                (false, 0) => format!("key {}", error.key),
                (false, line) => format!("key {}, line {line}, column {}", error.key, error.column),
                (true, line) => format!("line {line}, column {}", error.column),
            };
            column = column.child(
                Banner::new(
                    BannerTone::Warning,
                    format!("The stored configuration does not load ({place}). Fix it in the Raw TOML editor."),
                )
                .icon(Lucide::TriangleAlert)
                .title("Configuration error"),
            );
        }
        if let Some(failure) = failure {
            let config = self.config.clone();
            column = column.child(Banner::new(BannerTone::Danger, failure.message).action(
                "settings-config-dismiss",
                "Dismiss",
                move |_, _, cx| {
                    config.update(cx, |store, cx| store.clear_failure(cx));
                },
            ));
        }
        if let Some(card) = self.policy_card(cx) {
            column = column.child(card);
        }
        if has_detail {
            column = column.child(self.config_tabs(cx));
        } else if selected.is_some() {
            let note = div().text_size(px(TEXT_SM)).text_color(muted).child("Reading the configuration...");
            column = column.child(delayed("settings-configuration-wait", note));
        }
        column.into_any_element()
    }

    fn config_tabs(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity();
        let tabs = SegmentedTabs::new(
            "settings-config-tabs",
            [
                TabItem::new(ConfigTab::Effective, "settings-tab-effective", "Effective").icon(Lucide::Eye),
                TabItem::new(ConfigTab::Raw, "settings-tab-raw", "Raw TOML").icon(Lucide::FileCode),
            ],
            self.tab,
            move |tab, _, cx| {
                let tab = *tab;
                view.update(cx, |this, cx| {
                    this.tab = tab;
                    cx.notify();
                });
            },
        );
        let body = match self.tab {
            ConfigTab::Effective => self.effective_view(cx),
            ConfigTab::Raw => self.raw_editor(cx),
        };
        v_flex().w_full().gap_3().child(div().flex().child(tabs)).child(body).into_any_element()
    }
}

/// The selector's state type.
pub(crate) type WorkspaceSelect = SelectState<Vec<WorkspaceChoice>>;
