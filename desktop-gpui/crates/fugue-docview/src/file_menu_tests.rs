//! What the menu key does on the links of a message (FUG-715).

use std::sync::{Arc, Mutex};

use fugue_store::{TranscriptFileRefAnnotation, TranscriptLinkAnnotation, TranscriptRowSpec, TranscriptTextAnnotations};
use gpui::prelude::*;
use gpui::{Context, KeyUpEvent, Keystroke, TestAppContext, Window};

use crate::file_refs::{FileTarget, OpenFile};
use crate::CodeCopy;

const WORDS: &str = "See [the file](src/a.rs) and [the site](https://a.test).";
const WITH_CODE: &str = "See [the file](src/a.rs).\n\n```sh\nls\n```";

type Copies = Arc<Mutex<usize>>;

struct Message(OpenFile, &'static str, Copies);

impl Render for Message {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let file =
            TranscriptFileRefAnnotation { kind: "link".into(), text: "src/a.rs".into(), path: "src/a.rs".into(), ..Default::default() };
        let link = TranscriptLinkAnnotation { url: "https://a.test".into(), openable: true, ..Default::default() };
        let notes = TranscriptTextAnnotations { file_refs: vec![file], links: vec![link], ..Default::default() };
        let spec = Arc::new(TranscriptRowSpec { annotations: Some(notes), ..Default::default() });
        let copy = CodeCopy {
            copied: Arc::new(|_, _| false),
            copy: {
                let copies = Arc::clone(&self.2);
                Arc::new(move |_, _, _| *copies.lock().unwrap() += 1)
            },
            group: "test".into(),
            owner: "test".into(),
            hold: Arc::new(|_| {}),
            copied_label: "".into(),
        };
        crate::markdown("message", self.1.into(), Some(spec), copy).with_files(Arc::clone(&self.0))
    }
}

#[gpui::test]
fn the_menu_key_asks_for_a_files_menu_and_opens_no_address(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let asked: Arc<Mutex<Vec<FileTarget>>> = Arc::default();
    let seen = Arc::clone(&asked);
    let open: OpenFile = Arc::new(move |file, _| seen.lock().unwrap().push(file));
    let (_, cx) = cx.add_window_view(|_, _| Message(open, WORDS, Copies::default()));
    cx.run_until_parked();
    for key in ["shift-f10", "enter"] {
        for _ in 0..2 {
            cx.update(|window, cx| window.focus_next(cx));
            cx.run_until_parked();
            cx.simulate_keystrokes(key);
            // A keyboard press of a link is the release of its key.
            if key == "enter" {
                cx.simulate_event(KeyUpEvent { keystroke: Keystroke::parse(key).unwrap() });
            }
            cx.run_until_parked();
        }
        let opened = cx.opened_url();
        let menus: Vec<bool> = asked.lock().unwrap().drain(..).map(|file| file.menu.is_some()).collect();
        if key == "shift-f10" {
            assert_eq!((menus, opened), (vec![true], None));
        } else {
            // Enter goes on opening, the file and the address both.
            assert_eq!((menus, opened.as_deref()), (vec![false], Some("https://a.test")));
        }
    }
}

#[gpui::test]
fn the_menu_key_on_another_control_of_a_message_presses_nothing(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let asked: Arc<Mutex<Vec<FileTarget>>> = Arc::default();
    let seen = Arc::clone(&asked);
    let open: OpenFile = Arc::new(move |file, _| seen.lock().unwrap().push(file));
    let copies = Copies::default();
    let held = Arc::clone(&copies);
    let (_, cx) = cx.add_window_view(|_, _| Message(open, WITH_CODE, held));
    cx.run_until_parked();
    // The link and the code block's Copy button, each in turn.
    for _ in 0..2 {
        cx.update(|window, cx| window.focus_next(cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("shift-f10");
        cx.run_until_parked();
    }
    assert_eq!((asked.lock().unwrap().len(), *copies.lock().unwrap()), (1, 0));
    // And the button is one of the two: Enter presses it.
    for _ in 0..2 {
        cx.update(|window, cx| window.focus_next(cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.simulate_event(KeyUpEvent { keystroke: Keystroke::parse("enter").unwrap() });
        cx.run_until_parked();
    }
    assert_eq!(*copies.lock().unwrap(), 1);
}
