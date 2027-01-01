use std::time::Instant;

use fugue_module_code::{tab_key, CodeAction};
use fugue_store::{CodeCommand, CodeTab, CodeUpdate, FileBody, FileRead, LinkState, SessionStore, SlotKind, TurnsEnded};
use gpui::prelude::*;
use gpui::{Entity, TestAppContext, VisualTestContext};
use gpui_component::Root;

use crate::frame::{AppFrame, FrameInit};
use crate::{grid_keys, sample_data};

/// The demo's frame with a Code slot that has focus and `files` open in it.
fn code_slot<'a>(files: &[&str], cx: &'a mut TestAppContext) -> (Entity<AppFrame>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        grid_keys::install(cx);
        fugue_module_session::install_composer(cx);
    });
    let mut frame = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let store = cx.new(|cx| SessionStore::demo(sample_data::workspaces(), sample_data::ACTIVE_SESSION_ID, cx));
        let init = FrameInit { launched: Instant::now(), store, starter: None, window_id: "main", demo: true };
        let built = cx.new(|cx| AppFrame::new(init, window, cx));
        frame = Some(built.clone());
        Root::new(built, window, cx)
    });
    let frame = frame.unwrap();
    cx.run_until_parked();
    frame.update_in(cx, |frame, window, cx| {
        let slot = frame.grid.active();
        frame.grid.open_kind(slot, SlotKind::Code);
        for path in files {
            frame.grid.code_mut().open("ws-fugue", CodeTab { path: (*path).into(), ..CodeTab::default() });
        }
        frame.grid_changed(cx);
        frame.focus_active_slot(window, cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    (frame, cx)
}

fn open(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> (Vec<String>, Option<String>) {
    frame.read_with(cx, |frame, _| {
        let code = frame.grid.code();
        (code.tabs().map(|tab| tab.path.clone()).collect(), code.active().map(|(_, tab)| tab.path.clone()))
    })
}

fn key(path: &str) -> gpui::SharedString {
    tab_key(&CodeTab { path: path.into(), ..CodeTab::default() }).into()
}

#[gpui::test]
fn a_close_asked_twice_closes_one_file_and_never_its_neighbour(cx: &mut TestAppContext) {
    let (frame, cx) = code_slot(&["a.rs", "b.rs", "c.rs"], cx);
    // A menu built before the first close still names the same tab.
    for _ in 0..2 {
        frame.update(cx, |frame, cx| frame.code_asked(&CodeAction::Close(key("a.rs")), cx));
    }
    assert_eq!(open(&frame, cx).0, ["b.rs", "c.rs"]);
    // The menu of the tab that is gone closes no other either.
    frame.update(cx, |frame, cx| frame.code_asked(&CodeAction::CloseOthers(key("a.rs")), cx));
    assert_eq!(open(&frame, cx).0, ["b.rs", "c.rs"]);
    frame.update(cx, |frame, cx| frame.code_asked(&CodeAction::CloseOthers(key("b.rs")), cx));
    assert_eq!(open(&frame, cx), (vec!["b.rs".to_owned()], Some("b.rs".to_owned())));
}

#[gpui::test]
fn the_tab_keys_work_the_tabs_of_the_code_slot(cx: &mut TestAppContext) {
    let (frame, cx) = code_slot(&["a.rs", "b.rs", "c.rs"], cx);
    cx.simulate_keystrokes("ctrl-tab");
    assert_eq!(open(&frame, cx).1.as_deref(), Some("a.rs"));
    cx.simulate_keystrokes("ctrl-shift-tab");
    assert_eq!(open(&frame, cx).1.as_deref(), Some("c.rs"));
    cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-w" } else { "ctrl-w" });
    assert_eq!(open(&frame, cx).0, ["a.rs", "b.rs"]);
}

#[gpui::test]
fn a_turn_that_ends_reads_the_file_in_view_again(cx: &mut TestAppContext) {
    let (frame, cx) = code_slot(&["a.rs"], cx);
    let store = frame.read_with(cx, |frame, _| frame.store.clone());
    let mut sent = store.update(cx, |store, _| store.watch_code());
    let ended = |workspace: &str, cx: &mut VisualTestContext| {
        store.update(cx, |_, cx| cx.emit(TurnsEnded { workspace_id: workspace.into() }));
        cx.run_until_parked();
    };
    ended("another", cx);
    assert!(sent().is_empty());
    ended("ws-fugue", cx);
    assert!(matches!(&sent()[..], [CodeCommand::Read { at, .. }] if at.path == "a.rs"));
}

#[gpui::test]
fn the_line_of_the_tab_in_view_is_kept_when_the_slot_goes_to_another_workspace(cx: &mut TestAppContext) {
    let (frame, cx) = code_slot(&[], cx);
    let store = frame.read_with(cx, |frame, _| frame.store.clone());
    let mut sent = store.update(cx, |store, cx| {
        let sent = store.watch_code();
        // With a link under it the slot draws its file only while that link is up.
        store.report_link(LinkState::Connected { host_version: String::new() }, cx);
        sent
    });
    frame.update(cx, |frame, cx| {
        frame.grid.code_mut().open("ws-fugue", CodeTab { path: "a.rs".into(), ..CodeTab::default() });
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
    let (owner, at) = sent()
        .into_iter()
        .find_map(|command| match command {
            CodeCommand::Read { owner, at, .. } => Some((owner, at)),
            _ => None,
        })
        .expect("the slot reads the file in view");
    // The host's answer, so that the slot draws the file and knows the line the person is at.
    let content: String = (0..200).map(|n| format!("// line {n}\n")).collect();
    let read = FileRead {
        size: content.len() as u64,
        body: FileBody::Text { content: content.into(), total_lines: 200, truncated: false },
        language: "rust".into(),
        resolved_path: "a.rs".into(),
        root_name: String::new(),
        several_roots: false,
        root_relative_path: String::new(),
        stamp: "one".into(),
        may_open: false,
    };
    let update = CodeUpdate::Read { owner, seq: 1_000, at, session: String::new(), result: Ok(Box::new(read)), marks: None };
    store.update(cx, |_, cx| cx.emit(update));
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }
    cx.run_until_parked();
    let line = frame.read_with(cx, |frame, cx| frame.code.read(cx).position(frame.grid.code().jumps(), cx).map(|(_, line)| line));
    let line = line.expect("the file is in view");
    // What the tab was last told differs from where the person is now.
    frame.update(cx, |frame, _| frame.grid.code_mut().set_scroll(line + 40));
    frame.update(cx, |frame, cx| frame.slot_opened(SlotKind::Code, Some("ws-desktop".into()), None, true, cx));
    cx.run_until_parked();
    let kept = frame.update(cx, |frame, _| {
        frame.grid.code_mut().show("ws-fugue");
        frame.grid.code().active().map(|(_, tab)| tab.scroll)
    });
    assert_eq!(kept, Some(line));
}
