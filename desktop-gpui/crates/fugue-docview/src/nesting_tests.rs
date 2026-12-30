use gpui::{div, prelude::*, Context, TestAppContext, Window};

use super::*;
use crate::code_copy::CodeCopy;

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
        // The way every message and every piece of a document takes in.
        let view = crate::markdown("doc", self.0.clone().into(), None, copy);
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
        // Lines that only continue a paragraph, and closes that match nothing, keep what is open.
        "|*a *a *a *a *a *a *a *a\n".repeat(300),
        "2. *a *a *a *a *a *a *a *a\n".repeat(300).replacen("2. ", "x ", 1),
        "<div></x>".repeat(deep),
        format!("${}x{}$", "*a ".repeat(deep), " a*".repeat(deep)),
        ">".repeat(200_000),
    ];
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
    });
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
fn a_text_that_is_not_deep_is_left_byte_for_byte() {
    let generics: String = "    let held: Vec<Vec<String>> = *ptr **kw;\n".repeat(60);
    let ordinary = [
        "# A *title* with **bold** and `a * b` code\n\n- one\n  - two\n    1. three\n\n> > quoted 5 * 3 = 15, snake_case_name\n".to_owned(),
        // A table of many line breaks, and a grid of contributors.
        format!("| a | b |\n|---|---|\n{}", "| one<br>two<br/>three | <https://a.test> <img src=\"x\"> |\n".repeat(60)),
        format!(
            "<table>\n<tr>\n{}</tr>\n</table>\n",
            "<td align=\"center\"><a href=\"u\"><img src=\"p\" /><br /><sub><b>n</b></sub></a></td>\n".repeat(60)
        ),
        format!("<ul>\n{}</ul>\n", "<li>item\n".repeat(60)),
        // Code fenced inside a list and inside a quote, and indented code.
        format!("- step\n\n    ```rust\n{generics}    ```\n"),
        format!("> ```rust\n{}> ```\n", "> let a: Vec<Vec<u8>> = *b;\n".repeat(60)),
        format!("Text\n\n{generics}"),
        format!("```md\n{}x\n```\n", "- ".repeat(60)),
    ];
    for text in &ordinary {
        assert_eq!(tame(text), text.as_str());
    }
}

#[test]
fn a_text_too_deep_is_shown_whole_as_written() {
    let text = format!("Before ``` after\n\n{}x\n", ">".repeat(100));
    assert_eq!(tame(&text), format!("````text\n{text}````\n"));
}
