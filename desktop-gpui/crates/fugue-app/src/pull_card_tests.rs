//! The pull request card of a sidebar row in the demo's frame (FUG-685): Space opens it with the keyboard in it,
//! Enter opens the pull request's address, and closing gives the keyboard back to the tree.

use std::time::{Duration, Instant};

use fugue_store::{LinkState, RowKind, SessionStore};
use gpui::prelude::*;
use gpui::{Entity, TestAppContext, VisualTestContext};
use gpui_component::Root;

use crate::frame::{AppFrame, FrameInit};
use crate::{grid_keys, sample_data, sample_pulls};

/// The frame with the keyboard cursor on the first session.
fn open(cx: &mut TestAppContext) -> (Entity<AppFrame>, Entity<SessionStore>, &mut VisualTestContext) {
    let (frame, store, cx) = framed(cx);
    // Onto the first session, under its workspace's row.
    keys("home", cx);
    keys("down", cx);
    (frame, store, cx)
}

/// The frame with the keyboard in the tree and no cursor moved.
fn framed(cx: &mut TestAppContext) -> (Entity<AppFrame>, Entity<SessionStore>, &mut VisualTestContext) {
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

fn carded(frame: &Entity<AppFrame>, store: &Entity<SessionStore>, cx: &mut VisualTestContext) -> Option<String> {
    let key = frame.read_with(cx, |frame, cx| frame.window_state.read(cx).key());
    store.read_with(cx, |store, _| store.pulls().current(key).map(|open| open.session_id.clone()))
}

/// The pointer rests on the first session's row.
fn hover_first_row(cx: &mut VisualTestContext) {
    cx.simulate_mouse_move(gpui::point(ui_kit::screen_px(178.0), ui_kit::screen_px(222.0)), None, gpui::Modifiers::default());
}

fn on_team_lead(store: &Entity<SessionStore>, cx: &mut VisualTestContext) -> bool {
    store.read_with(cx, |store, _| {
        let tree = store.tree();
        tree.rows().iter().any(|row| matches!(row.kind, RowKind::Lead { .. }) && Some(row.key.as_str()) == tree.cursor())
    })
}

fn tree_focused(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| frame.read(cx).tree.read(cx).focus_handle().is_focused(window))
}

#[gpui::test]
fn space_opens_the_card_with_the_keyboard_and_escape_gives_it_back(cx: &mut TestAppContext) {
    let (frame, store, cx) = open(cx);
    keys("space", cx);
    assert_eq!(carded(&frame, &store, cx).as_deref(), Some(sample_data::ACTIVE_SESSION_ID));
    assert!(!tree_focused(&frame, cx), "the keyboard is in the card");
    assert_eq!(cx.opened_url(), None, "opening the card opens nothing");

    keys("down", cx);
    // A focused button is pressed by the key going down and up.
    let enter = gpui::Keystroke::parse("enter").unwrap();
    cx.simulate_event(gpui::KeyDownEvent { keystroke: enter.clone(), is_held: false, prefer_character_input: false });
    cx.simulate_event(gpui::KeyUpEvent { keystroke: enter });
    settle(cx);
    assert_eq!(cx.opened_url().as_deref(), Some("https://github.com/syurodev/fugue/pull/641"));
    assert_eq!(carded(&frame, &store, cx), None);
    assert!(tree_focused(&frame, cx));

    keys("space", cx);
    keys("escape", cx);
    assert_eq!(carded(&frame, &store, cx), None);
    assert!(tree_focused(&frame, cx));
}

#[gpui::test]
fn a_hidden_sidebar_takes_its_card_along(cx: &mut TestAppContext) {
    let (frame, store, cx) = open(cx);
    keys("space", cx);
    assert!(carded(&frame, &store, cx).is_some());
    frame.update(cx, |frame, cx| frame.toggle_sidebar(cx));
    settle(cx);
    assert_eq!(carded(&frame, &store, cx), None);
}

#[gpui::test]
fn escape_closes_a_card_the_pointer_opened_and_leaves_the_keyboard_where_it_was(cx: &mut TestAppContext) {
    let (frame, store, cx) = open(cx);
    // The keyboard is not in the tree, whose own keys would close the card too.
    cx.update(|window, cx| window.blur(cx));
    settle(cx);
    cx.simulate_mouse_move(gpui::point(ui_kit::screen_px(178.0), ui_kit::screen_px(222.0)), None, gpui::Modifiers::default());
    settle(cx);
    assert!(carded(&frame, &store, cx).is_some(), "the pointer rests on a row");
    assert!(!tree_focused(&frame, cx), "and takes no keyboard");
    // At once: with no time passed, the wait that follows a pointer leaving cannot have closed it.
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(carded(&frame, &store, cx), None);
}

#[gpui::test]
fn space_on_a_row_scrolled_out_of_view_reveals_it_and_opens_its_card(cx: &mut TestAppContext) {
    let (frame, store, cx) = open(cx);
    cx.simulate_resize(gpui::size(ui_kit::screen_px(900.0), ui_kit::screen_px(360.0)));
    settle(cx);
    cx.simulate_event(gpui::ScrollEvent {
        position: gpui::point(ui_kit::screen_px(100.0), ui_kit::screen_px(220.0)),
        delta: gpui::ScrollDelta::Pixels(gpui::point(ui_kit::screen_px(0.0), ui_kit::screen_px(-2000.0))),
        ..Default::default()
    });
    settle(cx);
    keys("space", cx);
    assert_eq!(carded(&frame, &store, cx).as_deref(), Some(sample_data::ACTIVE_SESSION_ID));
}

#[gpui::test]
fn no_card_opens_while_the_teams_card_is_up(cx: &mut TestAppContext) {
    let (frame, store, cx) = open(cx);
    for _ in 0..40 {
        if on_team_lead(&store, cx) {
            break;
        }
        keys("down", cx);
    }
    assert!(on_team_lead(&store, cx));
    keys("enter", cx);
    hover_first_row(cx);
    settle(cx);
    assert_eq!(carded(&frame, &store, cx), None);
}

#[gpui::test]
fn a_vault_that_locks_while_the_pointer_rests_opens_no_card(cx: &mut TestAppContext) {
    let (frame, store, cx) = open(cx);
    store.update(cx, |store, cx| {
        store.gate_demo(cx);
        store.report_link(LinkState::Connected { host_version: "1".into() }, cx);
        store.report_vault("unlocked", cx);
    });
    settle(cx);
    hover_first_row(cx);
    cx.run_until_parked();
    store.update(cx, |store, cx| store.report_vault("locked", cx));
    settle(cx);
    assert_eq!(carded(&frame, &store, cx), None);
}

#[gpui::test]
fn space_without_a_cursor_reveals_the_highlighted_row_and_opens_its_card(cx: &mut TestAppContext) {
    let (frame, store, cx) = framed(cx);
    cx.simulate_resize(gpui::size(ui_kit::screen_px(900.0), ui_kit::screen_px(360.0)));
    settle(cx);
    // Opened into the slot as from a link: the row is highlighted and no keyboard cursor moved.
    let window_state = frame.read_with(cx, |frame, _| frame.window_state.clone());
    window_state.update(cx, |state, cx| state.row_opened(sample_data::ACTIVE_SESSION_ID.to_owned(), false, cx));
    settle(cx);
    cx.update(|window, cx| {
        let tree = frame.read(cx).tree.read(cx).focus_handle().clone();
        window.focus(&tree, cx);
    });
    settle(cx);
    cx.simulate_event(gpui::ScrollEvent {
        position: gpui::point(ui_kit::screen_px(100.0), ui_kit::screen_px(220.0)),
        delta: gpui::ScrollDelta::Pixels(gpui::point(ui_kit::screen_px(0.0), ui_kit::screen_px(-2000.0))),
        ..Default::default()
    });
    settle(cx);
    // Off the list, so that no hover has a say.
    cx.simulate_mouse_move(gpui::point(ui_kit::screen_px(800.0), ui_kit::screen_px(100.0)), None, gpui::Modifiers::default());
    settle(cx);
    assert!(store.read_with(cx, |store, _| store.tree().cursor().is_none()));
    keys("space", cx);
    assert_eq!(carded(&frame, &store, cx).as_deref(), Some(sample_data::ACTIVE_SESSION_ID));
}

/// gpui reports a resting pointer gone at the first key press.
#[gpui::test]
fn a_card_opened_by_space_stays_up_over_a_resting_pointer(cx: &mut TestAppContext) {
    let (frame, store, cx) = open(cx);
    hover_first_row(cx);
    cx.run_until_parked();
    keys("space", cx);
    settle(cx);
    assert_eq!(carded(&frame, &store, cx).as_deref(), Some(sample_data::ACTIVE_SESSION_ID));
    assert!(!tree_focused(&frame, cx), "the keyboard is in the card");
}

#[gpui::test]
fn a_card_pressed_in_stays_up_for_the_arrows(cx: &mut TestAppContext) {
    let (frame, store, cx) = open(cx);
    hover_first_row(cx);
    settle(cx);
    let title = gpui::point(ui_kit::screen_px(400.0), ui_kit::screen_px(222.0));
    cx.simulate_mouse_move(title, None, gpui::Modifiers::default());
    settle(cx);
    assert!(carded(&frame, &store, cx).is_some(), "the pointer is in the card");
    cx.simulate_click(title, gpui::Modifiers::default());
    settle(cx);
    keys("down", cx);
    settle(cx);
    assert!(carded(&frame, &store, cx).is_some());
}

/// Where the first entry of the first session's card is.
fn first_entry() -> gpui::Point<gpui::Pixels> {
    gpui::point(ui_kit::screen_px(400.0), ui_kit::screen_px(258.0))
}

#[gpui::test]
fn an_entry_of_a_closing_card_opens_nothing(cx: &mut TestAppContext) {
    let (frame, store, cx) = open(cx);
    keys("space", cx);
    // Closed, and not drawn again: the entry still listens as it did while the card was open.
    cx.update(|window, cx| {
        window.dispatch_keystroke(gpui::Keystroke::parse("escape").unwrap(), cx);
        let at = first_entry();
        let down = gpui::MouseDownEvent { position: at, button: gpui::MouseButton::Left, click_count: 1, ..Default::default() };
        window.dispatch_event(gpui::PlatformInput::MouseDown(down), cx);
        let up = gpui::MouseUpEvent { position: at, button: gpui::MouseButton::Left, click_count: 1, ..Default::default() };
        window.dispatch_event(gpui::PlatformInput::MouseUp(up), cx);
    });
    assert_eq!(carded(&frame, &store, cx), None);
    assert_eq!(cx.opened_url(), None);
    settle(cx);

    // Drawn again while it fades.
    keys("space", cx);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.simulate_click(first_entry(), gpui::Modifiers::default());
    cx.run_until_parked();
    assert_eq!(cx.opened_url(), None);

    // The same place does open it while the card is open.
    settle(cx);
    keys("space", cx);
    cx.simulate_click(first_entry(), gpui::Modifiers::default());
    assert!(cx.opened_url().is_some());
}

#[gpui::test]
fn the_card_is_taken_down_as_the_section_leaves_sessions(cx: &mut TestAppContext) {
    let (frame, store, cx) = framed(cx);
    hover_first_row(cx);
    settle(cx);
    assert!(carded(&frame, &store, cx).is_some());
    // No time passes after the press: the pointer that left the row would close the card only later.
    let database = cx.debug_bounds("rail-database").unwrap().center();
    cx.simulate_click(database, gpui::Modifiers::default());
    cx.run_until_parked();
    assert_eq!(carded(&frame, &store, cx), None);
}
