//! The MCP panel (FUG-581): the session's servers, those that need the user first, and what can be done with each: turn
//! it on or off, reconnect it, sign in to it. Server names and the host's errors are outside text: plain, bounded and
//! held left to right. A panel on its way out does not act.

use gpui::prelude::*;
use gpui::{div, AnyElement, Context, Div, SharedString, Window};
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{ltr, ComposerStore, McpServer, McpState, McpWrite};
use ui_kit::{
    button, icon_button, lucide, px, switch, ButtonKind, ControlSize, Level, Tokens, CONTROL_H, ICON_SM, TEXT_BODY, TEXT_CAPTION, TEXT_SM,
};

use crate::composer::Composer;
use crate::composer_menus::PANEL_PAD;
use crate::composer_panels::Kind;
use crate::composer_status::{count, summary};

const GAP: f32 = 6.0;
const ROW: f32 = 44.0;
const SECTION_H: f32 = 22.0;
const NOTE_H: f32 = 36.0;
const MAX_H: f32 = 480.0;

/// The sections in the order they are listed.
const SECTIONS: [(&str, &[McpState]); 3] = [
    ("Needs attention", &[McpState::NeedsAuth, McpState::Failed, McpState::Unknown]),
    ("Connected", &[McpState::Connected, McpState::Connecting]),
    ("Disabled", &[McpState::Disabled]),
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
        let refresh = icon_button("composer-mcp-refresh", ButtonKind::Ghost, Lucide::RefreshCw, "Refresh", ControlSize::Compact, cx, {
            let this = cx.entity().downgrade();
            move |_, _, cx| {
                this.update(cx, |this, cx| this.mcp_act(cx, |store, cx| store.refresh_mcp(cx))).ok();
            }
        })
        .loading(loading)
        .disabled(loading);
        let words = match &servers {
            Some(list) if !list.is_empty() => summary(count(list)),
            Some(_) => String::new(),
            None if loading => "Checking MCP servers…".into(),
            None => String::new(),
        };
        let header = h_flex()
            .w_full()
            .flex_shrink_0()
            .gap_2()
            .items_center()
            .child(div().flex_shrink_0().text_size(px(TEXT_BODY)).text_color(t.fg).child("MCP servers"))
            .child(div().flex_1().min_w_0().truncate().text_size(px(TEXT_CAPTION)).text_color(t.fg_muted).child(words))
            .child(refresh);
        let mut natural = 2.0 * PANEL_PAD + CONTROL_H + GAP + 2.0;
        let mut body = v_flex().size_full().p(px(PANEL_PAD)).gap(px(GAP)).child(header);
        for text in [error, notice].into_iter().flatten() {
            natural += NOTE_H + GAP;
            body = body.child(
                div()
                    .flex_shrink_0()
                    .max_h(px(NOTE_H))
                    .overflow_hidden()
                    .text_size(px(TEXT_SM))
                    .text_color(t.level(Level::Danger))
                    .child(ltr(&text).to_string()),
            );
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        if let Some(list) = &servers {
            if list.is_empty() {
                natural += ROW;
                rows.push(div().text_size(px(TEXT_SM)).text_color(t.fg_muted).child("No MCP servers configured.").into_any_element());
            }
            let mut at = 0;
            for (title, states) in SECTIONS {
                let members = section(list, states);
                if members.is_empty() {
                    continue;
                }
                natural += SECTION_H + members.len() as f32 * ROW;
                let heading = div().h(px(SECTION_H)).flex_shrink_0().text_size(px(TEXT_CAPTION)).text_color(t.fg_subtle).child(title);
                rows.push(heading.into_any_element());
                for server in members {
                    rows.push(self.mcp_row(at, server, cx));
                    at += 1;
                }
            }
        }
        body = body.child(
            v_flex()
                .id("composer-mcp-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.panels.pop(Kind::Mcp).scroll)
                .children(rows),
        );
        (natural.min(MAX_H), body)
    }

    fn mcp_row(&self, at: usize, server: &McpServer, cx: &mut Context<Self>) -> AnyElement {
        let t = Tokens::of(cx).clone();
        let controls = self.store.read(cx).controls();
        let busy = controls.busy();
        let mine = busy.filter(|(name, _)| *name == server.name).map(|(_, op)| op);
        // A name the host would refuse is listed and nothing more.
        let off = busy.is_some() || server.name.is_empty();
        let continues = controls.sign_in().is_some_and(|s| s.server == server.name);
        let (icon, color) = match server.state {
            McpState::Connected => (Lucide::CircleCheck, t.status_success),
            McpState::Connecting => (Lucide::LoaderCircle, t.status_info),
            McpState::Disabled => (Lucide::CircleSlash, t.fg_subtle),
            McpState::NeedsAuth | McpState::Unknown => (Lucide::TriangleAlert, t.level(Level::Warning)),
            McpState::Failed => (Lucide::CircleX, t.level(Level::Danger)),
        };
        let label = ltr(&server.label).to_string();
        let text = v_flex()
            .flex_1()
            .min_w_0()
            .child(div().truncate().text_size(px(TEXT_BODY)).text_color(t.fg).child(label.clone()))
            .child(div().truncate().text_size(px(TEXT_CAPTION)).text_color(t.fg_muted).child(state_words(server.state)));
        // A control is known by its server, so it stays with it when the rows move; unsendable names share an empty one.
        let key = if server.name.is_empty() { format!("#{at}") } else { server.name.clone() };
        let (name, toggled) = (server.name.clone(), server.name.clone());
        let action = match server.state {
            McpState::NeedsAuth => {
                let words = if continues { "Continue" } else { "Sign in" };
                let spoken = format!("{words} to {label}");
                Some(
                    button(SharedString::from(format!("composer-mcp-signin-{key}")), words, ButtonKind::Secondary, ControlSize::Compact)
                        .accessibility_label(spoken)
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
                        })),
                )
            }
            McpState::Failed | McpState::Unknown | McpState::Connected => {
                let again = server.state != McpState::Connected;
                let words = if again { "Retry" } else { "Reconnect" };
                let spoken = format!("{words} {label}");
                let base = if again {
                    button(SharedString::from(format!("composer-mcp-retry-{key}")), words, ButtonKind::Secondary, ControlSize::Compact)
                        .accessibility_label(spoken)
                } else {
                    button(SharedString::from(format!("composer-mcp-reconnect-{key}")), "", ButtonKind::Ghost, ControlSize::Compact)
                        .icon(lucide(Lucide::RotateCw, ICON_SM, cx))
                        .accessibility_label(spoken.clone())
                        .tooltip(spoken)
                };
                Some(base.loading(mine == Some(McpWrite::Reconnect)).disabled(off).on_click(cx.listener(move |this, _, window, cx| {
                    this.hold_mcp_focus(window, cx);
                    let name = name.clone();
                    this.mcp_act(cx, |store, cx| store.mcp_reconnect(&name, cx));
                })))
            }
            McpState::Connecting | McpState::Disabled => None,
        };
        let enabled = server.state != McpState::Disabled;
        let this = cx.entity().downgrade();
        let toggle =
            switch(SharedString::from(format!("composer-mcp-toggle-{key}")), format!("Enable {label}"), enabled, move |on, _, cx| {
                let name = toggled.clone();
                this.update(cx, |this, cx| this.mcp_act(cx, |store, cx| store.mcp_toggle(&name, on, cx))).ok();
            })
            .disabled(off);
        h_flex()
            .h(px(ROW))
            .flex_shrink_0()
            .w_full()
            .gap_2()
            .items_center()
            .child(lucide(icon, ICON_SM, cx).text_color(color))
            .child(text)
            .children(action)
            .child(toggle)
            .into_any_element()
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
