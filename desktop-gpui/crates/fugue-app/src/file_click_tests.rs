//! A file pressed in a transcript (FUG-496), on the real frame.

use std::time::Instant;

use fugue_module_session::FileTarget;
use fugue_store::{SessionStore, SlotKind};
use gpui::{Entity, TestAppContext, VisualTestContext};
use gpui_component::Root;

use super::*;
use crate::frame::{AppFrame, FrameInit};
use crate::{grid_keys, sample_data};

fn demo(cx: &mut TestAppContext) -> (Entity<AppFrame>, &mut VisualTestContext) {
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
    cx.run_until_parked();
    (frame.unwrap(), cx)
}

#[gpui::test]
fn a_pressed_file_opens_the_code_slot_on_its_session_and_a_second_one_reuses_it(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    let file = |path: &str, line| FileTarget::new(path, line, 0);
    frame.update(cx, |frame, cx| frame.open_file(sample_data::ACTIVE_SESSION_ID, &file("src/a.rs", 12), cx));
    cx.run_until_parked();
    frame.update(cx, |frame, cx| frame.open_file(sample_data::ACTIVE_SESSION_ID, &file("src/b.rs", 0), cx));
    cx.run_until_parked();
    frame.read_with(cx, |frame, _| {
        let slots = frame.grid.slots().iter().filter(|slot| slot.kind == SlotKind::Code).count();
        assert_eq!(slots, 1);
        let paths: Vec<&str> = frame.grid.code().tabs().map(|tab| tab.path.as_str()).collect();
        assert_eq!(paths, ["src/a.rs", "src/b.rs"]);
        let first = frame.grid.code().tabs().next().unwrap();
        assert_eq!((first.line, first.session_id.as_deref()), (Some(12), Some(sample_data::ACTIVE_SESSION_ID)));
        assert!(frame.grid.code().shown().is_some());
    });
    // A session the tree does not hold names no workspace, so nothing opens.
    frame.update(cx, |frame, cx| frame.open_file("no-such-session", &file("src/c.rs", 0), cx));
    frame.read_with(cx, |frame, _| assert_eq!(frame.grid.code().tabs().len(), 2));
}
