//! The main slot's state screens for a connection that is not up: no host, an untrusted host, a version
//! mismatch, a lost connection. The vault being locked is a banner over the transcript instead (see
//! `transcript_view.rs` in the session module), because the host still answers.

use gpui::prelude::*;
use gpui::{div, px, AnyElement, Context, FontWeight, IntoElement};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{v_flex, Sizable as _};
use gpui_kit_assets::IconName as Lucide;

use fugue_kit::{lucide, Tokens};
use fugue_store::LinkState;

use crate::frame::AppFrame;

struct Screen {
    icon: Lucide,
    title: &'static str,
    lines: Vec<String>,
    retry: bool,
}

fn screen(state: &LinkState) -> Option<Screen> {
    Some(match state {
        LinkState::Connected { .. } => return None,
        LinkState::Connecting => Screen { icon: Lucide::Loader, title: "Connecting to the Fugue host", lines: vec![], retry: false },
        LinkState::NotRunning => Screen {
            icon: Lucide::PlugZap,
            title: "The Fugue host is not running",
            lines: vec![
                "Start it with `fugue serve`, or open the Electron app. This app does not start the host.".into(),
                "It looks again every few seconds.".into(),
            ],
            retry: true,
        },
        LinkState::Untrusted(why) => Screen {
            icon: Lucide::ShieldAlert,
            title: "This host is not trusted",
            lines: vec![format!("{}.", capitalize(why)), "Nothing was sent to it.".into()],
            retry: true,
        },
        LinkState::VersionMismatch { host_versions } => Screen {
            icon: Lucide::GitCompareArrows,
            title: "Version mismatch",
            lines: vec![
                "This app speaks Host API v1.".into(),
                if host_versions.is_empty() {
                    "The host did not name a version it supports.".into()
                } else {
                    format!("The host supports: {}. Update the app or the host so they share a version.", host_versions.join(", "))
                },
            ],
            retry: true,
        },
        LinkState::Disconnected => Screen {
            icon: Lucide::Unplug,
            title: "Disconnected from the host",
            lines: vec!["The connection was lost. The host may have stopped or restarted.".into()],
            retry: true,
        },
    })
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

impl AppFrame {
    /// The screen that replaces the transcript, or `None` while connected.
    pub(crate) fn render_link_state(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let screen = screen(self.store.read(cx).link())?;
        let t = Tokens::of(cx);
        let (fg, muted) = (t.fg, t.fg_muted);
        let body = v_flex()
            .max_w(px(420.0))
            .gap_2()
            .items_center()
            .text_center()
            .child(lucide(screen.icon, 28.0, cx))
            .child(div().text_size(px(15.0)).font_weight(FontWeight::MEDIUM).text_color(fg).child(screen.title))
            .children(screen.lines.into_iter().map(|line| div().text_size(px(13.0)).line_height(px(19.0)).text_color(muted).child(line)))
            .when(screen.retry, |el| {
                el.child(
                    div().mt_2().child(
                        Button::new("retry")
                            .secondary()
                            .small()
                            .label("Retry")
                            .on_click(cx.listener(|this, _, _, cx| this.store.update(cx, |store, cx| store.retry(cx)))),
                    ),
                )
            });
        Some(div().size_full().flex().items_center().justify_center().p_6().child(body).into_any_element())
    }
}
