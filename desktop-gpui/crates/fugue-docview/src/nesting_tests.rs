use std::process::Command;

use gpui::{div, prelude::*, Context, TestAppContext, Window};

use super::*;
use crate::code_copy::CodeCopy;
use crate::gate::Verdicts;
use crate::md_blocks::{views, View};

/// Set for the child process of the drawing test.
const CHILD: &str = "FUGUE_TEST_DEEP_TEXT";

/// Texts nested too far, at least one of each way to nest.
fn hostile() -> Vec<String> {
    let deep = 600;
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
        format!("a {}x{}", "<q>".repeat(deep), "</q>".repeat(deep)),
        format!("{}x{}", "<ul><li>".repeat(deep), "</li></ul>".repeat(deep)),
        "<div>\n".to_owned() + &"<span><div></span>".repeat(deep),
        "<div></x>".repeat(4 * deep),
        format!("x {}\n2. y {}", "*a ".repeat(deep), " a*".repeat(deep)),
        format!("<pre>\n\n{}", "<span>\n\n".repeat(deep)),
        format!("$$\n```\n$$\n\n{}x", "- ".repeat(deep)),
        format!("a\r{}x", "- ".repeat(deep)),
        // What three imitations of the parser got wrong.
        "<div =\">".repeat(deep),
        "<!-- a --!><span>".repeat(deep),
        format!("<svg>{}", "<source>".repeat(deep)),
        format!("  ```\nx\n```\n{}x", "- ".repeat(deep)),
        format!("![a](b){}x", "- ".repeat(deep)),
        format!("> [!NOTE]\n> {}x", "- ".repeat(deep)),
        format!("\u{feff}{}x", "- ".repeat(deep)),
        format!("{}x\n\u{a0}\n{}", "*a ".repeat(deep), " a*".repeat(deep)),
        format!("{}x\r\n{}", "*a ".repeat(deep), " a*".repeat(deep)),
    ]
}

#[test]
fn a_text_nested_without_end_never_passes_the_count() {
    for (which, text) in hostile().iter().enumerate() {
        // Asked of each text a view is handed, as the gate asks.
        let parts = views(text);
        assert!(parts.iter().filter_map(View::text).any(|part| !plainly_shallow(part)), "text {which}");
    }
}

#[test]
fn what_is_usually_written_passes_the_count_or_the_parser() {
    let plain = [
        "# A *title* with **bold** and `a * b` code\n\n- one\n  - two\n    1. three\n\n> > 5 * 3 = 15, snake_case_name\n".to_owned(),
        // A hundred delimiters, a few to each run of lines.
        "Some **bold** and __more__ here.\n\n".repeat(40),
        "line\r\n".repeat(500),
        format!("```rust\n{}```\n", "let total = a + b;\n".repeat(300)),
    ];
    for (which, text) in plain.iter().enumerate() {
        assert!(plainly_shallow(text), "text {which}");
    }
    let read = [
        "- **step** with __two__ *marks* and a_b_c\n".repeat(300),
        format!("| a | b |\n|---|---|\n{}", "| **name** | one<br>two |\n".repeat(100)),
        "- runs <file> here\n".repeat(33),
        format!("Text\n\n```rust\n{}```\n", "let a: Vec<Vec<u8>> = <X>::new(**b);\n".repeat(100)),
    ];
    for (which, text) in read.iter().enumerate() {
        let text = SharedString::from(text.clone());
        assert!(!plainly_shallow(&text) && safe(&text) == Some(text.clone()), "text {which}");
    }
}

#[test]
fn only_the_block_of_crowded_html_is_written_out() {
    let grid = format!("<table>\n<tr>\n{}</tr>\n</table>", "<td><a href=\"u\"><b>n</b></a></td>\n".repeat(40));
    let text: SharedString = format!("Before **this**.\n\n{grid}\n\nAfter *that*.").into();
    let Some(shown) = safe(&text) else { panic!("refused") };
    assert!(shown.starts_with("Before **this**.\n\n") && shown.ends_with("\n\nAfter *that*."), "{shown}");
    assert!(shown.contains("shown as written") && shown.contains(&format!("```\n{grid}\n```")), "{shown}");
}

#[test]
fn a_line_that_would_hold_the_parser_up_is_not_read() {
    for unit in ["2. ", "> ", "[^a]: - - - "] {
        assert!(too_many_containers(&format!("{}x", unit.repeat(200))), "{unit}");
    }
    let usual = format!("{}\n{}x\n{}\n> > - 1. x", "-".repeat(300), " ".repeat(300), "- - -");
    assert!(!too_many_containers(&usual));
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
#[ignore = "the child process of the test below: without the check it dies"]
fn draw_in_child(cx: &mut TestAppContext) {
    if std::env::var(CHILD).is_err() {
        return;
    }
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        // The reader's thread, joined at once, so that each text is drawn in its turn.
        cx.default_global::<Verdicts>().run = Box::new(|job| {
            std::thread::scope(|scope| {
                let reader = std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(scope, move || job.run());
                assert!(reader.is_ok_and(|reader| reader.join().is_ok()));
            });
        });
    });
    let (host, cx) = cx.add_window_view(|_, _| Host(String::new()));
    for text in hostile() {
        host.update(cx, |host, cx| {
            host.0 = text;
            cx.notify();
        });
        for _ in 0..3 {
            cx.executor().advance_clock(std::time::Duration::from_millis(200));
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
