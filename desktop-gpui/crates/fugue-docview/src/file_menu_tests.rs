//! What the menu key does on the links of a message (FUG-715).

use std::sync::{Arc, Mutex};

use fugue_store::{
    TranscriptFileRefAnnotation, TranscriptImageAnnotation, TranscriptLinkAnnotation, TranscriptRowSpec, TranscriptTextAnnotations,
};
use gpui::prelude::*;
use gpui::{Context, KeyUpEvent, Keystroke, TestAppContext, Window};
use gpui_component::WindowExt as _;

use crate::file_refs::{FileTarget, OpenFile};
use crate::CodeCopy;

const WORDS: &str = "See [the file](src/a.rs) and [the site](https://a.test).";

type Copies = Arc<Mutex<usize>>;

struct Message(OpenFile, &'static str, Copies, Copies);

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
        let image =
            TranscriptImageAnnotation { src: "https://a.test/p.png".into(), kind: "remote".into(), allowed: true, ..Default::default() };
        let spec = Arc::new(TranscriptRowSpec {
            annotations: spec.annotations.clone().map(|mut n| {
                n.images = vec![image];
                n
            }),
            ..(*spec).clone()
        });
        let loads = Arc::clone(&self.3);
        let images = crate::images::ImageContext {
            load_local: Arc::new(|_, _| {}),
            load_remote: Arc::new(move |_, _| *loads.lock().unwrap() += 1),
            local: Vec::new(),
            remote: Vec::new(),
        };
        crate::markdown("message", self.1.into(), Some(spec), copy).with_files(Arc::clone(&self.0)).with_images(images)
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
    let (_, cx) = cx.add_window_view(|_, _| Message(open, WORDS, Copies::default(), Copies::default()));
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

const WITH_CONTROLS: &str = "See [the file](src/a.rs).\n\n```mermaid\nflowchart LR\n```\n\n![pic](https://a.test/p.png)\n\n- in a list, so its header is in the text view:\n\n  ```sh\n  ls\n  ```";

#[gpui::test]
fn the_menu_key_presses_no_control_of_a_message_and_still_asks_for_a_name(cx: &mut TestAppContext) {
    crate::diagram_view::tests::start(cx);
    let asked: Arc<Mutex<Vec<FileTarget>>> = Arc::default();
    let seen = Arc::clone(&asked);
    let open: OpenFile = Arc::new(move |file, _| seen.lock().unwrap().push(file));
    let (copies, loads) = (Copies::default(), Copies::default());
    let (held, loaded) = (Arc::clone(&copies), Arc::clone(&loads));
    let (_, cx) = cx.add_window_view(|window, cx| {
        let message = cx.new(|_| Message(open, WITH_CONTROLS, held, loaded));
        gpui_component::Root::new(message, window, cx)
    });
    let draw = |cx: &mut gpui::VisualTestContext| {
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update(|window, _| window.refresh());
            cx.executor().advance_clock(std::time::Duration::from_millis(200));
        }
        cx.run_until_parked();
    };
    draw(cx);
    // Every tab stop in turn: the link, the diagram's switch and open button, its Copy, the image's load.
    let (mut code_side, mut viewer) = (false, false);
    for _ in 0..16 {
        cx.update(|window, cx| window.focus_next(cx));
        draw(cx);
        cx.simulate_keystrokes("shift-f10");
        draw(cx);
        code_side |= cx.update(|_, cx| fugue_store::diagrams(cx).unwrap().read(cx).shows_code("diagram:test:1"));
        viewer |= cx.update(|window, cx| window.has_active_dialog(cx));
        cx.update(|window, cx| window.close_all_dialogs(cx));
    }
    assert_eq!((*copies.lock().unwrap(), *loads.lock().unwrap(), code_side, viewer), (0, 0, false, false));
    assert!(!asked.lock().unwrap().is_empty(), "the name still has its menu");
    assert!(asked.lock().unwrap().iter().all(|file| file.menu.is_some()));
    // And those controls are among the stops: Enter presses them.
    let (mut flipped, mut opened) = (false, false);
    for _ in 0..16 {
        cx.update(|window, cx| window.focus_next(cx));
        draw(cx);
        cx.simulate_keystrokes("enter");
        cx.simulate_event(KeyUpEvent { keystroke: Keystroke::parse("enter").unwrap() });
        draw(cx);
        let code_now = cx.update(|_, cx| fugue_store::diagrams(cx).unwrap().read(cx).shows_code("diagram:test:1"));
        if code_now {
            // Back to the picture, or its open button is gone before its turn.
            let store = cx.update(|_, cx| fugue_store::diagrams(cx).unwrap());
            store.update(cx, |d, cx| d.show_code("diagram:test:1", false, cx));
        }
        flipped |= code_now;
        opened |= cx.update(|window, cx| window.has_active_dialog(cx));
        cx.update(|window, cx| window.close_all_dialogs(cx));
        draw(cx);
    }
    assert_eq!((*copies.lock().unwrap() > 0, *loads.lock().unwrap() > 0, flipped, opened), (true, true, true, true));
}

#[gpui::test]
fn the_menu_key_on_a_marked_control_leaves_the_names_after_it_their_menu(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let asked: Arc<Mutex<Vec<FileTarget>>> = Arc::default();
    let seen = Arc::clone(&asked);
    let open: OpenFile = Arc::new(move |file, _| seen.lock().unwrap().push(file));
    let copies = Copies::default();
    let held = Arc::clone(&copies);
    let words = "- a block:\n\n  ```sh\n  ls\n  ```\n\nThen [the file](src/a.rs).";
    let (_, cx) = cx.add_window_view(|_, _| Message(open, words, held, Copies::default()));
    cx.run_until_parked();
    // The Copy button in the text view, then the name below it.
    for _ in 0..2 {
        cx.update(|window, cx| window.focus_next(cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("shift-f10");
        cx.run_until_parked();
    }
    assert_eq!((asked.lock().unwrap().len(), *copies.lock().unwrap()), (1, 0));
}
