//! A name pressed in a transcript that the host has to look for (FUG-710), over the demo's host.

use std::time::Duration;

use fugue_store::{ComposerEvent, ComposerStore, Found, FoundPath, MenuAnswer};
use gpui::{point, ScrollDelta, ScrollEvent};

use super::*;

/// The demo's answer that names files, in the view of the open session.
fn named(cx: &mut TestAppContext) -> (Entity<AppFrame>, &mut VisualTestContext) {
    let (frame, cx) = demo(cx);
    // The demo's working marks would draw the frame 20 times a second of the test's clock.
    cx.update(|_, cx| cx.set_reduce_motion(true));
    shown(&frame, cx, HERE);
    sits(&frame, cx, HERE, "ws-fugue", "desktop-gpui", "ready");
    frame.update(cx, |frame, cx| {
        let transcript = frame.store.read(cx).pane(HERE).unwrap().transcript.clone();
        transcript.update(cx, |transcript, cx| transcript.demo_names(HERE, cx));
    });
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    (frame, cx)
}

/// What a press has led to: the tabs, whether a menu is open, the notices.
fn led(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> (Vec<(String, String)>, bool, Vec<String>) {
    frame.read_with(cx, |frame, cx| {
        let tabs = frame.grid.code().tabs().map(|tab| (tab.root.clone(), tab.path.clone())).collect();
        (tabs, frame.finder.menu.read(cx).is_open(), frame.finder.said.clone())
    })
}

/// Clicks down the transcript until a link answers; says how far down it was.
fn click_link(frame: &Entity<AppFrame>, cx: &mut VisualTestContext, from: f32) -> f32 {
    let Some(list) = cx.debug_bounds("transcript-column") else { panic!("the transcript is not drawn") };
    let before = led(frame, cx);
    let mut y = from;
    while y < f32::from(list.size.height) {
        for x in (0..30).map(|step| 8.0 + 16.0 * step as f32) {
            cx.simulate_click(list.origin + point(ui_kit::screen_px(x), ui_kit::screen_px(y)), gpui::Modifiers::none());
            cx.run_until_parked();
            if led(frame, cx) != before {
                return y;
            }
        }
        y += 4.0;
    }
    panic!("no link below {from}");
}

/// Presses a file the reply names, as its link would.
fn ask(frame: &Entity<AppFrame>, cx: &mut VisualTestContext, path: &str) {
    let file = FileTarget { item: Some("names".to_owned()), ..FileTarget::new(path, 0, 0) };
    frame.update(cx, |frame, cx| frame.open_file(HERE, &file, cx));
    cx.run_until_parked();
}

fn waiting(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> Option<u64> {
    frame.read_with(cx, |frame, _| frame.finder.waiting.as_ref().map(|(ticket, _)| *ticket))
}

/// The composer a search of `HERE` asks through.
fn asking(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> Entity<ComposerStore> {
    frame.read_with(cx, |frame, cx| frame.store.read(cx).pane(HERE).unwrap().composer.clone())
}

/// The host's answer for a search that was still looking.
fn answer(composer: &Entity<ComposerStore>, cx: &mut VisualTestContext, ticket: u64, paths: &[&str]) {
    let files = paths.iter().map(|path| FoundPath { root_name: "desktop-gpui".into(), path: (*path).into() }).collect();
    let answer = Ok(MenuAnswer::Found(Found { files, ..Default::default() }));
    composer.update(cx, |_, cx| cx.emit(ComposerEvent::Menu { ticket, answer }));
    cx.run_until_parked();
}

#[gpui::test]
fn a_pressed_name_offers_its_files_opens_the_one_and_says_when_there_is_none(cx: &mut TestAppContext) {
    let (frame, cx) = named(cx);
    // Two files: a menu, driven by the keys.
    let first = click_link(&frame, cx, 0.0);
    let (tabs, menu, _) = led(&frame, cx);
    assert!(menu && tabs.is_empty(), "no menu, or a file opened before one was picked");
    cx.simulate_keystrokes("down down enter");
    cx.run_until_parked();
    let picked = ("desktop-gpui".to_owned(), "other-service/docs/plans/2026-12-31-example.md".to_owned());
    assert_eq!(led(&frame, cx).0, std::slice::from_ref(&picked));
    // One file: it opens where the host found it.
    let second = click_link(&frame, cx, first + 16.0);
    let only = ("desktop-gpui".to_owned(), "some-service/docs/plans/example.patch".to_owned());
    assert_eq!(led(&frame, cx).0, [picked.clone(), only.clone()]);
    // None: a notice, and no tab.
    let third = click_link(&frame, cx, second + 16.0);
    let (tabs, _, said) = led(&frame, cx);
    assert_eq!((tabs, said), (vec![picked.clone(), only.clone()], vec!["No file named missing.md was found".to_owned()]));
    // One the host is not sure of: a menu of one row.
    click_link(&frame, cx, third + 24.0);
    let (tabs, menu, _) = led(&frame, cx);
    assert!(menu && tabs.len() == 2, "a file the host was not sure of opened by itself: {menu} {tabs:?}");
}

#[gpui::test]
fn a_name_on_a_tool_line_is_looked_for_too(cx: &mut TestAppContext) {
    let (frame, cx) = named(cx);
    let link = cx.debug_bounds("file-link").map(|bounds| bounds.center());
    cx.simulate_click(link.unwrap(), gpui::Modifiers::none());
    cx.run_until_parked();
    let (tabs, _, said) = led(&frame, cx);
    assert_eq!((tabs.len(), said.len()), (0, 1));
}

#[gpui::test]
fn the_found_file_keeps_its_line_and_heading_and_opens_in_the_root_it_was_found_in(cx: &mut TestAppContext) {
    let (frame, cx) = named(cx);
    let file = FileTarget { item: Some("names".into()), anchor: Some("part".into()), ..FileTarget::new("two.md", 12, 14) };
    frame.update(cx, |frame, cx| frame.open_file(HERE, &file, cx));
    cx.run_until_parked();
    frame.read_with(cx, |frame, cx| {
        let tab = frame.grid.code().tabs().next().unwrap();
        assert_eq!((tab.root.as_str(), tab.line, tab.line_end), ("other-root", Some(12), Some(14)));
        assert_eq!(frame.code.read(cx).seeking(), Some("part"));
    });
    // A whole path is not looked for: it opens as written.
    ask(&frame, cx, "/abs/notes.md");
    let (tabs, _, said) = led(&frame, cx);
    assert_eq!((tabs.len(), said.len()), (2, 0));
}

#[gpui::test]
fn a_search_that_did_not_finish_a_list_that_was_cut_and_a_name_too_long_are_told_apart(cx: &mut TestAppContext) {
    let (frame, cx) = named(cx);
    ask(&frame, cx, "unfinished.md");
    assert_eq!(led(&frame, cx).2, ["Could not finish looking for unfinished.md"]);
    ask(&frame, cx, &"n".repeat(257));
    let (_, _, said) = led(&frame, cx);
    assert!(said.len() == 2 && said[1].starts_with("The file name is too long"), "{said:?}");
    ask(&frame, cx, "cut.md");
    let (tabs, menu, _) = led(&frame, cx);
    assert!(menu && tabs.is_empty(), "one file of a cut list opened by itself");
}

#[gpui::test]
fn an_answer_counts_only_for_its_own_press_and_a_later_press_ends_it(cx: &mut TestAppContext) {
    let (frame, cx) = named(cx);
    ask(&frame, cx, "slow.md");
    let ticket = waiting(&frame, cx).unwrap();
    answer(&asking(&frame, cx), cx, ticket + 1, &["a/slow.md"]);
    assert_eq!((led(&frame, cx).0.len(), waiting(&frame, cx)), (0, Some(ticket)));
    ask(&frame, cx, "/abs/notes.md");
    assert_eq!(waiting(&frame, cx), None);
    answer(&asking(&frame, cx), cx, ticket, &["a/slow.md"]);
    assert_eq!(led(&frame, cx).0.len(), 1);
}

/// Presses a name, does `moved_on`, and only then answers.
fn dropped(cx: &mut TestAppContext, moved_on: impl FnOnce(&Entity<AppFrame>, &mut VisualTestContext)) {
    dropped_of(cx, &["a/slow.md"], moved_on);
}

fn dropped_of(cx: &mut TestAppContext, paths: &[&str], moved_on: impl FnOnce(&Entity<AppFrame>, &mut VisualTestContext)) {
    let (frame, cx) = named(cx);
    ask(&frame, cx, "slow.md");
    let ticket = waiting(&frame, cx).unwrap();
    let composer = asking(&frame, cx);
    moved_on(&frame, cx);
    cx.run_until_parked();
    answer(&composer, cx, ticket, paths);
    let (tabs, menu, said) = led(&frame, cx);
    assert!(tabs.is_empty() && !menu && said.is_empty(), "{tabs:?} {menu} {said:?}");
}

#[gpui::test]
fn an_answer_after_a_key_is_dropped(cx: &mut TestAppContext) {
    dropped(cx, |_, cx| cx.simulate_keystrokes("a"));
}

#[gpui::test]
fn an_answer_after_a_press_is_dropped(cx: &mut TestAppContext) {
    dropped(cx, |_, cx| cx.simulate_click(point(ui_kit::screen_px(5.0), ui_kit::screen_px(5.0)), gpui::Modifiers::none()));
}

#[gpui::test]
fn an_answer_after_a_scroll_is_dropped(cx: &mut TestAppContext) {
    dropped(cx, |_, cx| {
        let position = point(ui_kit::screen_px(500.0), ui_kit::screen_px(300.0));
        let delta = ScrollDelta::Lines(point(0.0, 1.0));
        cx.simulate_event(ScrollEvent { position, delta, ..Default::default() });
    });
}

#[gpui::test]
fn an_answer_for_a_slot_that_shows_another_session_is_dropped(cx: &mut TestAppContext) {
    dropped(cx, |frame, cx| shown(frame, cx, OTHERS[0]));
}

#[gpui::test]
fn an_answer_over_the_lock_screen_says_nothing(cx: &mut TestAppContext) {
    // None found, which would be said.
    dropped_of(cx, &[], |frame, cx| frame.update(cx, |frame, cx| frame.store.update(cx, |store, cx| store.gate_demo(cx))));
}

#[gpui::test]
fn a_late_answer_takes_the_keyboard_for_no_menu(cx: &mut TestAppContext) {
    let (frame, cx) = named(cx);
    ask(&frame, cx, "slow.md");
    let ticket = waiting(&frame, cx).unwrap();
    cx.executor().advance_clock(Duration::from_secs(2));
    answer(&asking(&frame, cx), cx, ticket, &["a/slow.md", "b/slow.md"]);
    let (tabs, menu, said) = led(&frame, cx);
    assert!(tabs.is_empty() && !menu);
    assert_eq!(said, ["Press slow.md again to choose its file"]);
    // One file needs no menu: late or not, it opens for a user who did nothing since.
    cx.executor().advance_clock(Duration::from_secs(31));
    ask(&frame, cx, "slow.md");
    let ticket = waiting(&frame, cx).unwrap();
    cx.executor().advance_clock(Duration::from_secs(2));
    answer(&asking(&frame, cx), cx, ticket, &["a/slow.md"]);
    assert_eq!(led(&frame, cx).0.len(), 1);
}

/// Presses `slow.md` and answers it only after the user has waited.
fn late(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) {
    ask(frame, cx, "slow.md");
    let ticket = waiting(frame, cx).unwrap();
    cx.executor().advance_clock(Duration::from_secs(2));
    answer(&asking(frame, cx), cx, ticket, &["a/slow.md", "b/slow.md"]);
}

#[gpui::test]
fn the_press_that_asks_again_is_offered_the_late_answer_without_a_second_search(cx: &mut TestAppContext) {
    let (frame, cx) = named(cx);
    late(&frame, cx);
    ask(&frame, cx, "slow.md");
    let (tabs, menu, said) = led(&frame, cx);
    assert!(menu && tabs.is_empty() && said.len() == 1, "{menu} {tabs:?} {said:?}");
    assert_eq!(waiting(&frame, cx), None);
}

/// After a late answer and `between`, the name is looked for again.
fn looked_for_again(cx: &mut TestAppContext, between: impl FnOnce(&Entity<AppFrame>, &mut VisualTestContext)) {
    let (frame, cx) = named(cx);
    late(&frame, cx);
    between(&frame, cx);
    cx.run_until_parked();
    ask(&frame, cx, "slow.md");
    assert!(waiting(&frame, cx).is_some() && !led(&frame, cx).1);
}

#[gpui::test]
fn a_late_answer_is_not_kept_long(cx: &mut TestAppContext) {
    looked_for_again(cx, |_, cx| cx.executor().advance_clock(Duration::from_secs(31)));
}

#[gpui::test]
fn a_late_answer_is_not_kept_over_a_turn_that_starts(cx: &mut TestAppContext) {
    looked_for_again(cx, |frame, cx| {
        frame.update(cx, |frame, cx| {
            let transcript = frame.store.read(cx).pane(HERE).unwrap().transcript.clone();
            transcript.update(cx, |transcript, cx| {
                let turn = (!transcript.turn_runs()).then(fugue_store::LiveTurn::default);
                transcript.set_live_turn(turn, cx);
            });
        });
    });
}

#[gpui::test]
fn a_late_answer_is_not_kept_over_a_lock(cx: &mut TestAppContext) {
    let (frame, cx) = named(cx);
    late(&frame, cx);
    frame.update(cx, |frame, cx| frame.store.update(cx, |store, cx| store.gate_demo(cx)));
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert!(frame.read_with(cx, |frame, _| frame.finder.kept.is_none()));
}

#[gpui::test]
fn a_press_before_the_sessions_facts_are_read_opens_the_path_as_written(cx: &mut TestAppContext) {
    let (frame, cx) = named(cx);
    let composer = asking(&frame, cx);
    composer.update(cx, |composer, _| composer.unread());
    ask(&frame, cx, "slow.md");
    let (tabs, _, _) = led(&frame, cx);
    assert_eq!((tabs.len(), waiting(&frame, cx)), (1, None));
}

#[gpui::test]
fn a_late_answer_is_for_its_own_name_only(cx: &mut TestAppContext) {
    let (frame, cx) = named(cx);
    late(&frame, cx);
    ask(&frame, cx, "two.md");
    let (tabs, menu, _) = led(&frame, cx);
    assert!(!menu && tabs == [("other-root".to_owned(), "two.md".to_owned())], "{menu} {tabs:?}");
}

#[gpui::test]
fn a_late_answer_is_not_kept_for_a_session_that_moved(cx: &mut TestAppContext) {
    looked_for_again(cx, |frame, cx| sits(frame, cx, HERE, "ws-other", "desktop-gpui", "ready"));
}

#[gpui::test]
fn a_late_answer_is_not_kept_over_a_whole_turn(cx: &mut TestAppContext) {
    looked_for_again(cx, |frame, cx| {
        frame.update(cx, |frame, cx| {
            let transcript = frame.store.read(cx).pane(HERE).unwrap().transcript.clone();
            transcript.update(cx, |transcript, cx| {
                transcript.set_live_turn(Some(fugue_store::LiveTurn::default()), cx);
                transcript.set_live_turn(None, cx);
            });
        });
    });
}

/// The vault locks and unlocks between two frames: nothing draws the gate.
fn locked_and_unlocked(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) {
    frame.update(cx, |frame, cx| {
        frame.store.update(cx, |store, cx| {
            store.report_vault("locked", cx);
            store.report_vault("unlocked", cx);
        });
    });
}

#[gpui::test]
fn an_answer_from_before_a_lock_opens_nothing_after_the_unlock(cx: &mut TestAppContext) {
    dropped(cx, locked_and_unlocked);
}

#[gpui::test]
fn a_lock_screen_ends_the_search(cx: &mut TestAppContext) {
    let (frame, cx) = named(cx);
    ask(&frame, cx, "slow.md");
    frame.update(cx, |frame, cx| frame.store.update(cx, |store, cx| store.gate_demo(cx)));
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert_eq!(waiting(&frame, cx), None);
}

#[path = "file_menu_tests.rs"]
mod menu;
