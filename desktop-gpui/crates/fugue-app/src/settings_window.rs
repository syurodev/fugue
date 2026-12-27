//! The Settings window (FUG-428): a non-modal singleton auxiliary window around `SettingsView`.
//!
//! Security & lifecycle invariants:
//! - It opens only while the app is live and the vault is known to be Unlocked. A locked, unread or unknown vault
//!   refuses the request, and a window that is open when the vault stops being Unlocked removes itself and draws
//!   nothing in the meantime, so no setting is readable or writable behind the gate.
//! - A second request focuses the open window instead of opening another.
//! - The window title is the active pane's name; the pane is remembered for the process by the module.
//! - Background mode goes through the `BackgroundMode` port over `fugue-native`; its failures carry no text.

use std::path::PathBuf;
use std::rc::Rc;

use fugue_module_settings::{BackgroundFailed, BackgroundMode, HostInfo, SettingsEvent, SettingsView};
use fugue_native::{background_marker_enabled, default_data_dir, set_background_enabled};
use fugue_store::SessionStore;
use gpui::prelude::*;
use gpui::{
    actions, div, size, AnyWindowHandle, App, Bounds, Entity, Global, KeyBinding, Pixels, SharedString, Size, Subscription, WeakEntity,
    Window, WindowBounds, WindowOptions,
};
use gpui_component::{Root, TitleBar};
use ui_kit::px;
use ui_kit::Tokens;

use crate::window_identity;

actions!(fugue, [OpenSettings]);

const WIDTH: f32 = 680.0;
const HEIGHT: f32 = 560.0;
const MIN_WIDTH: f32 = 560.0;
const MIN_HEIGHT: f32 = 440.0;

/// What a request to open Settings does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OpenDecision {
    /// The vault is not known to be unlocked: nothing opens.
    Refuse,
    FocusExisting,
    OpenNew,
}

pub(crate) fn open_decision(vault_open: bool, window_open: bool) -> OpenDecision {
    match (vault_open, window_open) {
        (false, _) => OpenDecision::Refuse,
        (true, true) => OpenDecision::FocusExisting,
        (true, false) => OpenDecision::OpenNew,
    }
}

/// The store the Settings window reads, and the window while one is open.
struct SettingsHost {
    store: WeakEntity<SessionStore>,
    window: Option<AnyWindowHandle>,
    /// A window was asked for and is not built yet: a request now has nothing to open and nothing to focus.
    opening: bool,
}

fn with_host(cx: &mut App, change: impl FnOnce(&mut SettingsHost)) {
    if cx.has_global::<SettingsHost>() {
        change(cx.global_mut::<SettingsHost>());
    }
}

impl Global for SettingsHost {}

/// Settings is offered while a real host is followed and its vault is Unlocked.
fn vault_open(store: &Entity<SessionStore>, cx: &App) -> bool {
    let store = store.read(cx);
    store.is_live() && !store.vault_blocks(cx)
}

pub(crate) fn install(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(crate::shortcuts::SETTINGS.keys, OpenSettings, None)]);
    cx.on_action(|_: &OpenSettings, cx| open_settings(cx));
}

/// Tells the Settings window which store to read. Called for each main window, the last one wins.
pub(crate) fn register(store: &Entity<SessionStore>, cx: &mut App) {
    let (window, opening) = cx.try_global::<SettingsHost>().map_or((None, false), |host| (host.window, host.opening));
    cx.set_global(SettingsHost { store: store.downgrade(), window, opening });
}

/// The rail button, the menu item and Cmd+, all end here.
pub(crate) fn open_settings(cx: &mut App) {
    let Some(host) = cx.try_global::<SettingsHost>() else { return };
    let Some(store) = host.store.upgrade() else { return };
    if host.opening {
        return;
    }
    let existing = host.window.filter(|handle| cx.windows().contains(handle));
    match open_decision(vault_open(&store, cx), existing.is_some()) {
        OpenDecision::Refuse => {}
        OpenDecision::FocusExisting => {
            if let Some(handle) = existing {
                let _ = handle.update(cx, |_, window, _| window.activate_window());
            }
        }
        OpenDecision::OpenNew => open_window(store, cx),
    }
}

/// The app leaves with its last main window: Settings alone does not keep it running.
pub(crate) fn close_orphan(cx: &mut App) {
    let Some(handle) = cx.try_global::<SettingsHost>().and_then(|host| host.window) else { return };
    if cx.windows() == [handle] {
        let _ = handle.update(cx, |_, window, _| window.remove_window());
    }
}

struct MarkerBackground {
    data_dir: PathBuf,
}

impl BackgroundMode for MarkerBackground {
    fn is_enabled(&self) -> Result<bool, BackgroundFailed> {
        background_marker_enabled(&self.data_dir).map_err(|_| BackgroundFailed)
    }

    fn set_enabled(&self, on: bool) -> Result<(), BackgroundFailed> {
        set_background_enabled(&self.data_dir, on).map_err(|_| BackgroundFailed)
    }
}

/// Used when no data directory can be found: every call fails, and the pane says so.
struct NoBackground;

impl BackgroundMode for NoBackground {
    fn is_enabled(&self) -> Result<bool, BackgroundFailed> {
        Err(BackgroundFailed)
    }

    fn set_enabled(&self, _: bool) -> Result<(), BackgroundFailed> {
        Err(BackgroundFailed)
    }
}

fn host_info() -> HostInfo {
    match default_data_dir() {
        Ok(dir) => HostInfo { data_dir: Some(dir.display().to_string()), background: Rc::new(MarkerBackground { data_dir: dir }) },
        Err(_) => HostInfo { data_dir: None, background: Rc::new(NoBackground) },
    }
}

fn open_window(store: Entity<SessionStore>, cx: &mut App) {
    // Larger with the text size, but never larger than the screen.
    let screen = cx.primary_display().map(|display| display.bounds().size);
    let fit = |wanted: Size<Pixels>| screen.map_or(wanted, |screen| size(wanted.width.min(screen.width), wanted.height.min(screen.height)));
    let bounds = Bounds::centered(None, fit(size(px(WIDTH), px(HEIGHT))), cx);
    // macOS draws the title bar itself; elsewhere the Kit's client-side one is used.
    let base = if cfg!(target_os = "macos") { WindowOptions::default() } else { TitleBar::window_options() };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(fit(size(px(MIN_WIDTH), px(MIN_HEIGHT)))),
        ..base
    };
    with_host(cx, |host| host.opening = true);
    let opened = window_identity::open(cx, options, move |window, cx| {
        with_host(cx, |host| {
            host.window = Some(window.window_handle());
            host.opening = false;
        });
        let view = cx.new(|cx| SettingsView::new(store.clone(), host_info(), window, cx));
        let root = cx.new(|cx| SettingsRoot::new(view, store, window, cx));
        cx.new(|cx| Root::new(root, window, cx))
    });
    cx.spawn(async move |cx| {
        if opened.await.is_err() {
            cx.update(|cx| with_host(cx, |host| host.opening = false));
        }
    })
    .detach();
}

/// The window's content: the view under a title, closed the moment the vault stops being Unlocked.
struct SettingsRoot {
    view: Entity<SettingsView>,
    store: Entity<SessionStore>,
    title: SharedString,
    _subscriptions: Vec<Subscription>,
}

impl SettingsRoot {
    fn new(view: Entity<SettingsView>, store: Entity<SessionStore>, window: &mut Window, cx: &mut gpui::Context<Self>) -> Self {
        let title: SharedString = view.read(cx).pane().title().into();
        window.set_window_title(&title);
        let vault = store.read(cx).vault().clone();
        let subscriptions = vec![
            cx.subscribe_in(&view, window, |this, _, event: &SettingsEvent, window, cx| {
                let SettingsEvent::PaneChanged(pane) = event;
                // The choice is saved with the window's layout, so the next launch opens on it.
                let layout = this.store.read(cx).settings_layout(cx);
                if let Some(layout) = layout {
                    layout.update(cx, |layout, cx| layout.set_settings_pane(pane.key(), cx));
                }
                this.title = pane.title().into();
                window.set_window_title(&this.title);
                cx.notify();
            }),
            cx.observe_in(&vault, window, |this, _, window, cx| {
                if !vault_open(&this.store, cx) {
                    window.remove_window();
                }
            }),
            cx.on_release(|_, cx| with_host(cx, |host| host.window = None)),
        ];
        Self { view, store, title, _subscriptions: subscriptions }
    }
}

impl Render for SettingsRoot {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        if !vault_open(&self.store, cx) {
            return div().into_any_element();
        }
        let t = Tokens::of(cx);
        let frame = gpui_component::v_flex().size_full().bg(t.canvas_bg);
        let frame = if cfg!(target_os = "macos") {
            frame
        } else {
            frame.child(TitleBar::new().bg(t.app_bg).child(div().text_size(px(12.0)).text_color(t.fg_muted).child(self.title.clone())))
        };
        frame.child(div().flex_1().min_h_0().child(self.view.clone())).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_locked_unread_or_unknown_vault_blocks_opening_even_with_a_window_open() {
        assert_eq!(open_decision(false, false), OpenDecision::Refuse);
        assert_eq!(open_decision(false, true), OpenDecision::Refuse);
    }

    #[test]
    fn a_second_request_focuses_the_open_window_instead_of_opening_another() {
        assert_eq!(open_decision(true, true), OpenDecision::FocusExisting);
        assert_eq!(open_decision(true, false), OpenDecision::OpenNew);
    }
}
