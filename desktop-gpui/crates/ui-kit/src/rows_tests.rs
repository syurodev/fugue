use std::cell::Cell;
use std::rc::Rc;

use gpui::{div, Context, KeyDownEvent, KeyUpEvent, Keystroke, Render, TestAppContext, Window};

use super::*;

/// One focusable thing inside a box that hears keys itself, as a list or a page does.
struct Host {
    pressed: Rc<Cell<u32>>,
    heard: Rc<Cell<u32>>,
    line: bool,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (pressed, heard) = (self.pressed.clone(), self.heard.clone());
        let press = move || pressed.set(pressed.get() + 1);
        let held = match self.line {
            true => {
                let area = crate::MarkArea { width: 40.0, height: 12.0, line_left: 0.0, line_top: 3.0, line_width: 40.0 };
                crate::deleted_line("line", "Show", area, move |_, _| press(), cx)
            }
            false => pressable(div().id("row").w_full().h_8(), move |_| press(), cx),
        };
        div().on_key_down(move |_, _, _| heard.set(heard.get() + 1)).child(held)
    }
}

#[gpui::test]
fn one_key_stroke_is_one_press_and_stays_with_what_is_pressed(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        crate::apply(gpui_component::ThemeMode::Dark, cx);
    });
    for line in [false, true] {
        let (pressed, heard) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let host = Host { pressed: pressed.clone(), heard: heard.clone(), line };
        let (_, cx) = cx.add_window_view(|_, _| host);
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.focus_next(cx);
            window.draw(cx).clear(cx);
        });
        for (stroke, key) in ["enter", "space"].into_iter().enumerate() {
            let keystroke = Keystroke::parse(key).unwrap();
            cx.simulate_event(KeyDownEvent { keystroke: keystroke.clone(), is_held: false, prefer_character_input: false });
            cx.simulate_event(KeyUpEvent { keystroke });
            assert_eq!(pressed.get(), stroke as u32 + 1, "{key}, line: {line}");
        }
        assert_eq!(heard.get(), 0, "line: {line}");
    }
}
