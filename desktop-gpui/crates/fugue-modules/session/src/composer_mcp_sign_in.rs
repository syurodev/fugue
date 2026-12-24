//! The sign-in to one MCP server, inside the MCP panel (FUG-581). The page opens only on the user's click, after the host
//! it goes to is shown, and only when the client's check passed it. The pasted callback address carries an authorization
//! code: it is typed masked, sent once and dropped.

use gpui::prelude::*;
use gpui::{div, Context, Div, Window};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{ltr, McpWrite};
use ui_kit::{
    button, labeled_icon_button, px, text_input, ButtonKind, ControlSize, Level, Tokens, CONTROL_H, PANEL_INSET, TEXT_BODY, TEXT_SM,
};

use crate::composer::Composer;
use crate::composer_panels::Kind;

const GAP: f32 = 8.0;
const PANEL_PAD: f32 = PANEL_INSET;
const TEXT_H: f32 = 40.0;
const HOST_H: f32 = 20.0;
/// Fewer than fit one line of the panel, so that the estimate of a wrapped host is never short.
const HOST_LINE_CHARS: usize = 44;

struct Flow {
    server: String,
    link: Option<Result<(String, String), &'static str>>,
    callback_expected: bool,
}

impl Composer {
    /// Back to the list; the sign-in stays under way and its row offers Continue.
    pub(crate) fn leave_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.status.signing_in = false;
        self.status.callback = None;
        self.store.update(cx, |store, cx| store.mcp_leave_sign_in(cx));
        window.focus(&self.panels.pop(Kind::Mcp).focus, cx);
        cx.notify();
    }

    fn submit_callback(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((input, _)) = &self.status.callback else { return };
        if input.read(cx).is_composing() {
            return;
        }
        let text = input.read(cx).value().to_string();
        if !self.panel_open(Kind::Mcp) || text.trim().is_empty() || self.store.read(cx).controls().busy().is_some() {
            return;
        }
        // The field goes, with what it holds; a new empty one is made if it is still asked for.
        self.status.callback = None;
        window.focus(&self.panels.pop(Kind::Mcp).focus, cx);
        self.mcp_act(cx, |store, cx| store.mcp_submit_callback(text, cx));
    }

    /// The sign-in's height and content; `None` when no sign-in is under way or being started.
    pub(crate) fn sign_in_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<(f32, Div)> {
        let controls = self.store.read(cx).controls();
        let busy = controls.busy().map(|(name, op)| (name.to_owned(), op));
        let notice = controls.notice().map(str::to_owned);
        let flow = controls.sign_in().map(|s| Flow {
            server: s.server.clone(),
            link: s.link.as_ref().map(|l| l.as_ref().map(|l| (l.url.clone(), l.host.clone())).map_err(|why| *why)),
            callback_expected: s.callback_expected,
        });
        let starting = busy.as_ref().filter(|(_, op)| *op == McpWrite::SignIn).map(|(name, _)| name.clone());
        let Some(server) = flow.as_ref().map(|f| f.server.clone()).or(starting) else {
            self.status.signing_in = false;
            self.status.callback = None;
            return None;
        };
        let t = Tokens::of(cx).clone();
        let title = format!("Sign in to {}", ltr(&server));
        let line = |text: String, color| div().flex_shrink_0().text_size(px(TEXT_SM)).text_color(color).child(text);
        let mut natural = 2.0 * PANEL_PAD + 2.0 * CONTROL_H + 2.0 * GAP + 2.0;
        let heading = div().flex_shrink_0().truncate().text_size(px(TEXT_BODY)).text_color(t.fg).child(title);
        let mut body = v_flex().id("composer-mcp-sign-in").flex_1().min_h_0().overflow_y_scroll().gap(px(GAP));
        if let Some(notice) = notice {
            natural += TEXT_H + GAP;
            body = body.child(line(ltr(&notice).to_string(), t.level(Level::Danger)));
        }
        let mut can_submit = false;
        match &flow {
            None => {
                natural += TEXT_H + GAP;
                body = body.child(line("Asking the server for its sign-in page…".into(), t.fg_muted));
            }
            Some(flow) => {
                if flow.link.is_some() {
                    let how = if flow.callback_expected {
                        "Open the sign-in page, approve access, then paste the address you land on."
                    } else {
                        "Open the sign-in page and finish in your browser."
                    };
                    natural += TEXT_H + GAP;
                    body = body.child(line(how.into(), t.fg_muted));
                }
                match &flow.link {
                    None => {
                        natural += HOST_H + GAP;
                        body = body.child(line("The server gave no sign-in page.".into(), t.fg_muted));
                    }
                    Some(Err(why)) => {
                        natural += TEXT_H + GAP;
                        body = body.child(line((*why).to_owned(), t.level(Level::Danger)));
                    }
                    Some(Ok((url, host))) => {
                        // Never cut short: the end of a host is what names it.
                        let opens = format!("Opens {}", ltr(host));
                        natural += opens.chars().count().div_ceil(HOST_LINE_CHARS) as f32 * HOST_H + CONTROL_H + 2.0 * GAP;
                        body = body.child(line(opens, t.fg));
                        let url = url.clone();
                        let open = labeled_icon_button(
                            "composer-mcp-open",
                            "Open sign-in page",
                            ButtonKind::Primary,
                            Lucide::ExternalLink,
                            ControlSize::Default,
                            cx,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.panel_open(Kind::Mcp) {
                                cx.open_url(&url);
                            }
                        }));
                        body = body.child(h_flex().flex_shrink_0().child(open));
                    }
                }
                if flow.callback_expected {
                    can_submit = true;
                    natural += CONTROL_H + GAP;
                    let input = self.callback_field(window, cx);
                    body = body.child(div().flex_shrink_0().child(text_input(&input, ControlSize::Default)));
                }
            }
        }
        if !can_submit {
            self.status.callback = None;
        }
        let back = button("composer-mcp-back", "Back", ButtonKind::Ghost, ControlSize::Default)
            .on_click(cx.listener(|this, _, window, cx| this.leave_sign_in(window, cx)));
        let cancel = flow.is_some().then(|| {
            button("composer-mcp-cancel", "Cancel sign-in", ButtonKind::Secondary, ControlSize::Default).on_click(cx.listener(
                |this, _, window, cx| {
                    this.mcp_act(cx, |store, cx| store.mcp_cancel_sign_in(cx));
                    this.leave_sign_in(window, cx);
                },
            ))
        });
        let submit = can_submit.then(|| {
            let sending = busy.as_ref().is_some_and(|(_, op)| *op == McpWrite::Callback);
            let empty = self.status.callback.as_ref().is_none_or(|(input, _)| input.read(cx).value().trim().is_empty());
            button("composer-mcp-submit", "Submit", ButtonKind::Primary, ControlSize::Default)
                .loading(sending)
                .disabled(empty || busy.is_some())
                .on_click(cx.listener(|this, _, window, cx| this.submit_callback(window, cx)))
        });
        let footer = h_flex().w_full().flex_shrink_0().gap_2().child(back).child(div().flex_1()).children(cancel).children(submit);
        Some((natural, v_flex().size_full().p(px(PANEL_PAD)).gap(px(GAP)).child(heading).child(body).child(footer)))
    }

    fn callback_field(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Entity<InputState> {
        if let Some((input, _)) = &self.status.callback {
            return input.clone();
        }
        let input = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("Paste the callback URL"));
        let typed = cx.subscribe_in(&input, window, |this: &mut Composer, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter { .. } => this.submit_callback(window, cx),
            _ => {}
        });
        self.status.callback = Some((input.clone(), typed));
        // The keyboard is in the panel already: it goes on to the field the panel now asks for.
        if self.panels.pop(Kind::Mcp).focus.contains_focused(window, cx) {
            input.update(cx, |input, cx| input.focus(window, cx));
        }
        input
    }
}
