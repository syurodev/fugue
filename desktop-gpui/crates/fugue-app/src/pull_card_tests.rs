//! The pull request card of a sidebar row in the demo's frame (FUG-685): Space opens it with the keyboard in it,
//! Enter opens the pull request's address, and closing gives the keyboard back to the tree.

use std::time::{Duration, Instant};

use fugue_store::SessionStore;
use gpui::prelude::*;
use gpui::{Entity, TestAppContext, VisualTestContext};
use gpui_component::Root;

use crate::frame::{AppFrame, FrameInit};
use crate::{grid_keys, sample_data, sample_pulls};

fn open(cx: &mut TestAppContext) -> (Entity<AppFrame>, Entity<SessionStore>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        grid_keys::install(cx);
        fugue_module_session::install_cards(cx);
        fugue_module_session::install_composer(cx);
    });
    let mut built = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let store = cx.new(|cx| {
            let mut store = SessionStore::demo(sample_data::workspaces(), sample_data::ACTIVE_SESSION_ID, cx);
            store.set_demo_pulls(sample_pulls::pulls());
            store
        });
        let init = FrameInit { launched: Instant::now(), store: store.clone(), starter: None, window_id: "main", demo: true };
        let frame = cx.new(|cx| AppFrame::new(init, window, cx));
        built = Some((frame.clone(), store));
        Root::new(frame, window, cx)
    });
    let (frame, store) = built.unwrap();
    settle(cx);
    cx.update(|window, cx| {
        let tree = frame.read(cx).tree.read(cx).focus_handle().clone();
        window.focus(&tree, cx);
    });
    settle(cx);
    // Onto the first session, under its workspace's row.
    keys("home", cx);
    keys("down", cx);
    (frame, store, cx)
}

fn settle(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

fn keys(keys: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(keys);
    settle(cx);
}

fn carded(store: &Entity<SessionStore>, cx: &mut VisualTestContext) -> Option<String> {
    store.read_with(cx, |store, _| store.pulls().current().map(|open| open.session_id.clone()))
}

fn tree_focused(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| frame.read(cx).tree.read(cx).focus_handle().is_focused(window))
}

#[gpui::test]
fn space_opens_the_card_with_the_keyboard_and_escape_gives_it_back(cx: &mut TestAppContext) {
    let (frame, store, cx) = open(cx);
    keys("space", cx);
    assert_eq!(carded(&store, cx).as_deref(), Some(sample_data::ACTIVE_SESSION_ID));
    assert!(!tree_focused(&frame, cx), "the keyboard is in the card");
    assert_eq!(cx.opened_url(), None, "opening the card opens nothing");

    keys("down", cx);
    // A focused button is pressed by the key going down and up.
    let enter = gpui::Keystroke::parse("enter").unwrap();
    cx.simulate_event(gpui::KeyDownEvent { keystroke: enter.clone(), is_held: false, prefer_character_input: false });
    cx.simulate_event(gpui::KeyUpEvent { keystroke: enter });
    settle(cx);
    assert_eq!(cx.opened_url().as_deref(), Some("https://github.com/syurodev/fugue/pull/641"));
    assert_eq!(carded(&store, cx), None);
    assert!(tree_focused(&frame, cx));

    keys("space", cx);
    keys("escape", cx);
    assert_eq!(carded(&store, cx), None);
    assert!(tree_focused(&frame, cx));
}

#[gpui::test]
fn a_hidden_sidebar_takes_its_card_along(cx: &mut TestAppContext) {
    let (frame, store, cx) = open(cx);
    keys("space", cx);
    assert!(carded(&store, cx).is_some());
    frame.update(cx, |frame, cx| frame.toggle_sidebar(cx));
    settle(cx);
    assert_eq!(carded(&store, cx), None);
}

#[gpui::test]
fn escape_closes_a_card_the_pointer_opened_and_leaves_the_keyboard_where_it_was(cx: &mut TestAppContext) {
    let (frame, store, cx) = open(cx);
    // The keyboard is not in the tree, whose own keys would close the card too.
    cx.update(|window, cx| window.blur(cx));
    settle(cx);
    cx.simulate_mouse_move(gpui::point(ui_kit::screen_px(178.0), ui_kit::screen_px(222.0)), None, gpui::Modifiers::default());
    settle(cx);
    assert!(carded(&store, cx).is_some(), "the pointer rests on a row");
    assert!(!tree_focused(&frame, cx), "and takes no keyboard");
    // At once: with no time passed, the wait that follows a pointer leaving cannot have closed it.
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(carded(&store, cx), None);
}

#[gpui::test]
fn space_on_a_row_scrolled_out_of_view_reveals_it_and_opens_its_card(cx: &mut TestAppContext) {
    let (_, store, cx) = open(cx);
    cx.simulate_resize(gpui::size(ui_kit::screen_px(900.0), ui_kit::screen_px(360.0)));
    settle(cx);
    cx.simulate_event(gpui::ScrollEvent {
        position: gpui::point(ui_kit::screen_px(100.0), ui_kit::screen_px(220.0)),
        delta: gpui::ScrollDelta::Pixels(gpui::point(ui_kit::screen_px(0.0), ui_kit::screen_px(-2000.0))),
        ..Default::default()
    });
    settle(cx);
    keys("space", cx);
    assert_eq!(carded(&store, cx).as_deref(), Some(sample_data::ACTIVE_SESSION_ID));
}
