use std::process::Command;

use gpui::{div, prelude::*, Context, TestAppContext, Window};

use super::*;
use crate::code_copy::CodeCopy;

/// Set for the child process of the drawing test.
const CHILD: &str = "FUGUE_TEST_DEEP_TEXT";

/// Texts nested too far, at least one of each way to nest.
fn hostile() -> Vec<String> {
    let deep = 2000;
    let indented: String = (0..300).map(|n| format!("{}- x\n", "  ".repeat(n))).collect();
    let quoted: String = (0..300).map(|n| format!("> {}- x\n", " ".repeat(2 * n))).collect();
    vec![
        format!("{} x", ">".repeat(deep)),
        format!("{}x", "- ".repeat(deep)),
        format!("{}x", "1. ".repeat(deep)),
        format!("{}x", "> - ".repeat(deep)),
        format!("[^a]: {}x", "- ".repeat(deep)),
        indented,
        quoted,
        format!("{}x{}", "*a ".repeat(deep), " a*".repeat(deep)),
        format!("{}x{}", "~~a ".repeat(deep), " a~~".repeat(deep)),
        format!("{}x{}", "**a _b ".repeat(deep), " b_ a**".repeat(deep)),
        format!("${}x{}$", "*a ".repeat(deep), " a*".repeat(deep)),
        format!("{}x{}", "<div>".repeat(4 * deep), "</div>".repeat(4 * deep)),
        format!("a {}x{}", "<b>".repeat(deep), "</b>".repeat(deep)),
        format!("{}x{}", "<ul><li>".repeat(deep), "</li></ul>".repeat(deep)),
        // Crossed and stray closes, lines that only continue a paragraph, and HTML over blank lines.
        "<div>\n".to_owned() + &"<span><div></span>".repeat(deep),
        "<div></x>".repeat(4 * deep),
        "|*a *a *a *a a* a* a* a*\n".repeat(300),
        format!("x {}\n2. y {}", "*a ".repeat(deep), " a*".repeat(deep)),
        format!("<pre>\n\n{}", "<span>\n\n".repeat(deep)),
        format!("<!--\n```\n-->\n{}x", "<span>".repeat(deep)),
        format!("<div>\n```\n{}x", "<span>".repeat(deep)),
        format!("$$\n```\n$$\n\n{}x", "- ".repeat(deep)),
        format!("a\r{}x", "- ".repeat(deep)),
        // Texts an imitation of the HTML parser counts wrong.
        "<div =\">".repeat(deep),
        "<!-- a --!><span>".repeat(deep),
        "<select><iframe></select>".repeat(deep),
        "<x_></x>".repeat(deep),
        format!("<svg>{}", "<source>".repeat(deep)),
    ]
}

#[test]
fn a_text_nested_without_end_is_over_the_bound() {
    for (which, text) in hostile().iter().enumerate() {
        assert!(too_deep(text), "text {which}");
    }
}

#[test]
fn what_a_person_or_a_model_writes_is_under_the_bound() {
    let ordinary = [
        "# A *title* with **bold** and `a * b` code\n\n- one\n  - two\n    1. three\n\n> > 5 * 3 = 15, snake_case_name\n".to_owned(),
        // Long lists and tables with bold words.
        "- **step** with __two__ *marks* and a_b_c\n".repeat(300),
        format!("| a | b |\n|---|---|\n{}", "| **name** | value |\n".repeat(100)),
        format!("| a | b |\n|---|---|\n{}", "| one<br>two<br/>three | <img src=\"x\"> |\n".repeat(120)),
        // A grid of contributors, and placeholders that are never closed.
        format!("<table>\n<tr>\n{}</tr>\n</table>\n", "<td><a href=\"u\"><img src=\"p\"/><br/><sub><b>n</b></sub></a></td>\n".repeat(55)),
        "- runs <file> here\n".repeat(33),
        format!("| a |\n|---|\n{}", "| <path> |\n".repeat(33)),
        // Fenced code, whatever it holds.
        format!("Text\n\n```rust\n{}```\n", "let a: Vec<Vec<u8>> = <X>::new(**b);\n".repeat(300)),
        format!("```md\n{}x\n```\n", "- ".repeat(60)),
        "- - -\n".repeat(50),
        "line\r\n".repeat(500),
    ];
    for (which, text) in ordinary.iter().enumerate() {
        assert!(!too_deep(text), "text {which}");
    }
}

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
        // The way every message takes in.
        div().size(ui_kit::screen_px(600.0)).child(crate::markdown("doc", self.0.clone().into(), None, copy))
    }
}

/// Parses, converts and lays out, on the small stack of a test thread.
#[gpui::test]
#[ignore = "the child process of the test below: without the bound it dies"]
fn draw_in_child(cx: &mut TestAppContext) {
    if std::env::var(CHILD).is_err() {
        return;
    }
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let (host, cx) = cx.add_window_view(|_, _| Host(String::new()));
    for text in hostile() {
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
fn a_message_nested_without_end_is_drawn_and_the_client_lives() {
    let Ok(this) = std::env::current_exe() else { panic!("no test binary") };
    let child = Command::new(this).args(["--exact", "nesting::tests::draw_in_child", "--ignored"]).env(CHILD, "1").output();
    let Ok(child) = child else { panic!("the child did not start") };
    assert!(child.status.success(), "{}", String::from_utf8_lossy(&child.stderr));
    assert!(String::from_utf8_lossy(&child.stdout).contains("1 passed"));
}
