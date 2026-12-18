//! One vendor's card (desktop-app §5.5, DA-E14, DA-E18, DA-E23): a title, exactly one login chip, the
//! muted `checked <age>`, at most one contextual button, then a hint or the quota rows, then the sign-in
//! block while a login runs or reports.

use fugue_kit::{panel_card, pill, pill_with_icon, Tokens};
use fugue_store::{Account, Clock, LoginEntry};
use gpui::prelude::*;
use gpui::{div, px, AnyElement, App, Context, FontWeight, SharedString, Window};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{h_flex, v_flex, Sizable as _};
use gpui_kit_assets::IconName as Lucide;

use crate::chip::{account_login_chip, checked_label, extra_accounts_note, ChipTone, LoginChip};
use crate::login_text::{should_show_login_section, sign_in_button_label};
use crate::vendor::vendor_display_name;
use crate::view::AccountsView;

fn chip_view(chip: &LoginChip, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let tone = match chip.tone {
        ChipTone::Neutral => t.tone_neutral,
        ChipTone::Info => t.tone_info,
        ChipTone::Success => t.tone_success,
        ChipTone::Warning => t.tone_warning,
        ChipTone::Danger => t.tone_danger,
    };
    let text: SharedString = chip.text.clone().into();
    if chip.check_icon {
        pill_with_icon(text, Lucide::Check, tone.bg, tone.fg, cx).into_any_element()
    } else {
        pill(text, tone.bg, tone.fg, cx).into_any_element()
    }
}

impl AccountsView {
    #[allow(
        clippy::too_many_arguments,
        reason = "the card needs the account, its login, the clock and the three busy flags; a struct would only rename them"
    )]
    pub(crate) fn card(
        &mut self,
        account: &Account,
        login: Option<&LoginEntry>,
        clock: &Clock,
        checking: bool,
        checking_vendor: bool,
        has_list_error: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = Tokens::of(cx);
        let (fg, muted) = (t.fg, t.fg_muted);
        let vendor = account.vendor.clone();
        let chip = account_login_chip(account, clock, checking, has_list_error);
        let checked = checked_label(account, clock.now_ms);
        let note = extra_accounts_note(account);
        let login_active = login.is_some_and(LoginEntry::is_active);

        let action: Option<AnyElement> = if login_active {
            let v = vendor.clone();
            Some(
                Button::new(SharedString::from(format!("cancel-{vendor}")))
                    .danger()
                    .small()
                    .label("Cancel")
                    .loading(login.is_some_and(|l| l.cancelling))
                    .on_click(cx.listener(move |this, _, _, cx| this.store.update(cx, |s, cx| s.cancel_login(&v, cx))))
                    .into_any_element(),
            )
        } else if chip.retry {
            let v = vendor.clone();
            Some(
                Button::new(SharedString::from(format!("retry-{vendor}")))
                    .secondary()
                    .small()
                    .label("Retry")
                    .loading(checking_vendor)
                    .on_click(cx.listener(move |this, _, _, cx| this.store.update(cx, |s, cx| s.retry_vendor(&v, cx))))
                    .into_any_element(),
            )
        } else if chip.sign_in {
            let v = vendor.clone();
            Some(
                Button::new(SharedString::from(format!("signin-{vendor}")))
                    .secondary()
                    .small()
                    .label(sign_in_button_label(login))
                    .on_click(cx.listener(move |this, _, _, cx| this.store.update(cx, |s, cx| s.start_login(&v, cx))))
                    .into_any_element(),
            )
        } else {
            None
        };

        let header = h_flex()
            .w_full()
            .justify_between()
            .items_center()
            .gap_2()
            .child(
                h_flex()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .child(vendor_display_name(&vendor).to_owned()),
                    )
                    .child(chip_view(&chip, cx)),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_2()
                    .items_center()
                    .children((!checked.is_empty()).then(|| div().text_size(px(12.0)).text_color(muted).child(checked)))
                    .children(action),
            );

        let body: AnyElement = if chip.hint.is_empty() {
            Self::quota_rows(account, clock, cx)
        } else {
            div().text_size(px(12.0)).text_color(muted).child(chip.hint.clone()).into_any_element()
        };
        let login_block = login.filter(|_| should_show_login_section(login)).map(|l| self.login_block(&vendor, l, window, cx));

        panel_card(cx)
            .child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(header)
                    .child(body)
                    .children((!note.is_empty()).then(|| div().text_size(px(12.0)).text_color(muted).child(note)))
                    .children(login_block),
            )
            .into_any_element()
    }
}
