//! Words added to a reply fade in, and only where the view asks for it.

use std::sync::Arc;
use std::time::Duration;

use gpui::{div, Context, Render, TestAppContext};

use super::*;

/// One step of the Kit's repaint of a fade.
const TICK: Duration = Duration::from_millis(40);

struct Host {
    text: SharedString,
    streams: bool,
    renders: usize,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        let copy = CodeCopy {
            copied: Arc::new(|_, _| false),
            copy: Arc::new(|_, _, _| {}),
            group: "test".into(),
            hold: Arc::new(|_| {}),
            owner: "test".into(),
            copied_label: "".into(),
        };
        let text = markdown("answer", self.text.clone(), None, copy);
        div().child(if self.streams { text.streaming() } else { text })
    }
}

/// How often the view is drawn again, with nothing else changing, after its text grew.
fn redraws_after_growth(streams: bool, reduced: bool, behind: bool, cx: &mut TestAppContext) -> usize {
    cx.update(|cx| {
        gpui_component::init(cx);
        cx.set_reduce_motion(reduced);
    });
    let (host, cx) = cx.add_window_view(|_, _| Host { text: "One".into(), streams, renders: 0 });
    // The test platform opens a window behind, where nothing moves.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    if behind {
        cx.deactivate_window();
    }
    host.update(cx, |host, cx| {
        host.text = "One two three".into();
        cx.notify();
    });
    cx.run_until_parked();
    let drawn = host.read_with(cx, |host, _| host.renders);
    cx.executor().advance_clock(TICK);
    cx.run_until_parked();
    host.read_with(cx, |host, _| host.renders) - drawn
}

#[gpui::test]
fn words_added_to_a_streamed_text_are_repainted_while_they_fade(cx: &mut TestAppContext) {
    assert!(redraws_after_growth(true, false, false, cx) > 0, "the new words do not fade");
}

#[gpui::test]
fn a_text_that_does_not_stream_shows_its_words_at_once(cx: &mut TestAppContext) {
    assert_eq!(redraws_after_growth(false, false, false, cx), 0);
}

#[gpui::test]
fn reduced_motion_shows_added_words_at_once(cx: &mut TestAppContext) {
    assert_eq!(redraws_after_growth(true, true, false, cx), 0);
}

#[gpui::test]
fn a_window_behind_shows_added_words_at_once(cx: &mut TestAppContext) {
    assert_eq!(redraws_after_growth(true, false, true, cx), 0);
}
