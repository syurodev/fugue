//! The policy-confirmation card: a change to `fugue.toml` made outside the app, listed key by key with the old and
//! new value as the store gives them (already escaped, and marked where cut). Confirm follows the store's
//! `can_confirm`; a change that was not shown whole can only be rejected, and the card says so.

use gpui::prelude::*;
use gpui::{div, AnyElement, Context, FontWeight};
use gpui_component::{h_flex, v_flex, ActiveTheme as _, Disableable as _};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{labeled_icon_button, scroll_y, ButtonKind, ControlSize, SectionCard, Tokens, RADIUS_ROW, SCROLL_MAX_LIST, TEXT_SM};

use crate::rules::policy_actions;
use crate::view::SettingsView;
use fugue_store::{PolicyChange, WorkspaceConfigOp};
use ui_kit::px;

const LABEL_W: f32 = 44.0;

fn change_row(change: &PolicyChange, cx: &gpui::App) -> impl IntoElement {
    let t = Tokens::of(cx);
    let mono = cx.theme().mono_font_family.clone();
    let line = |label: &'static str, value: String, color| {
        h_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap_2()
            .child(div().w(px(LABEL_W)).flex_shrink_0().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(label))
            .child(div().flex_1().min_w_0().font_family(mono.clone()).text_size(px(TEXT_SM)).text_color(color).child(value))
    };
    v_flex()
        .w_full()
        .min_w_0()
        .gap_1()
        .p_2()
        .rounded(px(RADIUS_ROW))
        .bg(t.fill_soft)
        .child(
            div()
                .font_family(mono.clone())
                .text_size(px(TEXT_SM))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.fg)
                .child(change.key.clone()),
        )
        .child(line("Before", change.old_value.clone(), t.fg_muted))
        .child(line("After", change.new_value.clone(), t.fg))
}

impl SettingsView {
    /// The card, or nothing when no change waits.
    pub(crate) fn policy_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (shown_hash, shown_whole, can_confirm, idle, busy, truncated, rows) = {
            let state = self.config.read(cx).state();
            let pending = state.pending()?;
            let rows: Vec<AnyElement> = pending.changes.iter().map(|change| change_row(change, cx).into_any_element()).collect();
            (
                pending.hash().to_owned(),
                pending.fully_shown(),
                state.can_confirm(),
                state.busy.is_none(),
                state.busy,
                pending.truncated,
                rows,
            )
        };
        let actions = policy_actions(can_confirm, shown_whole, idle);
        let t = Tokens::of(cx);
        let muted = t.fg_muted;

        // The answers name the change this card drew: if the host's copy is replaced before the click, the store refuses.
        let (confirm_store, reject_store) = (self.config.clone(), self.config.clone());
        let (confirm_hash, reject_hash) = (shown_hash.clone(), shown_hash);
        let confirm_label = if busy == Some(WorkspaceConfigOp::Confirm) { "Confirming..." } else { "Confirm" };
        let reject_label = if busy == Some(WorkspaceConfigOp::Reject) { "Rejecting..." } else { "Reject" };
        let confirm =
            labeled_icon_button("settings-policy-confirm", confirm_label, ButtonKind::Primary, Lucide::Check, ControlSize::Default, cx)
                .disabled(!actions.confirm)
                .on_click(move |_, _, cx| {
                    confirm_store.update(cx, |store, cx| {
                        store.confirm(&confirm_hash, cx);
                    });
                });
        let reject =
            labeled_icon_button("settings-policy-reject", reject_label, ButtonKind::Secondary, Lucide::X, ControlSize::Default, cx)
                .disabled(!actions.reject)
                .on_click(move |_, _, cx| {
                    reject_store.update(cx, |store, cx| {
                        store.reject(&reject_hash, cx);
                    });
                });

        let mut body = v_flex()
            .w_full()
            .gap_2()
            .child(scroll_y("settings-policy-changes", px(SCROLL_MAX_LIST)).child(v_flex().gap_2().children(rows)));
        if truncated {
            body = body.child(div().text_size(px(TEXT_SM)).text_color(muted).child("The host listed more changes than are shown here."));
        }
        if let Some(hint) = actions.hint {
            body = body.child(div().text_size(px(TEXT_SM)).text_color(t.tone_warning.fg).child(hint));
        }
        body = body.child(h_flex().gap_2().justify_end().child(reject).child(confirm));

        Some(
            SectionCard::new("Policy change pending")
                .icon(Lucide::ShieldAlert)
                .description("fugue.toml was changed outside Fugue. Review each change before it takes effect.")
                .child(body)
                .into_any_element(),
        )
    }
}
