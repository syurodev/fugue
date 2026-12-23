//! The Effective view of a workspace: the merged configuration as rows (key, value, tier it came from), read-only.
//! The store bounds the rows and each text; the view draws at most `MAX_SHOWN` of them and says so.

use fugue_store::{EffectiveRow, Tier};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context};
use gpui_component::{h_flex, v_flex, ActiveTheme as _};
use ui_kit::{delayed, pill, scroll_y, Banner, BannerTone, Tokens, RADIUS_ROW, TEXT_SM};

use crate::view::SettingsView;
use ui_kit::px;

/// The most rows drawn at once: the list is not virtualised, so it is capped.
const MAX_SHOWN: usize = 400;
const LIST_MAX_H: f32 = 340.0;
const TIER_W: f32 = 76.0;

fn row(row: &EffectiveRow, cx: &App) -> impl IntoElement {
    let t = Tokens::of(cx);
    let tone = match row.tier {
        Tier::Workspace => t.tone_info,
        Tier::Session => t.tone_success,
        Tier::Unknown => t.tone_warning,
        Tier::Default | Tier::Global => t.tone_neutral,
    };
    let mono = cx.theme().mono_font_family.clone();
    h_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap_3()
        .px_2()
        .py_1()
        .rounded(px(RADIUS_ROW))
        .child(div().w(px(TIER_W)).flex_shrink_0().child(pill(row.tier.label(), tone.bg, tone.fg, cx)))
        .child(div().flex_1().min_w_0().font_family(mono.clone()).text_size(px(TEXT_SM)).text_color(t.fg).child(row.key.clone()))
        .child(div().flex_1().min_w_0().font_family(mono).text_size(px(TEXT_SM)).text_color(t.fg_muted).child(row.value.clone()))
}

impl SettingsView {
    pub(crate) fn effective_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = Tokens::of(cx).fg_muted;
        let state = self.config.read(cx).state();
        if let Some(error) = &state.effective_error {
            return Banner::new(BannerTone::Danger, error.clone()).into_any_element();
        }
        let Some(effective) = &state.effective else {
            let note = div().text_size(px(TEXT_SM)).text_color(muted).child("Reading the effective configuration...");
            return delayed("settings-effective-wait", note).into_any_element();
        };
        if effective.rows.is_empty() {
            return div().text_size(px(TEXT_SM)).text_color(muted).child("This workspace has no settings.").into_any_element();
        }
        let cut = effective.truncated || effective.rows.len() > MAX_SHOWN;
        let rows: Vec<AnyElement> = effective.rows.iter().take(MAX_SHOWN).map(|r| row(r, cx).into_any_element()).collect();
        let mut column = v_flex().w_full().gap_2().child(scroll_y("settings-effective", px(LIST_MAX_H)).child(v_flex().children(rows)));
        if cut {
            column = column
                .child(div().text_size(px(TEXT_SM)).text_color(muted).child(format!("Only the first {MAX_SHOWN} settings are shown.")));
        }
        column.into_any_element()
    }
}
