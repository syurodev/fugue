//! Spike: the Fugue app frame (title bar, rail, sidebar island, slot islands) in GPUI + GPUI Kit. It
//! reads real sessions and transcripts from a running `fugue serve` (read-only), or with `FUGUE_DEMO=1`
//! shows the synthetic 10,000-item transcript. See `desktop-gpui/README.md`.
//!
//! Purpose: the frame, its slot grid, the windows (the main windows and Settings), `main`, starting the host and background mode, the perf probe and the demo data.
//! Owner: the app crate (FUG-379, FUG-389, FUG-398, FUG-400, FUG-428, FUG-429).
//! Callers: none, it is the binary `fugue-desktop-gpui`.

mod agent_demo;
mod agent_frames;
mod agent_notices;
mod agent_notices_room;
mod agent_screens;
mod agent_slot;
#[cfg(test)]
mod approval_motion_tests;
mod code_slot;
mod colour_child;
mod composer_storage;
mod data_grid_demo;
#[cfg(test)]
mod data_grid_width_tests;
mod database_slot;
#[cfg(test)]
mod demo_turn_tests;
mod diagram_draw;
mod file_find;
mod file_menu;
mod frame;
mod frame_gate;
mod grid_drag;
mod grid_geometry;
mod grid_keys;
mod grid_motion;
mod grid_ops;
mod grid_view;
#[cfg(test)]
mod hold_view_tests;
mod host_screens;
mod host_start;
#[cfg(test)]
mod jump_button_tests;
mod kept;
#[cfg(test)]
mod landing_tests;
mod layout_restore;
mod link_view;
mod load;
mod main_windows;
mod menus;
mod module_switch;
mod modules;
mod palette;
mod palette_commands;
mod palette_decide;
mod palette_list;
mod palette_match;
mod palette_run;
mod perf;
#[cfg(test)]
mod pull_card_tests;
mod rail;
mod reduce_motion;
mod sample_data;
mod sample_pulls;
#[cfg(test)]
mod sent_message_tests;
mod session_slots;
mod session_views;
mod settings_window;
#[cfg(test)]
mod shimmer_frame_tests;
mod shortcuts;
#[cfg(feature = "shots")]
mod shots;
#[cfg(feature = "shots")]
mod shots_database_table;
#[cfg(feature = "shots")]
mod shots_detail;
#[cfg(feature = "shots")]
mod shots_images;
#[cfg(feature = "shots")]
mod shots_plan;
#[cfg(feature = "shots")]
mod shots_subagents;
#[cfg(feature = "shots")]
mod shots_tasks;
mod sidebar;
mod sidebar_menu;
mod slot;
mod slot_content;
#[cfg(test)]
mod stream_fade_tests;
mod subagent_slots;
mod theme;
mod title_bar;
#[cfg(test)]
mod to_end_tests;
#[cfg(test)]
mod window_border_tests;
mod window_identity;
mod zoom;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use fugue_native::{default_data_dir, set_background_enabled, Background};
use fugue_store::{env_flag, SessionStore};
use gpui::prelude::*;
use gpui::{actions, App, KeyBinding};
use gpui_component::ThemeMode;

use crate::host_start::HostStart;

actions!(fugue, [ToggleTheme]);

pub(crate) fn theme_from_env() -> Option<ThemeMode> {
    match std::env::var("FUGUE_THEME").as_deref() {
        Ok("dark") => Some(ThemeMode::Dark),
        Ok("light") => Some(ThemeMode::Light),
        _ => None,
    }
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

fn main() -> std::process::ExitCode {
    // A child that reads files to colour them (FUG-714): before anything else, so that it opens nothing.
    if std::env::args().nth(1).as_deref() == Some(fugue_native::COLOUR_CHILD_ARGUMENT) {
        return fugue_native::run_colour_child(ui_kit::answer_colour_request);
    }
    // A child that draws one diagram (FUG-701): the same.
    if std::env::args().nth(1).as_deref() == Some(fugue_native::DIAGRAM_CHILD_ARGUMENT) {
        return fugue_native::run_diagram_child(ui_kit::FONT_FILES);
    }
    run();
    std::process::ExitCode::SUCCESS
}

fn run() {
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
    // The ES-E01 full-load state (FUG-432): demo only, two windows with a full grid each.
    let load = load::enabled(demo);
    let app = gpui_platform::application().with_assets(gpui_kit_assets::AllAssets);
    // macOS: the Dock icon of a running app with no window (background mode) opens one again. Linux has no such
    // event, and a second launch does not reach the first instance (see the README).
    app.on_reopen(main_windows::reopen_main);
    app.run(move |cx| {
        gpui_component::init(cx);
        ui_kit::load_fonts(cx);
        diagram_draw::install(cx);
        colour_child::install();
        theme::install(cx);
        reduce_motion::install(cx);
        // The data grid's demo is one window of its own (FUG-453).
        if let Some(scene) = demo.then(|| std::env::var("FUGUE_DEMO_GRID").ok()).flatten() {
            data_grid_demo::open(scene, launched, cx);
            cx.activate(true);
            return;
        }

        cx.bind_keys([KeyBinding::new(shortcuts::THEME.keys, ToggleTheme, None)]);
        // A session-only override; `theme.rs` says when it ends.
        cx.on_action(|_: &ToggleTheme, cx| theme::toggle(cx));
        settings_window::install(cx);
        grid_keys::install(cx);
        palette::install(cx);
        fugue_module_session::install_cards(cx);
        fugue_module_session::install_composer(cx);

        // One store (and so one host link) for every window, and one starter of the host.
        let store = cx.new(|cx| {
            if demo {
                if load {
                    SessionStore::demo(load::workspaces(), fugue_store::LOAD_STREAMING_SESSION, cx)
                } else {
                    let mut store = SessionStore::demo(sample_data::workspaces(), sample_data::ACTIVE_SESSION_ID, cx);
                    store.set_demo_pulls(sample_pulls::pulls());
                    store
                }
            } else {
                SessionStore::connect(cx)
            }
        });
        let starter = (!demo).then(|| cx.new(|cx| HostStart::new(store.clone(), cx)));
        if let Some(starter) = &starter {
            starter.update(cx, |starter, cx| starter.begin_start(cx));
        }
        // Before any composer is built. The demo keeps nothing on disk.
        if !demo {
            composer_storage::install(cx);
        }
        colour_child::follow_vault(&store, cx);
        zoom::install(&store, cx);
        // Before the menu bar, so its New Window item shows the key.
        main_windows::install(launched, store, starter, demo, cx);
        menus::install(cx);

        if !demo {
            let background = default_data_dir().ok().map(Background::start);
            follow_background(Rc::new(RefCell::new(background)), cx);
        }
        // At launch only the main window opens; the others are opened by the user. The launch callback is not inside an
        // app update, so what `open_new` defers would wait for something else to update the app (in the demo with no
        // session bus, forever); `update` runs it now (FUG-573).
        cx.spawn(async move |cx| cx.update(main_windows::open_new)).detach();
        if load {
            // After the first window has taken its id: two opens in one turn would both pick the main window's.
            cx.spawn(async move |cx| {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                cx.update(main_windows::open_new);
            })
            .detach();
        }
        cx.activate(true);
    });
}
