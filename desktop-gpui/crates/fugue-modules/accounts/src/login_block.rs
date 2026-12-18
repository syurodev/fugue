//! The sign-in block inside a card (DA-E18). For a vendor that takes a pasted code it shows a masked field
//! and Submit from the moment the login starts. CLI output is plain, untrusted text; each public `https:`
//! address in it is a button that opens it on a click, never on its own.
//!
//! The code lives in the Kit input only until Submit: it is handed to the store, the field is emptied at
//! once, and the field is masked so the text is never drawn.

use fugue_kit::{lucide, pill, Tokens, ICON_SM};
use fugue_store::{LoginEntry, LOGIN_STATE_NEEDS_TERMINAL};
use gpui::prelude::*;
use gpui::{div, px, AnyElement, Context, Entity, SharedString, Window};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit_assets::IconName as Lucide;

use crate::chip::ChipTone;
use crate::login_text::login_state_presentation;
use crate::login_urls::{extract_login_urls, safe_https_target};
use crate::vendor::{
    login_code_guidance, login_code_sent_label, login_link_label, login_scope_note, terminal_login_command, vendor_accepts_code,
};
use crate::view::AccountsView;

impl AccountsView {
    /// The masked code field of a vendor, made the first time its login block is drawn.
    fn code_input(&mut self, vendor: &str, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if let Some(input) = self.codes.get(vendor) {
            return input.clone();
        }
        let input = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("Paste code here…"));
        let owner = vendor.to_owned();
        let submit = cx.subscribe_in(&input, window, move |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit_code(&owner, window, cx);
            }
        });
        self.subscriptions.push(submit);
        self.codes.insert(vendor.to_owned(), input.clone());
        input
    }

    /// Hands the typed code to the store and empties the field when it was sent.
    fn submit_code(&mut self, vendor: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.codes.get(vendor).cloned() else { return };
        let code = input.read(cx).value().to_string();
        if self.store.update(cx, |store, cx| store.submit_code(vendor, code, cx)) {
            self.clear_code(vendor, window, cx);
        }
    }

    fn open_url(&mut self, url: &str, cx: &mut Context<Self>) {
        match safe_https_target(url) {
            Ok(target) => {
                self.url_error = None;
                cx.open_url(&target);
            }
            Err(error) => self.url_error = Some(error.into()),
        }
        cx.notify();
    }

    pub(crate) fn login_block(&mut self, vendor: &str, login: &LoginEntry, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = Tokens::of(cx);
        let (fg, muted, subtle, border, canvas) = (t.fg, t.fg_muted, t.fg_subtle, t.border_subtle, t.canvas_bg);
        let tones = [t.tone_neutral, t.tone_info, t.tone_success, t.tone_warning, t.tone_danger];
        let active = login.is_active();
        let accepts_code = vendor_accepts_code(vendor);
        let presented = login_state_presentation(vendor, login);
        let tone = tones[match presented.badge_tone {
            ChipTone::Neutral => 0,
            ChipTone::Info => 1,
            ChipTone::Success => 2,
            ChipTone::Warning => 3,
            ChipTone::Danger => 4,
        }];
        let urls = extract_login_urls(&login.prompt);

        let dismiss = (!active).then(|| {
            let v = vendor.to_owned();
            Button::new(SharedString::from(format!("dismiss-{vendor}")))
                .ghost()
                .small()
                .label("Dismiss")
                .on_click(cx.listener(move |this, _, _, cx| this.store.update(cx, |s, cx| s.dismiss_login(&v, cx))))
        });
        let status = h_flex()
            .w_full()
            .justify_between()
            .items_center()
            .gap_2()
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .child(pill(presented.badge_text, tone.bg, tone.fg, cx))
                    .child(div().min_w_0().text_size(px(12.0)).text_color(fg).child(presented.summary)),
            )
            .children(dismiss);

        let mut block = v_flex().w_full().gap_2().pt_2().border_t_1().border_color(border).child(status);
        if login.state == LOGIN_STATE_NEEDS_TERMINAL {
            block = block.child(
                div()
                    .font_family("JetBrains Mono")
                    .text_size(px(12.0))
                    .text_color(fg)
                    .child(format!("Terminal command: {}", terminal_login_command(vendor))),
            );
        }
        if active && accepts_code {
            let input = self.code_input(vendor, window, cx);
            let empty = input.read(cx).value().trim().is_empty();
            let v = vendor.to_owned();
            let scope = login_scope_note(vendor);
            let submit = Button::new(SharedString::from(format!("submit-{vendor}")))
                .primary()
                .label("Submit")
                .loading(login.submitting_code)
                .disabled(login.login_id.is_empty() || empty || login.submitting_code)
                .on_click(cx.listener(move |this, _, window, cx| this.submit_code(&v, window, cx)));
            block = block.child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(div().text_size(px(12.0)).text_color(fg).child(login_code_guidance(vendor)))
                    .children((!scope.is_empty()).then(|| div().text_size(px(12.0)).text_color(muted).child(scope)))
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_center()
                            .child(div().flex_1().min_w_0().child(Input::new(&input).disabled(login.submitting_code)))
                            .child(submit),
                    )
                    .children(
                        (!login.code_error.is_empty())
                            .then(|| div().text_size(px(12.0)).text_color(tones[4].fg).child(login.code_error.clone())),
                    )
                    .children(login.code_sent.then(|| div().text_size(px(12.0)).text_color(muted).child(login_code_sent_label(vendor)))),
            );
        }
        if !login.prompt.is_empty() {
            block = block.child(
                v_flex()
                    .w_full()
                    .gap(px(2.0))
                    .child(div().text_size(px(11.0)).text_color(subtle).child("CLI output (untrusted plain text):"))
                    .child(
                        div()
                            .id(SharedString::from(format!("cli-output-{vendor}")))
                            .w_full()
                            .max_h(px(160.0))
                            .overflow_y_scroll()
                            .p_2()
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(border)
                            .bg(canvas)
                            .font_family("JetBrains Mono")
                            .text_size(px(12.0))
                            .text_color(fg)
                            .child(login.prompt.clone()),
                    ),
            );
        }
        if !urls.is_empty() {
            let many = urls.len() > 1;
            block = block.child(h_flex().w_full().flex_wrap().gap_1().children(urls.into_iter().enumerate().map(|(i, item)| {
                let base = login_link_label(vendor);
                let label = if many { format!("{base} · {}", item.hostname) } else { base.to_owned() };
                let target = item.url.clone();
                Button::new(SharedString::from(format!("open-{vendor}-{i}")))
                    .secondary()
                    .small()
                    .icon(lucide(Lucide::ExternalLink, ICON_SM, cx))
                    .label(label)
                    .tooltip(format!("Opens {} in browser", item.hostname))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_url(&target, cx)))
            })));
        }
        block.into_any_element()
    }
}
