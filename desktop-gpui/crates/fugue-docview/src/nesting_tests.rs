use gpui::{div, prelude::*, Context, TestAppContext, Window};

use super::*;
use crate::code_copy::CodeCopy;
use crate::links;

struct Host(String);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let copy = CodeCopy {
            copied: std::sync::Arc::new(|_, _| false),
            copy: std::sync::Arc::new(|_, _, _| {}),
            group: "g".into(),
            hold: std::sync::Arc::new(|_| {}),
            owner: "o".into(),
            copied_label: Default::default(),
        };
        let view = links::markdown("doc", self.0.clone().into(), None, copy, 0, Default::default());
        div().size(ui_kit::screen_px(600.0)).child(view)
    }
}

/// Parses, converts and lays out, on the small stack of a test thread.
#[gpui::test]
fn a_text_nested_without_end_is_drawn_and_not_a_stack_overflow(cx: &mut TestAppContext) {
    let deep = 2000;
    let indented: String = (0..300).map(|n| format!("{}- x\n", "  ".repeat(n))).collect();
    let hostile = [
        format!("{} x", ">".repeat(deep)),
        format!("{}x", "- ".repeat(deep)),
        format!("{}x", "1. ".repeat(deep)),
        format!("{}x{}", "> - ".repeat(deep), ""),
        indented,
        format!("{}x{}", "*a ".repeat(deep), " a*".repeat(deep)),
        format!("{}x{}", "~~a ".repeat(deep), " a~~".repeat(deep)),
        format!("{}x{}", "**a _b ".repeat(deep), " b_ a**".repeat(deep)),
        format!("{}x{}", "[".repeat(deep), "](a)".repeat(deep)),
        format!("{}x{}", "![".repeat(deep), "](a)".repeat(deep)),
        format!("{}x{}", "<div>".repeat(deep), "</div>".repeat(deep)),
        format!("a {}x{}", "<b>".repeat(deep), "</b>".repeat(deep)),
        format!("{}x{}", "<ul><li>".repeat(deep), "</li></ul>".repeat(deep)),
    ];
    cx.update(gpui_component::init);
    let (host, cx) = cx.add_window_view(|_, _| Host(String::new()));
    for text in hostile {
        host.update(cx, |host, cx| {
            host.0 = text;
            cx.notify();
        });
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
        }
    }
}

#[test]
fn what_a_person_writes_is_left_as_it_is() {
    let text = "# A *title* with **bold** and `a * b` code\n\n- one\n  - two\n    1. three\n\n> > quoted 5 * 3 = 15, snake_case_name\n\n```md\n- - - - - - - - - - - - - - - - - - - - x\n```\n\n<details><summary>more</summary></details>\n";
    assert!(matches!(tame(text), Cow::Borrowed(_)));
    let deep = format!("{}x", "> ".repeat(40));
    assert_eq!(tame(&deep).matches("\\>").count(), 1);
}
