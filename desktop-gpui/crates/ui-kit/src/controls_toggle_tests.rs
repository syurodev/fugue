use gpui::prelude::*;
use gpui::{div, Context, FocusHandle, Modifiers, MouseButton, TestAppContext, Window};
use gpui_kit_assets::IconName as Lucide;

use super::{check_mark, toggle_icon_button};

/// The button in its two states.
struct Both;

impl gpui::Render for Both {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let off = toggle_icon_button("off", Lucide::TextWrap, "Wrap lines", false, cx, |_, _, _| {});
        div().child(off).child(toggle_icon_button("on", Lucide::TextWrap, "Wrap lines", true, cx, |_, _, _| {}))
    }
}

#[gpui::test]
fn a_toggle_keeps_its_name_and_says_whether_it_is_on(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        crate::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let (_, cx) = cx.add_window_view(|_, _| Both);
    cx.simulate_accessibility_activation();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let json = cx.update(|window, _| window.debug_a11y_tree_json()).unwrap_or_default();
    let tree: serde_json::Value = serde_json::from_str(&json).unwrap_or_default();
    let nodes = tree["nodes"].as_object().map(|nodes| nodes.values().collect::<Vec<_>>()).unwrap_or_default();
    let mut told: Vec<String> = nodes
        .iter()
        .filter(|node| node["aria"]["label"] == "Wrap lines")
        .map(|node| node["aria"]["toggled"].to_string().to_lowercase())
        .collect();
    told.sort_unstable();
    assert_eq!(told, ["\"false\"", "\"true\""], "{json}");
}

/// A focusable row list around a mark.
struct Marked(FocusHandle);

impl gpui::Render for Marked {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mark = div().debug_selector(|| "mark".into()).child(check_mark("tick", true, false));
        div().track_focus(&self.0).child(mark)
    }
}

#[gpui::test]
fn no_press_on_a_mark_takes_the_keyboard(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        crate::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let (view, cx) = cx.add_window_view(|_, cx| Marked(cx.focus_handle()));
    let list = view.read_with(cx, |view, _| view.0.clone());
    cx.update(|window, cx| window.focus(&list, cx));
    cx.run_until_parked();
    let at = cx.debug_bounds("mark").unwrap().center();
    for button in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
        cx.simulate_mouse_down(at, button, Modifiers::none());
        cx.simulate_mouse_up(at, button, Modifiers::none());
        cx.run_until_parked();
        assert!(cx.update(|window, _| list.is_focused(window)), "{button:?}");
    }
}
