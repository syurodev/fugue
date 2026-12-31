//! What a code block's painter is told (FUG-716): the tag the fence itself has, and the code as it was written. A bare
//! fence gets no tag written on it; the painter reads the language from the code.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use gpui::prelude::*;
use gpui::{div, Context, SharedString, TestAppContext, Window};
use gpui_base::text::CodeBlock;

use crate::code_copy::CodeCopy;

type Painted = Arc<Mutex<Vec<(Option<String>, String)>>>;

/// A message, and whether it is whole.
struct Message(SharedString, bool);

impl gpui::Render for Message {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let copy = CodeCopy {
            copied: Arc::new(|_, _| false),
            copy: Arc::new(|_, _, _| {}),
            group: "g".into(),
            hold: Arc::new(|_| {}),
            owner: "m".into(),
            copied_label: "".into(),
        };
        let spec = self.1.then(Default::default);
        div().w_full().child(crate::md_blocks::markdown("m", self.0.clone(), spec, copy))
    }
}

/// The tags and codes the painter is asked about when `text` is drawn.
fn painted(text: &str, cx: &mut TestAppContext) -> Vec<(Option<String>, String)> {
    let seen = Painted::default();
    let record = seen.clone();
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        let painter = move |block: &CodeBlock| {
            let asked = (block.lang().map(|l| l.to_string()), block.code().to_string());
            let mut seen = record.lock().unwrap_or_else(PoisonError::into_inner);
            if !seen.contains(&asked) {
                seen.push(asked);
            }
            Vec::new()
        };
        ui_kit::set_code_painter(painter, cx);
    });
    let text = SharedString::from(text.to_owned());
    let (_, cx) = cx.add_window_view(|_, _| Message(text, true));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
    let asked = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
    asked
}

fn asked(tag: Option<&str>, code: &str) -> (Option<String>, String) {
    (tag.map(str::to_owned), code.to_owned())
}

#[gpui::test]
fn a_bare_fence_reaches_the_painter_as_written(cx: &mut TestAppContext) {
    let text = "Run:\n\n```\ncd /home/me/app/demo\npython3 demo.py https://example.com\n```\n";
    assert_eq!(painted(text, cx), [asked(None, "cd /home/me/app/demo\npython3 demo.py https://example.com")]);
}

/// The closing fence is indented less than the item's content, so what CommonMark reads is not what it looks like;
/// nothing is added to any of it.
#[gpui::test]
fn nothing_is_written_into_the_code_of_an_oddly_closed_fence(cx: &mut TestAppContext) {
    let text = "1. Start:\n\n   ```\n   npm start\n  ```\n\n2. Check:\n\n   ```\n   curl localhost:80\n   ```\n";
    let seen = painted(text, cx);
    assert!(!seen.is_empty());
    for (tag, code) in seen {
        assert_eq!(tag, None);
        assert!(!code.contains("text") && !code.contains("bash"), "{code:?}");
    }
}

#[gpui::test]
fn a_named_fence_keeps_its_name(cx: &mut TestAppContext) {
    assert_eq!(painted("```rust\ngit status\n```\n", cx), [asked(Some("rust"), "git status")]);
}

/// Draws `text` as far as each of its prefixes in turn, in one view, and says for each whether the painter was asked
/// about a block, and whether a header named its language `bash`.
fn as_written(text: &str, cx: &mut TestAppContext) -> Vec<(String, bool, bool)> {
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        let painter = move |_: &CodeBlock| {
            count.fetch_add(1, Ordering::Relaxed);
            Vec::new()
        };
        ui_kit::set_code_painter(painter, cx);
    });
    let (view, cx) = cx.add_window_view(|_, _| Message("".into(), false));
    let ends = text.char_indices().map(|(at, c)| at + c.len_utf8());
    ends.map(|end| {
        let prefix = text.get(..end).unwrap_or_default().to_owned();
        let before = asked.load(Ordering::Relaxed);
        view.update(cx, |message, cx| {
            message.0 = prefix.clone().into();
            cx.notify();
        });
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
        let named = cx.debug_bounds("lang:bash").is_some();
        (prefix, asked.load(Ordering::Relaxed) > before, named)
    })
    .collect()
}

/// Every prefix is plain until the closing fence is there, and coloured from then on: one change, however the code so
/// far reads.
fn coloured_once(text: &str, closed_at: &str, named: bool, cx: &mut TestAppContext) {
    let closed_from = text.find(closed_at).map(|at| at + closed_at.len()).unwrap_or_default();
    let steps = as_written(text, cx);
    assert!(closed_from > 0 && steps.len() >= closed_from);
    for (prefix, painted, header) in &steps {
        if prefix.len() < closed_from {
            assert!(!painted && !header, "open: {prefix:?}");
        }
    }
    let closed = steps.iter().find(|(prefix, ..)| prefix.len() == closed_from);
    assert_eq!(closed.map(|(_, painted, header)| (*painted, *header)), Some((true, named)), "closed");
}

#[gpui::test]
fn a_bare_fence_is_plain_until_it_closes(cx: &mut TestAppContext) {
    coloured_once("```\ncd /home/me/app\nnpm install\nnpm run dev\n```\n", "dev\n```", true, cx);
}

#[gpui::test]
fn so_is_one_in_a_list_and_its_header_has_no_name_before_that(cx: &mut TestAppContext) {
    coloured_once("1. Look:\n\n   ```\n   git status\n   ```\n", "status\n   ```", true, cx);
}

#[gpui::test]
fn and_one_in_a_quote(cx: &mut TestAppContext) {
    coloured_once("> ```\n> git status\n> ```\n", "status\n> ```", true, cx);
}

/// `text` is drawn while it is written, then as a whole message.
fn coloured_only_once_whole(text: &'static str, cx: &mut TestAppContext) {
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        let painter = move |_: &CodeBlock| {
            count.fetch_add(1, Ordering::Relaxed);
            Vec::new()
        };
        ui_kit::set_code_painter(painter, cx);
    });
    let (view, cx) = cx.add_window_view(|_, _| Message(text.into(), false));
    for (whole, coloured) in [(false, false), (true, true)] {
        view.update(cx, |message, cx| {
            message.1 = whole;
            cx.notify();
        });
        // Twice: a whole message may be judged behind the screen before its parts are drawn.
        for _ in 0..2 {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
        }
        cx.run_until_parked();
        assert_eq!(asked.load(Ordering::Relaxed) > 0, coloured, "{text:?} whole: {whole}");
    }
}

#[gpui::test]
fn a_message_cut_off_inside_a_fence_is_coloured_once_it_is_whole(cx: &mut TestAppContext) {
    coloured_only_once_whole("```\ngit status", cx);
}

#[gpui::test]
fn so_is_one_cut_off_inside_a_fence_of_a_list(cx: &mut TestAppContext) {
    coloured_only_once_whole("1. Look:\n\n   ```\n   git status", cx);
}

/// Whether the painter is asked when `message` is drawn.
fn asked_of(message: Message, cx: &mut TestAppContext) -> bool {
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        let painter = move |_: &CodeBlock| {
            count.fetch_add(1, Ordering::Relaxed);
            Vec::new()
        };
        ui_kit::set_code_painter(painter, cx);
    });
    let (_, cx) = cx.add_window_view(|_, _| message);
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
    asked.load(Ordering::Relaxed) > 0
}

#[gpui::test]
fn indented_code_is_not_held_back_as_an_open_fence(cx: &mut TestAppContext) {
    assert!(asked_of(Message("Run:\n\n    git status\n".into(), false), cx));
}

#[gpui::test]
fn a_note_that_outlived_its_view_does_not_hold_back_another_block(cx: &mut TestAppContext) {
    let gone = "```\nabc\ngit status";
    ui_kit::note_writing("gone:0".into(), Some((gone.into(), crate::fences::left_open)));
    assert!(asked_of(Message("```\ngit status\n```".into(), true), cx));
}

#[gpui::test]
fn an_open_fence_whose_last_line_is_a_lone_angle_is_held(cx: &mut TestAppContext) {
    assert!(!asked_of(Message("```\n<a\n>".into(), false), cx));
}

#[gpui::test]
fn so_is_one_in_a_quote_that_ends_the_same_way(cx: &mut TestAppContext) {
    assert!(!asked_of(Message("> ```\n> <a\n> >".into(), false), cx));
}
