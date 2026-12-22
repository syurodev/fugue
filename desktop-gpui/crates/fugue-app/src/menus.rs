//! Native macOS menu bar and its app/window action handlers (FUG-424).
//!
//! Security & lifecycle invariants:
//! - `Quit` calls `cx.quit()` so the `on_app_quit` hook in `main.rs` drops the background lease cleanly.
//! - `New Window` (File) opens another main window with the lowest free pool id (`main_windows.rs`); it is off with all ids open.
//! - `ToggleSidebar` delegates to `AppFrame::toggle_sidebar`, which is a no-op while `self.gated(cx)` is true.
//! - Standard Edit items pair `gpui_component::input` actions with `OsAction`, so Cocoa responder validation
//!   and `gpui-component`'s own masked-input handling both stay intact.

use gpui::App;

pub(crate) const APP_NAME: &str = "Fugue";

#[cfg(target_os = "macos")]
mod macos {
    use gpui::{actions, App, KeyBinding, Menu, MenuItem, OsAction, SystemMenuType};
    use gpui_component::input;

    use super::APP_NAME;
    use crate::main_windows::NewWindow;
    use crate::settings_window::OpenSettings;
    use crate::zoom::{ActualSize, ZoomIn, ZoomOut};

    actions!(fugue, [Hide, HideOthers, ShowAll, Quit, ToggleSidebar, MinimizeWindow, ZoomWindow, CloseWindow]);

    pub(super) fn install(cx: &mut App) {
        cx.bind_keys([
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-h", Hide, None),
            KeyBinding::new("cmd-alt-h", HideOthers, None),
            KeyBinding::new("cmd-m", MinimizeWindow, None),
            KeyBinding::new("cmd-w", CloseWindow, None),
            KeyBinding::new(crate::shortcuts::SIDEBAR.keys, ToggleSidebar, None),
        ]);

        cx.on_action(|_: &Hide, cx| cx.hide());
        cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
        cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &MinimizeWindow, cx| with_active_window(cx, |window| window.minimize_window()));
        cx.on_action(|_: &ZoomWindow, cx| with_active_window(cx, |window| window.zoom_window()));
        cx.on_action(|_: &CloseWindow, cx| with_active_window(cx, |window| window.remove_window()));
        cx.on_action(|_: &ToggleSidebar, cx| toggle_active_sidebar(cx));

        cx.set_menus(app_menus());
    }

    /// Runs `action` on the active window once the current dispatch has ended. A global action runs while its window
    /// is being updated (gpui takes the window out of the app for that), so updating it from the handler finds no
    /// window and fails: the work is deferred, and the active window is looked up then.
    fn with_active_window(cx: &mut App, action: impl FnOnce(&mut gpui::Window) + 'static) {
        cx.defer(move |cx| {
            let Some(window) = cx.active_window() else { return };
            if let Err(err) = window.update(cx, |_, window, _| action(window)) {
                eprintln!("could not run a window action: {err}");
            }
        });
    }

    fn toggle_active_sidebar(cx: &mut App) {
        let Some(window) = cx.active_window() else {
            return;
        };
        let target_id = window.window_id();
        let frame = crate::main_windows::frame_of(target_id, cx);
        if let Some(frame) = frame {
            frame.update(cx, |this, cx| this.toggle_sidebar(cx));
        }
    }

    fn app_menus() -> Vec<Menu> {
        vec![
            Menu::new(APP_NAME).items([
                MenuItem::action("Settings...", OpenSettings),
                MenuItem::separator(),
                MenuItem::os_submenu("Services", SystemMenuType::Services),
                MenuItem::separator(),
                MenuItem::action(format!("Hide {APP_NAME}"), Hide),
                MenuItem::action("Hide Others", HideOthers),
                MenuItem::action("Show All", ShowAll),
                MenuItem::separator(),
                MenuItem::action(format!("Quit {APP_NAME}"), Quit),
            ]),
            Menu::new("File").items([MenuItem::action("New Window", NewWindow)]),
            Menu::new("Edit").items([
                MenuItem::os_action("Undo", input::Undo, OsAction::Undo),
                MenuItem::os_action("Redo", input::Redo, OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action("Cut", input::Cut, OsAction::Cut),
                MenuItem::os_action("Copy", input::Copy, OsAction::Copy),
                MenuItem::os_action("Paste", input::Paste, OsAction::Paste),
                MenuItem::os_action("Select All", input::SelectAll, OsAction::SelectAll),
            ]),
            Menu::new("View").items([
                MenuItem::action("Toggle Sidebar", ToggleSidebar),
                MenuItem::separator(),
                MenuItem::action("Actual Size", ActualSize),
                MenuItem::action("Zoom In", ZoomIn),
                MenuItem::action("Zoom Out", ZoomOut),
            ]),
            Menu::new("Window").items([
                MenuItem::action("Minimize", MinimizeWindow),
                MenuItem::action("Zoom", ZoomWindow),
                MenuItem::separator(),
                MenuItem::action("Close Window", CloseWindow),
            ]),
        ]
    }
}

/// Installs the native application menu bar and its action handlers (macOS only).
pub(crate) fn install(cx: &mut App) {
    #[cfg(target_os = "macos")]
    macos::install(cx);
    #[cfg(not(target_os = "macos"))]
    let _ = cx;
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use gpui::{Empty, TestAppContext};

    use super::macos::{install, CloseWindow};

    #[gpui::test]
    fn closing_the_active_window_from_a_global_action_really_closes_it(cx: &mut TestAppContext) {
        cx.update(install);
        let window = cx.add_window(|_, _| Empty);
        window.update(cx, |_, window, _| window.activate_window()).unwrap();
        assert_eq!(cx.update(|cx| cx.windows().len()), 1);
        assert!(cx.update(|cx| cx.active_window().is_some()), "the test window is not active");
        cx.dispatch_action(window.into(), CloseWindow);
        cx.run_until_parked();
        assert!(cx.update(|cx| cx.windows().is_empty()), "the window is still open");
    }
}
