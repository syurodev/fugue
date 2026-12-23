//! The General pane: the appearance selector over the preferences store, and the banners for a document that is
//! read-only (a newer schema), a read that failed and a write that was refused.

use fugue_store::ThemeMode;
use gpui::prelude::*;
use gpui::{div, AnyElement, Context, ElementId};
use gpui_component::v_flex;
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{delayed, Banner, BannerTone, SectionCard, SegmentedTabs, SettingRow, TabItem, Tokens, TEXT_SM};

use crate::rules::{appearance_enabled, higher_schema_notice};
use crate::view::SettingsView;
use ui_kit::px;

const MODES: [(ThemeMode, &str, &str, Lucide); 3] = [
    (ThemeMode::System, "settings-appearance-system", "System", Lucide::Monitor),
    (ThemeMode::Light, "settings-appearance-light", "Light", Lucide::Sun),
    (ThemeMode::Dark, "settings-appearance-dark", "Dark", Lucide::Moon),
];

impl SettingsView {
    pub(crate) fn general(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = Tokens::of(cx).fg_muted;
        let (mode, enabled, notice, load_error, failure, loading) = {
            let state = self.preferences.read(cx).state();
            (
                state.theme_mode().unwrap_or_default(),
                appearance_enabled(state),
                higher_schema_notice(state),
                state.load_error.clone(),
                state.failure.clone(),
                state.is_loading(),
            )
        };

        let preferences = self.preferences.clone();
        let tabs = SegmentedTabs::new(
            "settings-appearance",
            MODES.map(|(value, id, label, icon)| TabItem::new(value, ElementId::from(id), label).icon(icon).disabled(!enabled)),
            mode,
            move |mode, _, cx| {
                preferences.update(cx, |store, cx| {
                    store.set_theme(*mode, cx);
                });
            },
        );

        let mut column = v_flex().w_full().gap_4();
        if let Some(notice) = notice {
            column = column.child(Banner::new(BannerTone::Warning, notice).title("Read-only"));
        }
        if let Some(message) = load_error {
            let preferences = self.preferences.clone();
            column =
                column.child(Banner::new(BannerTone::Danger, message).action("settings-preferences-retry", "Retry", move |_, _, cx| {
                    preferences.update(cx, |store, cx| store.load(cx));
                }));
        }
        if let Some(message) = failure {
            let preferences = self.preferences.clone();
            column = column.child(Banner::new(BannerTone::Danger, message).action(
                "settings-preferences-dismiss",
                "Dismiss",
                move |_, _, cx| {
                    preferences.update(cx, |store, cx| store.clear_failure(cx));
                },
            ));
        }
        if loading {
            let note = div().text_size(px(TEXT_SM)).text_color(muted).child("Reading the preferences...");
            column = column.child(delayed("settings-preferences-wait", note));
        }
        column
            .child(
                SectionCard::new("Appearance")
                    .icon(Lucide::Palette)
                    .rows([SettingRow::new("Theme").description("Follow the system, or always use light or dark.").control(tabs)]),
            )
            .into_any_element()
    }
}
