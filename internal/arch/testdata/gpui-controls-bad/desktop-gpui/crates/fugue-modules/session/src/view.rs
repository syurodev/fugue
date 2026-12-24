//! A comment may mention Button::new("x") and .rounded(px(8.0)) without drawing one.
use gpui_component::button::Button;
use gpui_component::input::{
    Input as Field,
    InputEvent,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{h_flex, Sizable as _};
use gpui_component::input::{Textarea, TextareaState};
use gpui_component::*;
fn controls() {
    let a = gpui_component::input::Input::new(&state);
    let b = Textarea::new(&state);
    let c = x.with_size(Size::Small);
    let d = y.rounded(px(8.0));
    let e = Select::new(&state);
    let f = button.small();
    let g = row.input_h(size);
    let h = button.large();
    let i = button.xsmall();
    let ok1 = "Button::new(1) .rounded(px(8.0)) use gpui_component::Sizable";
    let ok2 = y.rounded(px(RADIUS_ROW)); // Button::new(2) .small()
    let ok3 = InputState::new(window, cx);
    let ok4 = text_input(&state, ControlSize::Default);
    let ok5 = url("https://example.com").rounded(px(RADIUS_CARD));
}
use gpui_component::dialog::{Dialog, AlertDialog};
use gpui_component::menu::{ContextMenuExt as _, PopupMenu};
use gpui_component::tab::{Tab, TabBar};
fn overlays() {
    window.open_dialog(cx, build);
    window.open_alert_dialog(cx, build);
    let f = row.context_menu(build);
    ui_kit::open_dialog(spec, window, cx);
    let ok6 = closable_tabs("files", tabs, active, on_event);
}
use gpui_component::table::TableState;
