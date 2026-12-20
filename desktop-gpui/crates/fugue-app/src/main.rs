//! Spike: the Fugue app frame (title bar, rail, sidebar island, slot islands) in GPUI + GPUI Kit. It
//! reads real sessions and transcripts from a running `fugue serve` (read-only), or with `FUGUE_DEMO=1`
//! shows the synthetic 10,000-item transcript. See `desktop-gpui/README.md`.
//!
//! Purpose: the frame, its slot grid, the windows (main and Settings), `main`, starting the host and background mode, the perf probe and the demo data.
//! Owner: the app crate (FUG-379, FUG-389, FUG-398, FUG-400, FUG-428, FUG-429).
//! Callers: none, it is the binary `fugue-desktop-gpui`.

mod frame;
mod grid_drag;
mod grid_keys;
mod grid_ops;
mod grid_view;
mod host_screens;
mod host_start;
mod link_view;
mod menus;
mod perf;
mod rail;
mod sample_data;
mod session_views;
mod settings_window;
#[cfg(feature = "shots")]
mod shots;
mod sidebar;
mod slot;
mod slot_content;
mod title_bar;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use fugue_native::{default_data_dir, set_background_enabled, Background};
use fugue_store::env_flag;
use gpui::prelude::*;
use gpui::{actions, point, px, size, App, Bounds, KeyBinding, TitlebarOptions, WindowBounds, WindowDecorations, WindowOptions};
use gpui_component::{Root, Theme, ThemeMode, TitleBar};

use crate::frame::AppFrame;

actions!(fugue, [ToggleTheme]);

pub(crate) fn theme_from_env() -> Option<ThemeMode> {
    match std::env::var("FUGUE_THEME").as_deref() {
        Ok("dark") => Some(ThemeMode::Dark),
        Ok("light") => Some(ThemeMode::Light),
        _ => None,
    }
}

fn initial_mode(cx: &App) -> ThemeMode {
    theme_from_env().unwrap_or_else(|| cx.window_appearance().into())
}

/// `--background-on` / `--background-off` set the marker and exit, as the Electron app does.
fn background_switch() -> Option<bool> {
    std::env::args_os().skip(1).find_map(|arg| {
        if arg == "--background-on" {
            Some(true)
        } else if arg == "--background-off" {
            Some(false)
        } else {
            None
        }
    })
}

fn open_main_window(launched: Instant, demo: bool, cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(1520.0), px(980.0)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(960.0), px(600.0))),
        window_decorations: Some(WindowDecorations::Client),
        // Centre the 12px macOS traffic lights inside the 36px title bar (TitleBar adds a 1px bottom border, leaving 35px).
        titlebar: Some(TitlebarOptions { traffic_light_position: Some(point(px(12.0), px(10.5))), ..TitleBar::title_bar_options() }),
        ..TitleBar::window_options()
    };
    cx.open_window(options, move |window, cx| {
        window.set_window_title(menus::APP_NAME);
        let frame = cx.new(|cx| AppFrame::new(launched, demo, window, cx));
        menus::register_frame(window.window_handle().window_id(), frame.downgrade(), cx);
        let store = frame.read(cx).store.clone();
        settings_window::register(&store, cx);
        cx.new(|cx| Root::new(frame, window, cx))
    })
    .detach_and_log_err(cx);
}

/// Background mode (FUG-398): while the marker exists the app holds the lease, and closing the last window leaves
/// the app running so the host stays up. Without the lease the app quits with its last window.
fn follow_background(background: Rc<RefCell<Option<Background>>>, cx: &mut App) {
    let on_quit = Rc::clone(&background);
    cx.on_app_quit(move |_| {
        // Dropping it ends the lease and frees the lock before the process goes.
        drop(on_quit.borrow_mut().take());
        async {}
    })
    .detach();
    let held = move || background.borrow().as_ref().is_some_and(Background::is_active);
    cx.on_window_closed(move |cx, _| {
        settings_window::close_orphan(cx);
        if !cx.windows().is_empty() {
            return;
        }
        if !held() {
            cx.quit();
            return;
        }
        // Stay up while the lease is held; leave when the marker is removed.
        let held = held.clone();
        cx.spawn(async move |cx| {
            while held() {
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
            cx.update(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            });
        })
        .detach();
    })
    .detach();
}

fn main() {
    #[cfg(feature = "shots")]
    if let Some(dir) = std::env::var_os("FUGUE_SHOTS_DIR") {
        shots::run(dir.into());
        return;
    }
    if let Some(enabled) = background_switch() {
        match default_data_dir().map_err(|e| e.to_string()).and_then(|dir| set_background_enabled(&dir, enabled).map_err(|e| e.to_string()))
        {
            Ok(()) => return,
            Err(err) => {
                eprintln!("could not change background mode: {err}");
                std::process::exit(1);
            }
        }
    }
    let launched = Instant::now();
    // Synthetic data and no connection, for look-and-feel and perf runs (FUG-380).
    let demo = env_flag("FUGUE_DEMO", false);
    let app = gpui_platform::application().with_assets(gpui_kit_assets::AllAssets);
    // macOS: the Dock icon of a running app with no window (background mode) opens one again. Linux has no such
    // event, and a second launch does not reach the first instance (see the README).
    app.on_reopen(move |cx| {
        if cx.windows().is_empty() {
            open_main_window(launched, demo, cx);
        }
    });
    app.run(move |cx| {
        gpui_component::init(cx);
        ui_kit::load_fonts(cx);
        ui_kit::apply(initial_mode(cx), cx);

        let toggle_keys = if cfg!(target_os = "macos") { "cmd-shift-l" } else { "ctrl-shift-l" };
        cx.bind_keys([KeyBinding::new(toggle_keys, ToggleTheme, None)]);
        // Manual override until the next OS appearance change (when FUGUE_THEME is unset).
        cx.on_action(|_: &ToggleTheme, cx| {
            let next = if Theme::global(cx).is_dark() { ThemeMode::Light } else { ThemeMode::Dark };
            ui_kit::apply(next, cx);
        });
        settings_window::install(cx);
        menus::install(cx);
        grid_keys::install(cx);

        if !demo {
            let background = default_data_dir().ok().map(Background::start);
            follow_background(Rc::new(RefCell::new(background)), cx);
        }
        open_main_window(launched, demo, cx);
        cx.activate(true);
    });
}
