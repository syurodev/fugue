//! The state screens of the slots for a connection that is not up: no host, an untrusted host, a version
//! mismatch, a lost connection. The vault being locked is a banner over the transcript instead (see
//! `transcript_view.rs` in the session module), because the host still answers.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, FontWeight, IntoElement};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{brand_mark, button, ButtonKind, ControlSize};

use fugue_store::LinkState;
use ui_kit::{lucide, Tokens, ICON_SM, TEXT_SM};

use crate::frame::AppFrame;
use crate::host_screens::{self, Icon};
use crate::host_start::StartState;
use ui_kit::{centered_scroll, px};

struct Screen {
    icon: Lucide,
    /// A launch still under way: the screen shows the Fugue mark, and `icon` only stands in the one-line form.
    launch: bool,
    title: &'static str,
    lines: Vec<String>,
    retry: bool,
}

fn failed_start(err: &fugue_native::StartError) -> Screen {
    let words = host_screens::words(err);
    let icon = match words.icon {
        Icon::Lock => Lucide::Lock,
        Icon::Database => Lucide::Database,
        Icon::Alert => Lucide::TriangleAlert,
    };
    Screen { icon, launch: false, title: words.title, lines: words.lines, retry: true }
}

fn screen(state: &LinkState, start: &StartState) -> Option<Screen> {
    // A host this app is starting or could not start explains itself better than "not running".
    match (state, start) {
        (LinkState::Connected { .. }, _) => return None,
        (LinkState::NotRunning | LinkState::Connecting, StartState::Starting) => {
            return Some(Screen {
                icon: Lucide::Loader,
                launch: true,
                title: "Starting the Fugue host",
                lines: vec![starting_line(fugue_native::rust_host_chosen()).into()],
                retry: false,
            })
        }
        (LinkState::NotRunning | LinkState::Disconnected, StartState::Failed(err)) => return Some(failed_start(err)),
        _ => {}
    }
    Some(match state {
        LinkState::Connected { .. } => return None,
        LinkState::Connecting => {
            Screen { icon: Lucide::Loader, launch: true, title: "Connecting to the Fugue host", lines: vec![], retry: false }
        }
        LinkState::NotRunning => Screen {
            icon: Lucide::PlugZap,
            launch: false,
            title: "The Fugue host is not running",
            lines: not_running_lines(fugue_native::rust_host_chosen()),
            retry: true,
        },
        LinkState::Untrusted(why) => Screen {
            icon: Lucide::ShieldAlert,
            launch: false,
            title: "This host is not trusted",
            lines: vec![format!("{}.", capitalize(why)), "Nothing was sent to it.".into()],
            retry: true,
        },
        LinkState::VersionMismatch { host_versions } => Screen {
            icon: Lucide::GitCompareArrows,
            launch: false,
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
            launch: false,
            title: "Disconnected from the host",
            lines: vec!["The connection was lost. The host may have stopped or restarted.".into()],
            retry: true,
        },
    })
}

fn starting_line(rust_host: bool) -> &'static str {
    if rust_host {
        "This takes a few seconds, or some minutes when the database is copied first."
    } else {
        "This takes a few seconds."
    }
}

/// Retry starts the chosen host; the command is for someone who wants to run it in a terminal.
fn not_running_lines(rust_host: bool) -> Vec<String> {
    let command = if rust_host { "fugue-hostd serve" } else { "fugue serve" };
    vec!["Retry starts it. Fugue also looks again every few seconds.".into(), format!("By hand: `{command}`.")]
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

impl AppFrame {
    /// The host's start as the app's one starter reports it; `Idle` in the demo, which starts nothing.
    fn start_state(&self, cx: &App) -> StartState {
        self.starter.as_ref().map_or(StartState::Idle, |starter| starter.read(cx).state())
    }

    /// Retry: the starter starts the host again after a failed start, else connects again.
    fn retry(&mut self, cx: &mut Context<Self>) {
        match &self.starter {
            Some(starter) => starter.update(cx, |starter, cx| starter.retry(cx)),
            None => self.store.update(cx, |store, cx| store.retry(cx)),
        }
    }

    /// The screen that replaces the transcript, or `None` while connected.
    pub(crate) fn render_link_state(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let screen = screen(self.store.read(cx).link(), &self.start_state(cx))?;
        let t = Tokens::of(cx);
        let (fg, muted) = (t.fg, t.fg_muted);
        let body = v_flex()
            .max_w(px(420.0))
            .gap_2()
            .items_center()
            .text_center()
            .child(if screen.launch {
                div().mb_2().child(brand_mark(cx)).into_any_element()
            } else {
                lucide(screen.icon, 28.0, cx).into_any_element()
            })
            .child(div().text_size(px(15.0)).font_weight(FontWeight::MEDIUM).text_color(fg).child(screen.title))
            .children(screen.lines.into_iter().map(|line| div().text_size(px(13.0)).line_height(px(19.0)).text_color(muted).child(line)))
            .when(screen.retry, |el| {
                el.child(
                    div().mt_2().child(
                        button("retry", "Retry", ButtonKind::Secondary, ControlSize::Default)
                            .on_click(cx.listener(|this, _, _, cx| this.retry(cx))),
                    ),
                )
            });
        Some(centered_scroll("link-state", div().p_6().child(body)))
    }

    /// The same state in one line, for a slot that is not the one showing the screen.
    pub(crate) fn render_link_state_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let screen = screen(self.store.read(cx).link(), &self.start_state(cx))?;
        let muted = Tokens::of(cx).fg_muted;
        let line = h_flex()
            .gap_2()
            .items_center()
            .child(lucide(screen.icon, ICON_SM, cx))
            .child(div().text_size(px(TEXT_SM)).text_color(muted).child(screen.title));
        Some(div().size_full().flex().items_center().justify_center().p_4().child(line).into_any_element())
    }

    /// True while a slot draws a host-state screen in place of its module (a live host that is not connected).
    pub(crate) fn link_screen_shown(&self, cx: &App) -> bool {
        let store = self.store.read(cx);
        store.is_live() && screen(store.link(), &self.start_state(cx)).is_some()
    }
}
