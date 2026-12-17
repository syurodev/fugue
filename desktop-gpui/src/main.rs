//! Spike: the Fugue app frame (title bar, rail, sidebar island, slot islands) in GPUI + GPUI Kit, with a
//! streaming 10,000-item transcript and a composer in the main slot. Synthetic data only; see
//! `desktop-gpui/README.md`.

mod composer;
mod perf;
mod rail;
mod sample_data;
mod sidebar;
mod slot;
mod theme;
mod title_bar;
mod transcript;
mod widgets;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{
    actions, div, px, size, AnyElement, App, Bounds, Context, Div, Entity, IntoElement, KeyBinding, Render, Window, WindowBounds,
    WindowDecorations, WindowOptions,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{h_flex, v_flex, window_border, Root, Theme, ThemeMode, TitleBar};

use crate::composer::Composer;
use crate::perf::Perf;
use crate::sample_data::{ACTIVE_SESSION_ID, PANES};
use crate::theme::{Tokens, RADIUS_ISLAND};
use crate::transcript::Transcript;

actions!(fugue, [ToggleTheme]);

/// The frame's view state: what the sidebar filter and selection need, nothing more.
pub struct AppFrame {
    pub filter: Entity<InputState>,
    pub selected_session: &'static str,
    pub sidebar_open: bool,
    pub transcript: Entity<Transcript>,
    pub composer: Entity<Composer>,
    perf: Option<Rc<RefCell<Perf>>>,
}

impl AppFrame {
    fn new(launched: Instant, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter sessions..."));
        cx.subscribe(&filter, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        let transcript = cx.new(Transcript::new);
        let composer = cx.new(|cx| Composer::new(transcript.clone(), window, cx));
        Self { filter, selected_session: ACTIVE_SESSION_ID, sidebar_open: true, transcript, composer, perf: Perf::from_env(launched) }
    }

    pub(crate) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        cx.notify();
    }
}

/// The shared island surface: `rounded-xl border border-border-subtle bg-canvas-bg`.
pub(crate) fn island(cx: &App) -> Div {
    let t = Tokens::of(cx);
    v_flex().h_full().min_h_0().overflow_hidden().rounded(px(RADIUS_ISLAND)).border_1().border_color(t.border_subtle).bg(t.canvas_bg)
}

impl Render for AppFrame {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        let (app_bg, fg) = (t.app_bg, t.fg);

        let body = h_flex().items_stretch().flex_1().min_h_0().gap_1().px_1().pb_1().child(self.render_rail(cx)).child(
            h_flex().items_stretch().flex_1().min_w_0().gap_1().when(self.sidebar_open, |el| el.child(self.render_sidebar(cx))).child(
                h_flex()
                    .items_stretch()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .children(PANES.iter().enumerate().map(|(i, pane)| slot::slot(i, pane, self.slot_body(i), cx))),
            ),
        );

        let frame = v_flex().size_full().bg(app_bg).text_color(fg).text_size(px(13.0)).child(self.render_title_bar(cx)).child(body);
        window_border().child(frame).children(self.perf.as_ref().map(perf::probe))
    }
}

impl AppFrame {
    /// The first slot is the session: transcript with the composer floating over its bottom edge.
    fn slot_body(&self, index: usize) -> Option<AnyElement> {
        (index == 0).then(|| {
            div().relative().flex_1().min_h_0().child(self.transcript.clone()).child(composer::floating(&self.composer)).into_any_element()
        })
    }
}

fn initial_mode(cx: &App) -> ThemeMode {
    match std::env::var("FUGUE_THEME").as_deref() {
        Ok("dark") => ThemeMode::Dark,
        Ok("light") => ThemeMode::Light,
        _ => cx.window_appearance().into(),
    }
}

/// Reads a boolean switch: `1/true/yes/on` or `0/false/no/off`, case-insensitive. Unset gives `default`;
/// any other value warns once on stderr and also gives `default`.
pub fn env_flag(name: &str, default: bool) -> bool {
    let Ok(raw) = std::env::var(name) else { return default };
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => true,
        "0" | "false" | "no" | "off" => false,
        _ => {
            eprintln!("{name}={raw:?} is not a boolean (use 1/true/yes/on or 0/false/no/off); using the default {default}");
            default
        }
    }
}

fn main() {
    let launched = Instant::now();
    gpui_platform::application().with_assets(gpui_kit_assets::AllAssets).run(move |cx| {
        gpui_component::init(cx);
        theme::load_fonts(cx);
        theme::apply(initial_mode(cx), cx);

        let toggle_keys = if cfg!(target_os = "macos") { "cmd-shift-l" } else { "ctrl-shift-l" };
        cx.bind_keys([KeyBinding::new(toggle_keys, ToggleTheme, None)]);
        cx.on_action(|_: &ToggleTheme, cx| {
            let next = if Theme::global(cx).is_dark() { ThemeMode::Light } else { ThemeMode::Dark };
            theme::apply(next, cx);
        });

        let bounds = Bounds::centered(None, size(px(1520.0), px(980.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(960.0), px(600.0))),
            window_decorations: Some(WindowDecorations::Client),
            ..TitleBar::window_options()
        };
        cx.open_window(options, move |window, cx| {
            window.set_window_title("Fugue");
            let frame = cx.new(|cx| AppFrame::new(launched, window, cx));
            cx.new(|cx| Root::new(frame, window, cx))
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
