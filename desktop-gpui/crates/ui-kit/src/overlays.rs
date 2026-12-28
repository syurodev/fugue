//! What floats over a window from the Kit layer (a shell dialog, a context menu) and how it is taken down (FUG-450).
//!
//! A window that must show nothing but one screen (the vault gate) calls `bar_overlays(true, ..)` while it draws that
//! screen: in the same frame no shell dialog or menu is painted, none can be opened, and the open ones are closed with
//! no exit animation, so nothing they held stays on screen.

use std::collections::HashMap;

use gpui::{App, FocusHandle, Global, WeakFocusHandle, Window, WindowId};
use gpui_component::dialog::DialogId;
use gpui_component::WindowExt as _;

/// What a dismissed dialog does so that it paints nothing more.
type Dismiss = Box<dyn FnOnce(&mut App)>;

#[derive(Default)]
struct PerWindow {
    barred: bool,
    /// Counts the dismissals. A menu opened before the last one is stale.
    epoch: u64,
    /// The shell dialog or the lightbox: a window has one of them at most.
    dialog: Option<(DialogId, Dismiss)>,
    /// The focus of the last context menu opened: it is open while that holds the keyboard.
    menu: Option<WeakFocusHandle>,
}

#[derive(Default)]
struct Overlays(HashMap<WindowId, PerWindow>);

impl Global for Overlays {}

fn of<'a>(window: &Window, cx: &'a mut App) -> &'a mut PerWindow {
    let id = window.window_handle().window_id();
    if !cx.default_global::<Overlays>().0.contains_key(&id) {
        // A window seen for the first time: forget those that closed.
        let open: Vec<WindowId> = cx.windows().iter().map(|window| window.window_id()).collect();
        cx.default_global::<Overlays>().0.retain(|id, _| open.contains(id));
    }
    cx.default_global::<Overlays>().0.entry(id).or_default()
}

pub(crate) fn barred(window: &Window, cx: &mut App) -> bool {
    of(window, cx).barred
}

pub(crate) fn epoch(window: &Window, cx: &mut App) -> u64 {
    of(window, cx).epoch
}

pub(crate) fn hold_dialog(id: DialogId, dismiss: Dismiss, window: &Window, cx: &mut App) {
    of(window, cx).dialog = Some((id, dismiss));
}

pub(crate) fn hold_menu(focus: &FocusHandle, window: &Window, cx: &mut App) {
    of(window, cx).menu = Some(focus.downgrade());
}

/// Whether a context menu has the keyboard: hover labels under it must not come up over it.
pub(crate) fn menu_open(window: &Window, cx: &mut App) -> bool {
    of(window, cx).menu.as_ref().and_then(WeakFocusHandle::upgrade).is_some_and(|focus| focus.is_focused(window))
}

/// Sets whether this window refuses shell dialogs and context menus. Call it on every draw of the window's root with
/// the current answer; turning it on also closes what is open.
pub fn bar_overlays(barred: bool, window: &mut Window, cx: &mut App) {
    let held = of(window, cx);
    let turned_on = barred && !held.barred;
    held.barred = barred;
    if turned_on {
        dismiss_overlays(window, cx);
    }
}

/// Closes this window's shell dialog and context menus now, with no animation. Other dialogs (the Command Palette)
/// are left alone. A submit that is still running is not stopped; its result is dropped.
pub fn dismiss_overlays(window: &mut Window, cx: &mut App) {
    let held = of(window, cx);
    held.epoch += 1;
    let Some((id, dismiss)) = held.dialog.take() else { return };
    dismiss(cx);
    // Deferred: this may be called while the window's root is drawing.
    window.defer(cx, move |window, cx| window.close_dialog_by_id(id, cx));
    window.refresh();
}
