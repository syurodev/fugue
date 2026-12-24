//! The MCP panel (FUG-581, FUG-607): the session's servers. Those that need the user come first, each with what can be
//! done; then the connected ones and the ones that are off, a line each with their switch. Server names and the host's
//! errors are outside text: plain, bounded and held left to right. A panel on its way out does not act.

use gpui::prelude::*;
use gpui::{div, AnyElement, Context, Div, SharedString, Window};
use gpui_component::{h_flex, v_flex, Disableable as _};

use fugue_store::{ltr, ComposerStore, McpServer, McpState, McpWrite};
use ui_kit::{
    px, ring_room, switch, text_action, Level, Tokens, PANEL_INSET, PANEL_LABEL_H, PANEL_PAD, PANEL_ROW2_H, PANEL_ROW_H, PANEL_TAB_H,
    RADIUS_CONTROL, TEXT_BODY, TEXT_SM,
};

use crate::composer::Composer;
use crate::composer_panels::Kind;

const NOTE_H: f32 = 36.0;
const MAX_H: f32 = 440.0;

/// The sections in the order they are listed; the first has no heading.
const SECTIONS: [(&str, &[McpState]); 3] = [
    ("", &[McpState::NeedsAuth, McpState::Failed, McpState::Unknown]),
    ("Connected", &[McpState::Connected, McpState::Connecting]),
    ("Off", &[McpState::Disabled]),
];

fn state_words(state: McpState) -> &'static str {
    match state {
        McpState::Connected => "Connected",
        McpState::Connecting => "Connecting…",
        McpState::NeedsAuth => "Sign-in required",
        McpState::Failed => "Couldn't connect",
        McpState::Disabled => "Disabled",
        McpState::Unknown => "Status unknown",
    }
}

/// By state in the section's order, then by name without case.
fn section<'a>(servers: &'a [McpServer], states: &[McpState]) -> Vec<&'a McpServer> {
    let mut out: Vec<&McpServer> = servers.iter().filter(|s| states.contains(&s.state)).collect();
    out.sort_by_cached_key(|s| (states.iter().position(|state| *state == s.state), s.label.to_lowercase()));
    out
}

impl Composer {
    /// Runs `act` on the store while the MCP panel is open.
    pub(crate) fn mcp_act(&mut self, cx: &mut Context<Self>, act: impl FnOnce(&mut ComposerStore, &mut Context<ComposerStore>)) {
        if self.panel_open(Kind::Mcp) {
            self.store.update(cx, act);
            cx.notify();
        }
    }

    /// The keyboard goes to the panel itself: the control that had it may be about to leave the list, and Escape is
    /// heard only inside the panel.
    pub(crate) fn hold_mcp_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel_open(Kind::Mcp) {
            window.focus(&self.panels.pop(Kind::Mcp).focus, cx);
        }
    }

    /// The panel's natural height, and its content.
    pub(crate) fn mcp_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> (f32, Div) {
        if self.status.signing_in {
            if let Some(view) = self.sign_in_view(window, cx) {
                return view;
            }
        }
        let t = Tokens::of(cx).clone();
        let controls = self.store.read(cx).controls();
        let reading = controls.mcp();
        let (servers, error, loading) = (reading.value.cloned(), reading.error, reading.loading);
        let notice = controls.notice().map(str::to_owned);
        let mut natural = 2.0 * PANEL_PAD;
        let mut body = v_flex().size_full().p(px(PANEL_PAD));
        let failed = error.is_some();
        for text in [error, notice].into_iter().flatten() {
            natural += NOTE_H;
            body = body.child(
                div()
                    .flex_shrink_0()
                    .max_h(px(NOTE_H))
                    .overflow_hidden()
                    .px(px(PANEL_INSET))
                    .text_size(px(TEXT_SM))
                    .text_color(t.level(Level::Danger))
                    .child(ltr(&text).to_string()),
            );
        }
        if failed {
            natural += PANEL_TAB_H;
            let retry = text_action("composer-mcp-refresh", "Try again", cx).on_click(cx.listener(|this, _, window, cx| {
                this.hold_mcp_focus(window, cx);
                this.mcp_act(cx, |store, cx| store.refresh_mcp(cx));
            }));
            body = body.child(h_flex().flex_shrink_0().justify_end().child(retry));
        }
        let words = |text: &'static str| {
            div().h(px(PANEL_ROW_H)).flex_shrink_0().px(px(PANEL_INSET)).flex().items_center().text_size(px(TEXT_SM)).child(text)
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        match &servers {
            None if loading => {
                natural += PANEL_ROW_H;
                rows.push(words("Checking MCP servers…").text_color(t.fg_muted).into_any_element());
            }
            None => {}
            Some(list) if list.is_empty() => {
                natural += PANEL_ROW_H;
                rows.push(words("No MCP servers configured.").text_color(t.fg_muted).into_any_element());
            }
            Some(list) => {
                let mut at = 0;
                for (title, states) in SECTIONS {
                    let members = section(list, states);
                    if members.is_empty() {
                        continue;
                    }
                    if !title.is_empty() {
                        natural += PANEL_LABEL_H;
                        let heading = div()
                            .h(px(PANEL_LABEL_H))
                            .flex_shrink_0()
                            .px(px(PANEL_INSET))
                            .pb(px(4.0))
                            .flex()
                            .items_end()
                            .text_size(px(TEXT_SM))
                            .text_color(t.fg_muted)
                            .child(title);
                        rows.push(heading.into_any_element());
                    }
                    for server in members {
                        let (height, row) = self.mcp_row(at, server, cx);
                        natural += height;
                        rows.push(row);
                        at += 1;
                    }
                }
            }
        }
        body = body.child(
            ring_room(v_flex())
                .id("composer-mcp-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.panels.pop(Kind::Mcp).scroll)
                .children(rows),
        );
        (natural.min(MAX_H), body)
    }

    /// A row's height and itself.
    fn mcp_row(&self, at: usize, server: &McpServer, cx: &mut Context<Self>) -> (f32, AnyElement) {
        let t = Tokens::of(cx).clone();
        let controls = self.store.read(cx).controls();
        let busy = controls.busy();
        let mine = busy.filter(|(name, _)| *name == server.name).map(|(_, op)| op);
        // A name the host would refuse is listed and nothing more.
        let off = busy.is_some() || server.name.is_empty();
        let continues = controls.sign_in().is_some_and(|s| s.server == server.name);
        let label = ltr(&server.label).to_string();
        // A control is known by its server, so it stays with it when the rows move; unsendable names share an empty one.
        let key = if server.name.is_empty() { format!("#{at}") } else { server.name.clone() };
        let name = server.name.clone();
        let line = |height: f32| h_flex().w_full().h(px(height)).flex_shrink_0().gap_2().px(px(PANEL_INSET)).rounded(px(RADIUS_CONTROL));
        let title = div().min_w_0().truncate().text_size(px(TEXT_BODY)).text_color(t.fg).child(label.clone());
        let color = match server.state {
            McpState::NeedsAuth | McpState::Unknown => t.level(Level::Warning),
            McpState::Failed => t.level(Level::Danger),
            _ => t.fg_muted,
        };
        let state = div().truncate().text_size(px(TEXT_SM)).text_color(color).child(state_words(server.state));
        let two = |title: Div, state: Div| v_flex().flex_1().min_w_0().child(title).child(state);
        match server.state {
            McpState::NeedsAuth => {
                let words = if continues { "Continue" } else { "Sign in" };
                let action = text_action(SharedString::from(format!("composer-mcp-signin-{key}")), words, cx)
                    .accessibility_label(format!("{words} to {label}"))
                    .loading(mine == Some(McpWrite::SignIn))
                    .disabled(off)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.status.signing_in = this.panel_open(Kind::Mcp);
                        this.hold_mcp_focus(window, cx);
                        if !continues {
                            let name = name.clone();
                            this.mcp_act(cx, |store, cx| store.mcp_sign_in(&name, cx));
                        }
                        cx.notify();
                    }));
                (PANEL_ROW2_H, line(PANEL_ROW2_H).items_center().child(two(title, state)).child(action).into_any_element())
            }
            McpState::Failed | McpState::Unknown => {
                let action = text_action(SharedString::from(format!("composer-mcp-retry-{key}")), "Retry", cx)
                    .accessibility_label(format!("Retry {label}"))
                    .loading(mine == Some(McpWrite::Reconnect))
                    .disabled(off)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.hold_mcp_focus(window, cx);
                        let name = name.clone();
                        this.mcp_act(cx, |store, cx| store.mcp_reconnect(&name, cx));
                    }));
                (PANEL_ROW2_H, line(PANEL_ROW2_H).items_center().child(two(title, state)).child(action).into_any_element())
            }
            McpState::Connected | McpState::Connecting | McpState::Disabled => {
                let enabled = server.state != McpState::Disabled;
                let this = cx.entity().downgrade();
                let toggled = name.clone();
                let toggle = switch(
                    SharedString::from(format!("composer-mcp-toggle-{key}")),
                    format!("Enable {label}"),
                    enabled,
                    move |on, _, cx| {
                        // The row takes the pointer too: one press is one change.
                        cx.stop_propagation();
                        let name = toggled.clone();
                        this.update(cx, |this, cx| this.mcp_act(cx, |store, cx| store.mcp_toggle(&name, on, cx))).ok();
                    },
                )
                .disabled(off);
                let words = h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .child(title)
                    .when(server.state == McpState::Connecting, |el| el.child(state.flex_shrink_0()));
                let row = line(PANEL_ROW_H)
                    .items_center()
                    .id(SharedString::from(format!("composer-mcp-row-{key}")))
                    .when(!off, |el| {
                        el.hover(|s| s.bg(t.panel_hover)).on_click(cx.listener(move |this, _, _, cx| {
                            let name = name.clone();
                            this.mcp_act(cx, |store, cx| store.mcp_toggle(&name, !enabled, cx));
                        }))
                    })
                    .child(words)
                    .child(toggle);
                (PANEL_ROW_H, row.into_any_element())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_needs_the_user_comes_first_then_names_without_case() {
        let server = |name, status| McpServer::new(name, status);
        let list = [server("b", "failed"), server("Z", "needs-auth"), server("a", "failed"), server("c", "connected")];
        let names = |states| section(&list, states).iter().map(|s| s.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(SECTIONS[0].1), ["Z", "a", "b"]);
        assert_eq!(names(SECTIONS[1].1), ["c"]);
    }
}
