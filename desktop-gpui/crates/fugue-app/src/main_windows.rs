//! The main windows (FUG-430): which pool ids are open, opening one, and the New window action. Every window shares the app's one
//! `SessionStore` (and so one host link) and the one host starter; each has its own frame, grid, draft and layout record.
//!
//! A new window takes the lowest pool id no open window holds (`fugue_store::lowest_free_window_id`), so a window that was
//! closed comes back with its last layout. At launch only the main window opens. With every id open New window is off.
//!
//! Keys: `Cmd+N` on macOS and `Ctrl+N` elsewhere. Neither is bound by the app, the Kit's inputs or GPUI (checked: the grid
//! uses Ctrl/Cmd+1..6 and Ctrl/Cmd+Shift+Enter, Settings Ctrl/Cmd+, and the theme Ctrl/Cmd+Shift+L), so no other key was needed.

use std::time::Instant;

use fugue_store::{is_main_window, lowest_free_window_id, SessionStore};
use gpui::prelude::*;
use gpui::{
    actions, point, size, App, Bounds, Entity, Global, KeyBinding, Pixels, TitlebarOptions, WeakEntity, WindowBounds, WindowDecorations,
    WindowId, WindowOptions,
};
use gpui_component::{Root, TitleBar};

use crate::frame::{AppFrame, FrameInit};
use crate::host_start::HostStart;
use crate::{menus, settings_window, window_identity};
use ui_kit::screen_px;

actions!(fugue, [NewWindow]);

/// How far each further window is moved from the active one, so they do not hide each other.
const CASCADE: f32 = 28.0;

struct Open {
    /// Read by the macOS menu bar's actions to find the frame of the active window.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    window: WindowId,
    pool_id: &'static str,
    frame: WeakEntity<AppFrame>,
}

/// What every main window is built from, and which ones are open.
struct MainWindows {
    launched: Instant,
    store: Entity<SessionStore>,
    starter: Option<Entity<HostStart>>,
    demo: bool,
    open: Vec<Open>,
}

impl Global for MainWindows {}

pub(crate) fn install(launched: Instant, store: Entity<SessionStore>, starter: Option<Entity<HostStart>>, demo: bool, cx: &mut App) {
    cx.set_global(MainWindows { launched, store, starter, demo, open: Vec::new() });
    cx.bind_keys([KeyBinding::new(crate::shortcuts::NEW_WINDOW.keys, NewWindow, None)]);
    cx.on_action(|_: &NewWindow, cx| open_new(cx));
}

/// Draws every window's title bar again after a window opened or closed, since New window is off when none is free.
pub(crate) fn refresh(cx: &mut App) {
    cx.defer(|cx| {
        // A window that closed leaves the list. A reopen right after a close may skip its id until this has run.
        if cx.has_global::<MainWindows>() {
            cx.global_mut::<MainWindows>().open.retain(|o| o.frame.upgrade().is_some());
        }
        let frames: Vec<Entity<AppFrame>> =
            cx.try_global::<MainWindows>().map(|w| w.open.iter().filter_map(|o| o.frame.upgrade()).collect()).unwrap_or_default();
        for frame in frames {
            frame.update(cx, |_, cx| cx.notify());
        }
    });
}

/// The pool ids of the windows that are open.
fn open_ids(cx: &App) -> Vec<&'static str> {
    cx.try_global::<MainWindows>()
        .map(|windows| windows.open.iter().filter(|o| o.frame.upgrade().is_some()).map(|o| o.pool_id).collect())
        .unwrap_or_default()
}

/// False when every id of the pool is in use: New window is disabled then.
pub(crate) fn can_open_more(cx: &App) -> bool {
    lowest_free_window_id(&open_ids(cx)).is_some()
}

/// The frame of a main window, for the menu bar's actions.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn frame_of(window: WindowId, cx: &App) -> Option<Entity<AppFrame>> {
    let windows = cx.try_global::<MainWindows>()?;
    windows.open.iter().find(|o| o.window == window).and_then(|o| o.frame.upgrade())
}

/// New window: opens a window with the lowest free id (none when every id is open). It runs after the current dispatch, because
/// the active window cannot be asked for its place while it is being updated.
pub(crate) fn open_new(cx: &mut App) {
    cx.defer(|cx| {
        if let Some(pool_id) = lowest_free_window_id(&open_ids(cx)) {
            open(pool_id, cx);
        }
    });
}

/// The Dock icon of a running app with no window opens the main window again.
pub(crate) fn reopen_main(cx: &mut App) {
    if cx.windows().is_empty() {
        open_new(cx);
    }
}

fn open(pool_id: &'static str, cx: &mut App) {
    let Some(windows) = cx.try_global::<MainWindows>() else { return };
    let init = FrameInit {
        launched: windows.launched,
        store: windows.store.clone(),
        starter: windows.starter.clone(),
        window_id: pool_id,
        demo: windows.demo,
    };
    // The first window is centred; the others sit below and to the right of the active one.
    let shift = cx.active_window().and_then(|active| active.update(cx, |_, window, _| window.bounds().origin).ok());
    let mut bounds = Bounds::centered(None, size(screen_px(1520.0), screen_px(980.0)), cx);
    if let (false, Some(origin)) = (is_main_window(pool_id), shift) {
        bounds.origin = point(origin.x + screen_px(CASCADE), origin.y + screen_px(CASCADE));
    }
    let options = window_options(bounds);
    let opened = window_identity::open(cx, options, move |window, cx| {
        window.set_window_title(menus::APP_NAME);
        let store = init.store.clone();
        let frame = cx.new(|cx| AppFrame::new(init, window, cx));
        let window_id = window.window_handle().window_id();
        cx.global_mut::<MainWindows>().open.push(Open { window: window_id, pool_id, frame: frame.downgrade() });
        // The Settings window reads the store of the app (one for all windows).
        settings_window::register(&store, cx);
        refresh(cx);
        cx.new(|cx| Root::new(frame, window, cx))
    });
    opened.detach_and_log_err(cx);
}

fn window_options(bounds: Bounds<Pixels>) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        // Not zoomed: at a large text size that minimum would be wider than many screens. The content scrolls instead.
        window_min_size: Some(size(screen_px(960.0), screen_px(600.0))),
        window_decorations: Some(WindowDecorations::Client),
        inactive_frame_interval: Some(ui_kit::FRAME_BEHIND),
        // Centre the 12px macOS traffic lights inside the 36px title bar (TitleBar adds a 1px bottom border, leaving 35px).
        titlebar: Some(TitlebarOptions {
            traffic_light_position: Some(point(screen_px(12.0), screen_px(10.5))),
            ..TitleBar::title_bar_options()
        }),
        ..TitleBar::window_options()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window nobody is typing in still shows that the agent works, and does not draw at 30 a second to do it.
    #[gpui::test]
    fn a_window_that_is_not_in_front_is_drawn_at_most_ten_times_a_second(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            let options = window_options(Bounds::centered(None, size(screen_px(1520.0), screen_px(980.0)), cx));
            assert_eq!(options.inactive_frame_interval, Some(std::time::Duration::from_millis(100)));
        });
    }
}
