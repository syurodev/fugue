//! Spike: the Fugue app frame (title bar, rail, sidebar island, slot islands) in GPUI + GPUI Kit. It
//! reads real sessions and transcripts from a running `fugue serve` (read-only), or with `FUGUE_DEMO=1`
//! shows the synthetic 10,000-item transcript. See `desktop-gpui/README.md`.
//!
//! Purpose: the frame, the windows, `main`, the perf probe and the demo data.
//! Owner: the app crate (FUG-379, FUG-389).
//! Callers: none, it is the binary `fugue-desktop-gpui`.

mod frame;
mod link_view;
mod perf;
mod rail;
mod sample_data;
mod sidebar;
mod slot;
mod title_bar;

use std::time::Instant;

use fugue_store::env_flag;
use gpui::prelude::*;
use gpui::{actions, px, size, App, Bounds, KeyBinding, WindowBounds, WindowDecorations, WindowOptions};
use gpui_component::{Root, Theme, ThemeMode, TitleBar};

use crate::frame::AppFrame;

actions!(fugue, [ToggleTheme]);

fn initial_mode(cx: &App) -> ThemeMode {
    match std::env::var("FUGUE_THEME").as_deref() {
        Ok("dark") => ThemeMode::Dark,
        Ok("light") => ThemeMode::Light,
        _ => cx.window_appearance().into(),
    }
}

fn main() {
    let launched = Instant::now();
    // Synthetic data and no connection, for look-and-feel and perf runs (FUG-380).
    let demo = env_flag("FUGUE_DEMO", false);
    gpui_platform::application().with_assets(gpui_kit_assets::AllAssets).run(move |cx| {
        gpui_component::init(cx);
        fugue_kit::load_fonts(cx);
        fugue_kit::apply(initial_mode(cx), cx);

        let toggle_keys = if cfg!(target_os = "macos") { "cmd-shift-l" } else { "ctrl-shift-l" };
        cx.bind_keys([KeyBinding::new(toggle_keys, ToggleTheme, None)]);
        cx.on_action(|_: &ToggleTheme, cx| {
            let next = if Theme::global(cx).is_dark() { ThemeMode::Light } else { ThemeMode::Dark };
            fugue_kit::apply(next, cx);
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
            let frame = cx.new(|cx| AppFrame::new(launched, demo, window, cx));
            cx.new(|cx| Root::new(frame, window, cx))
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
