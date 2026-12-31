use std::time::Instant;

use fugue_module_code::{tab_key, CodeAction};
use fugue_store::{CodeCommand, CodeTab, SessionStore, SlotKind, TurnsEnded};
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
