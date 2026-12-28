//! A surface over the window with no title or buttons of its own, for a picture the reader opened (FUG-683). It is the
//! Kit's `Dialog`: the dim layer, the focus trap and focus return, Escape, a click outside, and a fade in and out that
//! reduced motion skips. A window that bars overlays closes it with the others.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{AnyElement, App, Pixels, Size, Window};
use gpui_component::dialog::DialogEntrance;
use gpui_component::WindowExt as _;

use crate::overlays;
use crate::px;
use crate::screen_px;
use crate::theme::{Tokens, RADIUS_PANEL};

/// Opens the surface in the middle of the window. `size` and `content` are asked on every draw, the closing ones too.
/// `false`: a dialog is already up or overlays are barred, and nothing happened.
pub fn open_lightbox(
    size: impl Fn(&mut Window, &mut App) -> Size<Pixels> + 'static,
    content: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    if overlays::barred(window, cx) || window.has_active_dialog(cx) {
        return false;
    }
    let dismissed = Rc::new(Cell::new(false));
    let held = dismissed.clone();
    let id = window.open_dialog(cx, move |dialog, window, cx| {
        // Barred or dismissed: nothing of it is painted, not even the dim layer.
        if overlays::barred(window, cx) || held.get() {
            return dialog.invisible().overlay(false).close_button(false).entrance(DialogEntrance::None);
        }
        let size = size(window, cx);
        let top = ((window.viewport_size().height - size.height) / 2.).max(screen_px(0.0));
        dialog
            .close_button(false)
            .entrance(DialogEntrance::Fade)
            .overlay_closable(true)
            .w(size.width)
            .margin_top(top)
            .p_0()
            .rounded(px(RADIUS_PANEL))
            .border_color(Tokens::of(cx).border_subtle)
            .child(content(window, cx))
    });
    overlays::hold_dialog(id, Box::new(move |_| dismissed.set(true)), window, cx);
    true
}
