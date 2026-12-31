//! A file's menu is asked for where the file is named (FUG-715): by a right press, or by the menu key on the name that
//! has the keyboard. Nothing here opens or reads anything: the ask goes where a press on the name goes.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{canvas, AnyView, Bounds, Empty, Global, Keystroke, MouseButton, Pixels, Point, SharedString};
use gpui::{App, Div, KeyDownEvent, KeyUpEvent, PlatformInput, Window};
use gpui_component::tooltip::Tooltip;
use ui_kit::is_menu_key;

use fugue_store::TranscriptRowSpec;

use crate::file_refs::{self, FileTarget, OpenFile};

/// Where the last right press on a name was.
struct PressedAt(Point<Pixels>);
impl Global for PressedAt {}

/// The tooltip of a name that has a menu. Empty while the pointer has not moved since the right press: a tooltip on
/// its way would be drawn over the menu just opened.
pub fn file_tip(tip: SharedString, window: &mut Window, cx: &mut App) -> AnyView {
    if cx.try_global::<PressedAt>().is_some_and(|pressed| pressed.0 == window.mouse_position()) {
        return cx.new(|_| Empty).into();
    }
    Tooltip::new(tip).build(window, cx)
}

/// The destination of the link under the pointer: the pointer is over one at most.
#[derive(Default)]
struct Hovered(Option<SharedString>);
impl Global for Hovered {}

/// Set while the menu key presses the focused link.
#[derive(Default)]
struct Keyed(bool);
impl Global for Keyed {}

pub(crate) fn hovered(url: Option<&SharedString>, cx: &mut App) {
    cx.set_global(Hovered(url.cloned()));
}

/// What the menu key met first on its way up from the focus. The key is pressed on the focus only after `Name`, so what
/// nobody has spoken for is left alone.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Heard {
    #[default]
    Nothing,
    Name,
    Other,
}
impl Global for Heard {}

fn hear<E: InteractiveElement>(el: E, as_what: Heard) -> E {
    el.on_key_down(move |event, _, cx| {
        if is_menu_key(event) && cx.try_global::<Heard>().copied().unwrap_or_default() == Heard::Nothing {
            cx.set_global(as_what);
        }
    })
}

/// Around a text view, the only place a file's link lives. A footnote link lives there too and cannot be told apart
/// from outside the view: the menu key on one goes to its footnote, as Enter does.
pub(crate) fn may_name<E: InteractiveElement>(el: E) -> E {
    hear(el, Heard::Name)
}

/// Marks a control drawn inside a text view as no file's name. A control outside one needs no mark.
pub(crate) fn not_a_name<E: InteractiveElement>(el: E) -> E {
    hear(el, Heard::Other)
}

/// Whether the press of a link that runs now is the menu key's.
pub(crate) fn keyed(cx: &App) -> bool {
    cx.try_global::<Keyed>().is_some_and(|keyed| keyed.0)
}

/// The Markdown view draws its links itself and tells no key or right press apart from the outside, so the menu key is
/// given to the focused link as its Enter, marked.
fn press_focused(window: &mut Window, cx: &mut App) {
    let Ok(keystroke) = Keystroke::parse("enter") else { return };
    cx.set_global(Keyed(true));
    let down = KeyDownEvent { keystroke: keystroke.clone(), is_held: false, prefer_character_input: false };
    window.dispatch_event(PlatformInput::KeyDown(down), cx);
    window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
    cx.set_global(Keyed(false));
}

/// What is around the blocks of one message: a right press on a file's link asks for its menu, and so does the menu
/// key on the focused one.
pub(crate) fn area(el: Div, spec: std::sync::Arc<TranscriptRowSpec>, open: OpenFile) -> Div {
    el.on_mouse_down(MouseButton::Right, move |event, _, cx| {
        let url = cx.try_global::<Hovered>().and_then(|hovered| hovered.0.clone());
        let Some(target) = url.and_then(|url| file_refs::target(&spec, &url)) else { return };
        cx.stop_propagation();
        open(target.asking(event.position, false), cx);
    })
    .capture_key_down(|_, _, cx| cx.set_global(Heard::Nothing))
    .on_key_down(|event, window, cx| {
        if is_menu_key(event) && cx.try_global::<Heard>() == Some(&Heard::Name) {
            cx.stop_propagation();
            window.defer(cx, press_focused);
        }
    })
}

/// A right press on `el` asks for the menu of `target`.
pub fn menu_on_press<E: InteractiveElement>(el: E, target: FileTarget, folder: bool, open: OpenFile) -> E {
    el.on_mouse_down(MouseButton::Right, move |event, _, cx| {
        cx.stop_propagation();
        cx.set_global(PressedAt(event.position));
        open(target.clone().asking(event.position, folder), cx);
    })
}

/// The menu key on `el`, which has the keyboard, asks for the menu of `target` below it.
pub fn menu_on_key<E: InteractiveElement + ParentElement + Styled>(el: E, target: FileTarget, folder: bool, open: OpenFile) -> E {
    let drawn: Rc<Cell<Bounds<Pixels>>> = Rc::default();
    let seen = Rc::clone(&drawn);
    el.relative().child(canvas(move |bounds, _, _| seen.set(bounds), |_, (), _, _| ()).absolute().top_0().left_0().size_full()).on_key_down(
        move |event, _, cx| {
            if is_menu_key(event) {
                cx.stop_propagation();
                open(target.clone().asking(drawn.get().bottom_left(), folder), cx);
            }
        },
    )
}

#[cfg(test)]
#[path = "file_menu_tests.rs"]
mod tests;
