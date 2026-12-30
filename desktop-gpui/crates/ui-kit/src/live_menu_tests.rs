use std::cell::RefCell;
use std::rc::Rc;

use gpui::{div, point, Context, Modifiers, MouseButton, TestAppContext};
use gpui_component::menu::PopupMenuItem;
use gpui_component::Root;

use super::*;
use crate::controls::{icon_button, ButtonKind, ControlSize};

struct Host {
    listed: SharedString,
    built: Rc<RefCell<Vec<SharedString>>>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let button =
            icon_button("all", ButtonKind::Ghost, gpui_kit_assets::IconName::ChevronDown, "All", ControlSize::Compact, cx, |_, _, _| {});
        let (built, listed) = (self.built.clone(), self.listed.clone());
        let build: MenuBuilder = Rc::new(move |menu, _, _| {
            built.borrow_mut().push(listed.clone());
            menu.item(PopupMenuItem::new(listed.clone()))
        });
        div().size(crate::px(400.0)).child(live_menu("menu", button, self.listed.clone(), build))
    }
}

#[gpui::test]
fn an_open_menu_is_built_again_when_its_rows_change(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        crate::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let built: Rc<RefCell<Vec<SharedString>>> = Rc::default();
    let mut host = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|_| Host { listed: "two files".into(), built: built.clone() });
        host = Some(view.clone());
        Root::new(view, window, cx)
    });
    let host = host.unwrap();
    let frame = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
    };
    frame(cx);
    let at = point(crate::px(8.0), crate::px(8.0));
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
    frame(cx);
    frame(cx);
    assert_eq!(built.borrow().as_slice(), ["two files"]);
    host.update(cx, |host, cx| {
        host.listed = "one file".into();
        cx.notify();
    });
    frame(cx);
    frame(cx);
    assert_eq!(built.borrow().as_slice(), ["two files", "one file"]);
}
