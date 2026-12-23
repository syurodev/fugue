//! The quiet line at the top of the composer's box (FUG-581): the warning for a command that runs several model calls,
//! then, at the trailing end, the context ring and the MCP count, each opening its panel. It is its own line so that the
//! row under the field, full in a narrow split, is not squeezed further. It folds in and out, and is not there when
//! there is nothing to say. Drawing it is what asks the host for what it shows: a session off screen is not asked.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, Entity, Pixels, Subscription, Window};
use gpui_component::h_flex;
use gpui_component::input::InputState;
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{McpServer, McpState};
use ui_kit::{button_glyph, chip, fold, lucide, px, ring, ControlSize, Level, Tokens, Tween, ICON_SM, TEXT_SM};

use crate::composer::Composer;
use crate::composer_panels::Kind;

const QUOTA_TIP: &str = "This command runs several model calls in one session and can use a lot of your Antigravity (agy) quota.";

/// From these shares of the window on, the ring warns, then alarms.
const RING_WARNING: u8 = 70;
const RING_DANGER: u8 = 85;

pub(crate) struct StatusUi {
    fold: Tween,
    height: Rc<Cell<Pixels>>,
    /// The line as last drawn with something in it, kept while it folds away.
    last: Line,
    /// The MCP panel shows the sign-in instead of the list.
    pub(crate) signing_in: bool,
    /// The field for the callback address. It exists only while it is shown: its text carries an authorization code, so
    /// it is dropped (with its undo history) on submit and when the panel closes.
    pub(crate) callback: Option<(Entity<InputState>, Subscription)>,
}

impl Default for StatusUi {
    fn default() -> Self {
        Self { fold: Tween::new(200), height: Rc::default(), last: Line::default(), signing_in: false, callback: None }
    }
}

impl StatusUi {
    pub(crate) fn is_composing(&self, cx: &App) -> bool {
        self.callback.as_ref().is_some_and(|(input, _)| input.read(cx).is_composing())
    }
}

#[derive(Clone, Default)]
struct Line {
    quota: bool,
    /// The context chip: the share used, or `None` inside when the read failed.
    context: Option<Option<u8>>,
    mcp: Option<Count>,
}

impl Line {
    fn empty(&self) -> bool {
        !self.quota && self.context.is_none() && self.mcp.is_none()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Count {
    pub(crate) total: usize,
    pub(crate) connected: usize,
    pub(crate) connecting: usize,
    pub(crate) attention: usize,
}

pub(crate) fn count(servers: &[McpServer]) -> Count {
    let of = |states: &[McpState]| servers.iter().filter(|s| states.contains(&s.state)).count();
    Count {
        total: servers.len(),
        connected: of(&[McpState::Connected]),
        connecting: of(&[McpState::Connecting]),
        attention: of(&[McpState::NeedsAuth, McpState::Failed, McpState::Unknown]),
    }
}

/// "6 of 26 connected, 1 connecting, 2 need attention".
pub(crate) fn summary(c: Count) -> String {
    if c.total == 0 {
        return "No MCP servers configured".into();
    }
    let mut out = format!("{} of {} connected", c.connected, c.total);
    if c.connecting > 0 {
        out.push_str(&format!(", {} connecting", c.connecting));
    }
    if c.attention > 0 {
        out.push_str(&format!(", {} {} attention", c.attention, if c.attention == 1 { "needs" } else { "need" }));
    }
    out
}

impl Composer {
    /// A status panel just opened: what it shows is read again.
    pub(crate) fn opened_status(&mut self, kind: Kind, cx: &mut Context<Self>) {
        match kind {
            Kind::Context => self.store.update(cx, |store, cx| store.refresh_context_usage(cx)),
            Kind::Mcp => {
                self.status.signing_in = false;
                self.store.update(cx, |store, cx| store.refresh_mcp(cx));
            }
            _ => {}
        }
    }

    fn line_now(&self, cx: &App) -> Line {
        let store = self.store.read(cx);
        let controls = store.controls();
        let (usage, mcp) = (controls.usage(), controls.mcp());
        Line {
            quota: store.quota_heavy(&self.input.read(cx).value()),
            context: usage.shown().then(|| usage.value.map(|u| u.percent)),
            mcp: mcp.shown().then(|| mcp.value.map(|list| count(list)).unwrap_or_default()),
        }
    }

    pub(crate) fn status_line(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.store.read(cx).controls().wants() {
            let store = self.store.clone();
            cx.defer(move |cx| store.update(cx, |store, cx| store.ensure_controls(cx)));
        }
        let line = self.line_now(cx);
        // What a panel was opened for is gone (the session stopped, the vault locked): the panel goes with it.
        let orphaned = (self.panel_open(Kind::Context) && line.context.is_none()) || (self.panel_open(Kind::Mcp) && line.mcp.is_none());
        if orphaned {
            self.close_panels(window, cx);
        }
        if !self.panel_open(Kind::Mcp) {
            self.status.callback = None;
            self.status.signing_in = false;
        }
        let u = self.status.fold.value(if line.empty() { 0.0 } else { 1.0 }, window, cx);
        if !line.empty() {
            self.status.last = line;
        }
        if u <= 0.0 {
            return None;
        }
        let row = self.status_row(cx);
        let height = self.status.height.clone();
        Some(fold(row, u, &height, cx))
    }

    fn status_row(&self, cx: &mut Context<Self>) -> gpui::Div {
        let line = self.status.last.clone();
        let t = Tokens::of(cx).clone();
        let small = ControlSize::Compact.height();
        let words = |text: String| div().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(text);

        let quota = line.quota.then(|| {
            let face = h_flex()
                .gap_1()
                .items_center()
                .child(lucide(Lucide::TriangleAlert, ICON_SM, cx).text_color(t.level(Level::Warning)))
                .child(words("Quota heavy".into()));
            chip("composer-quota", format!("Quota heavy. {QUOTA_TIP}"), false, cx).h(px(small)).child(face).tooltip(QUOTA_TIP)
        });

        let context = line.context.map(|percent| {
            let open = self.panel_open(Kind::Context);
            let spoken = percent.map_or_else(|| "Context window: not read".to_owned(), |p| format!("Context window {p}% used"));
            let color = match percent.unwrap_or(0) {
                p if p >= RING_DANGER => t.level(Level::Danger),
                p if p >= RING_WARNING => t.level(Level::Warning),
                _ => t.status_info,
            };
            // A small share still draws an arc, so the ring does not read as empty.
            let arc = percent.map_or(0.0, |p| if p > 0 { f32::from(p.max(5)) } else { 0.0 });
            let face = h_flex()
                .gap_1()
                .items_center()
                .child(ring("composer-context-ring", arc, color, spoken.clone()))
                .child(words(percent.map_or_else(|| "Context".to_owned(), |p| format!("{p}%"))));
            let button = chip("composer-context", spoken.clone(), open, cx)
                .h(px(small))
                .child(face)
                .when(!open, |el| el.tooltip(spoken))
                .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(Kind::Context, window, cx)));
            self.anchored_chip(Kind::Context, button, cx)
        });

        let mcp = line.mcp.map(|c| {
            let open = self.panel_open(Kind::Mcp);
            let read = self.store.read(cx).controls().mcp().value.is_some();
            let spoken = if read { format!("MCP servers: {}", summary(c)) } else { "MCP servers: not read".to_owned() };
            let text = if read && c.total > 0 { format!("MCP {}/{}", c.connected, c.total) } else { "MCP".to_owned() };
            let face = h_flex().gap_1().items_center().child(button_glyph(Lucide::Plug, ICON_SM, true, cx)).child(words(text)).when(
                c.attention > 0,
                |el| {
                    el.child(lucide(Lucide::TriangleAlert, ICON_SM, cx).text_color(t.level(Level::Warning)))
                        .child(words(c.attention.to_string()))
                },
            );
            let button = chip("composer-mcp", spoken.clone(), open, cx)
                .h(px(small))
                .child(face)
                .when(!open, |el| el.tooltip(spoken))
                .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(Kind::Mcp, window, cx)));
            self.anchored_chip(Kind::Mcp, button, cx)
        });

        h_flex().w_full().items_center().gap_1().children(quota).child(div().flex_1()).children(context).children(mcp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_counts_each_state_once() {
        let server = |status| McpServer::new("s", status);
        let list = [server("connected"), server("pending"), server("needs-auth"), server("failed"), server("disabled")];
        assert_eq!(summary(count(&list)), "1 of 5 connected, 1 connecting, 2 need attention");
        assert_eq!(summary(count(&[server("odd")])), "0 of 1 connected, 1 needs attention");
        assert_eq!(summary(count(&[])), "No MCP servers configured");
    }
}
