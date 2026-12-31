//! The menu of a file named in a transcript (FUG-715), on the real frame. The system is never called: what would be
//! handed to it is kept.

use fugue_store::{CodeUpdate, FileBody, FileRead, RpcFailure};
use gpui::{Modifiers, MouseButton, Pixels, Point};

use super::*;
use crate::file_menu::{FileDo, Hand};

fn read(path: &str, may_open: bool) -> Result<Box<FileRead>, RpcFailure> {
    Ok(Box::new(FileRead {
        body: FileBody::Binary,
        language: String::new(),
        size: 1,
        resolved_path: path.to_owned(),
        root_name: if path.starts_with("/work/repo") { "desktop-gpui".to_owned() } else { String::new() },
        several_roots: false,
        root_relative_path: path.strip_prefix("/work/repo/").unwrap_or_default().to_owned(),
        stamp: "s".to_owned(),
        may_open,
    }))
}

fn gone() -> Result<Box<FileRead>, RpcFailure> {
    Err(RpcFailure { code: "workspace.file_not_found".to_owned() })
}

fn opened(cx: &mut TestAppContext) -> (Entity<AppFrame>, &mut VisualTestContext) {
    let (frame, cx) = demo(cx);
    shown(&frame, cx, HERE);
    sits(&frame, cx, HERE, "ws-fugue", "desktop-gpui", "ready");
    (frame, cx)
}

fn menu_of(frame: &Entity<AppFrame>, cx: &mut VisualTestContext, path: &str, line: u64) {
    let file = FileTarget::new(path, line, 0).asking(Point::default(), false);
    frame.update(cx, |frame, cx| frame.open_file(HERE, &file, cx));
    cx.run_until_parked();
}

fn pick(frame: &Entity<AppFrame>, cx: &mut VisualTestContext, path: &str, line: u64, act: FileDo) {
    let file = FileTarget::new(path, line, 0);
    frame.update(cx, |frame, cx| frame.file_do(HERE, &file, act, cx));
    cx.run_until_parked();
}

/// The host's answer to the question that waits: of the menu's opening (`looked`) or of a press.
fn question(frame: &Entity<AppFrame>, cx: &mut VisualTestContext, looked: bool) -> Option<(u64, fugue_store::FileAt)> {
    frame.read_with(cx, |frame, _| {
        let held = if looked { &frame.finder.looked } else { &frame.finder.pressed };
        held.as_ref().map(|asked| (asked.owner, asked.at.clone()))
    })
}

fn answer(frame: &Entity<AppFrame>, cx: &mut VisualTestContext, to: (u64, fugue_store::FileAt), result: Result<Box<FileRead>, RpcFailure>) {
    let (owner, at) = to;
    let update = CodeUpdate::Checked { owner, at, result };
    frame.update(cx, |frame, cx| frame.file_checked(&update, cx));
    cx.run_until_parked();
}

fn barred(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> Vec<String> {
    frame.read_with(cx, |frame, cx| frame.finder.menu.read(cx).barred().iter().map(|(id, _)| id.to_string()).collect())
}

fn handed(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> Vec<(Hand, std::path::PathBuf)> {
    frame.read_with(cx, |frame, _| frame.finder.handed.clone())
}

fn said(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> Vec<String> {
    led(frame, cx).2
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.read(ui_kit::clipboard_text)
}

#[gpui::test]
fn asking_for_a_menu_opens_nothing_and_a_file_that_can_run_loses_the_default_app_row(cx: &mut TestAppContext) {
    let (frame, cx) = opened(cx);
    menu_of(&frame, cx, "scripts/run.sh", 0);
    let (tabs, menu, _) = led(&frame, cx);
    assert!(menu && tabs.is_empty() && barred(&frame, cx).is_empty());
    let looked = question(&frame, cx, true).unwrap();
    assert_eq!((looked.1.root.as_str(), looked.1.path.as_str()), ("desktop-gpui", "scripts/run.sh"));
    answer(&frame, cx, looked, read("/work/repo/scripts/run.sh", false));
    assert_eq!(barred(&frame, cx), ["open-app"]);
    assert!(handed(&frame, cx).is_empty());
    // The keyboard passes over the row taken out of use: the second step lands on "Show in Files".
    cx.simulate_keystrokes("down down enter");
    cx.run_until_parked();
    let press = question(&frame, cx, false).unwrap();
    answer(&frame, cx, press, read("/work/repo/scripts/run.sh", false));
    assert_eq!(handed(&frame, cx), [(Hand::Show, "/work/repo/scripts/run.sh".into())]);
}

#[gpui::test]
fn the_press_asks_again_and_a_file_that_can_run_by_then_is_not_opened(cx: &mut TestAppContext) {
    let (frame, cx) = opened(cx);
    pick(&frame, cx, "/work/repo/a.sh", 0, FileDo::OpenApp);
    assert!(handed(&frame, cx).is_empty(), "nothing goes out before the host's word");
    let press = question(&frame, cx, false).unwrap();
    answer(&frame, cx, press, read("/work/repo/a.sh", false));
    assert!(handed(&frame, cx).is_empty());
    assert_eq!(said(&frame, cx).len(), 1);
    pick(&frame, cx, "/work/repo/a.pdf", 0, FileDo::OpenApp);
    let press = question(&frame, cx, false).unwrap();
    answer(&frame, cx, press.clone(), read("/work/repo/a.pdf", true));
    // The same answer twice opens once.
    answer(&frame, cx, press, read("/work/repo/a.pdf", true));
    assert_eq!(handed(&frame, cx), [(Hand::Open, "/work/repo/a.pdf".into())]);
}

#[gpui::test]
fn an_answer_for_a_menu_that_closed_or_was_opened_again_is_dropped(cx: &mut TestAppContext) {
    let (frame, cx) = opened(cx);
    menu_of(&frame, cx, "scripts/run.sh", 0);
    let first = question(&frame, cx, true).unwrap();
    cx.simulate_keystrokes("escape");
    menu_of(&frame, cx, "docs/notes.md", 0);
    answer(&frame, cx, first, read("/work/repo/scripts/run.sh", false));
    assert!(barred(&frame, cx).is_empty());
    // The same question, answered once the menu it was for is gone.
    let second = question(&frame, cx, true).unwrap();
    menu_of(&frame, cx, "bare.md", 0);
    answer(&frame, cx, second, read("/work/repo/notes.md", false));
    assert!(barred(&frame, cx).is_empty(), "a row of another file's menu was taken out of use");
}

#[gpui::test]
fn a_gone_file_and_a_folder_lose_the_rows_that_need_them(cx: &mut TestAppContext) {
    let (frame, cx) = opened(cx);
    menu_of(&frame, cx, "/work/repo/old.md", 0);
    let looked = question(&frame, cx, true).unwrap();
    answer(&frame, cx, looked, gone());
    assert_eq!(barred(&frame, cx), ["open", "open-app", "reveal", "copy-relative", "add"]);
    // Its whole path is still the one written.
    pick(&frame, cx, "/work/repo/old.md", 0, FileDo::CopyPath);
    let press = question(&frame, cx, false).unwrap();
    answer(&frame, cx, press, gone());
    assert_eq!(clipboard(cx).as_deref(), Some("/work/repo/old.md"));
    assert!(said(&frame, cx).is_empty());
    menu_of(&frame, cx, "docs/sub", 0);
    let looked = question(&frame, cx, true).unwrap();
    let folder = read("/work/repo/docs/sub", false).map(|mut read| {
        read.body = FileBody::Directory;
        read
    });
    answer(&frame, cx, looked, folder);
    assert_eq!(barred(&frame, cx), ["open", "open-app"]);
}

#[gpui::test]
fn a_name_alone_is_searched_for_at_the_press_not_at_the_opening(cx: &mut TestAppContext) {
    let (frame, cx) = opened(cx);
    menu_of(&frame, cx, "notes.md", 0);
    assert!(led(&frame, cx).1 && question(&frame, cx, true).is_none());
}

#[gpui::test]
fn the_paths_are_copied_as_the_host_resolved_them_and_the_line_goes_with_the_relative_one(cx: &mut TestAppContext) {
    let (frame, cx) = opened(cx);
    pick(&frame, cx, "src/a.rs", 12, FileDo::CopyPath);
    let press = question(&frame, cx, false).unwrap();
    answer(&frame, cx, press, read("/work/repo/src/a.rs", true));
    assert_eq!(clipboard(cx).as_deref(), Some("/work/repo/src/a.rs"));
    pick(&frame, cx, "src/a.rs", 12, FileDo::CopyRelative);
    let press = question(&frame, cx, false).unwrap();
    answer(&frame, cx, press, read("/work/repo/src/a.rs", true));
    assert_eq!(clipboard(cx).as_deref(), Some("src/a.rs:12"));
    // Outside every root there is no relative path: the clipboard is left as it was.
    pick(&frame, cx, "/etc/hosts", 0, FileDo::CopyRelative);
    let press = question(&frame, cx, false).unwrap();
    answer(&frame, cx, press, read("/etc/hosts", false));
    assert_eq!(clipboard(cx).as_deref(), Some("src/a.rs:12"));
    assert_eq!(said(&frame, cx).len(), 1);
}

#[gpui::test]
fn add_to_message_puts_a_chip_in_the_draft_of_the_session(cx: &mut TestAppContext) {
    let (frame, cx) = opened(cx);
    // The draft reads what it is given, so the file is a real one.
    let made = std::env::temp_dir().join(format!("fugue-menu-add-{}", std::process::id()));
    std::fs::write(&made, b"x").unwrap();
    pick(&frame, cx, "src/a.rs", 0, FileDo::Add);
    let press = question(&frame, cx, false).unwrap();
    answer(&frame, cx, press, read(made.to_str().unwrap(), true));
    let attached = frame.read_with(cx, |frame, cx| {
        let composer = frame.store.read(cx).pane(HERE).unwrap().composer.clone();
        composer.read(cx).state().attached().len()
    });
    std::fs::remove_file(&made).ok();
    assert_eq!(attached, 1);
}

#[gpui::test]
fn a_lock_forgets_the_press_that_waits(cx: &mut TestAppContext) {
    let (frame, cx) = opened(cx);
    pick(&frame, cx, "/work/repo/a.pdf", 0, FileDo::Reveal);
    let press = question(&frame, cx, false).unwrap();
    frame.update(cx, |frame, cx| {
        frame.store.update(cx, |store, cx| {
            store.gate_demo(cx);
            store.report_vault("locked", cx);
        })
    });
    cx.run_until_parked();
    assert!(question(&frame, cx, false).is_none());
    answer(&frame, cx, press, read("/work/repo/a.pdf", true));
    assert!(handed(&frame, cx).is_empty());
}

/// Right-presses down the transcript until a menu opens.
fn right_press_a_link(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> Point<Pixels> {
    let list = cx.debug_bounds("transcript-column").unwrap();
    let mut y = 0.0;
    while y < f32::from(list.size.height) {
        for x in (0..30).map(|step| 8.0 + 16.0 * step as f32) {
            let at = list.origin + point(ui_kit::screen_px(x), ui_kit::screen_px(y));
            cx.simulate_mouse_move(at, None, Modifiers::none());
            cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
            cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
            cx.run_until_parked();
            if led(frame, cx).1 {
                return at;
            }
        }
        y += 4.0;
    }
    panic!("no link gave a menu");
}

#[gpui::test]
fn a_right_press_on_a_link_of_an_answer_opens_the_menu_and_not_the_file(cx: &mut TestAppContext) {
    let (frame, cx) = named(cx);
    right_press_a_link(&frame, cx);
    let (tabs, menu, said) = led(&frame, cx);
    assert!(menu && tabs.is_empty() && said.is_empty());
}

#[gpui::test]
fn a_right_press_on_the_name_of_a_tool_line_opens_the_menu(cx: &mut TestAppContext) {
    let (frame, cx) = named(cx);
    let at = cx.debug_bounds("file-link").unwrap().center();
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    let (tabs, menu, _) = led(&frame, cx);
    assert!(menu && tabs.is_empty());
}

#[gpui::test]
fn the_menu_key_on_a_focused_name_opens_its_menu_and_opens_nothing(cx: &mut TestAppContext) {
    let (frame, cx) = named(cx);
    // Every tab stop of the window in turn: the menu key answers only on a file's name.
    let mut menus = 0;
    // From a press in the transcript: that is where the keyboard is when a user tabs to a name.
    let at = cx.debug_bounds("transcript-column").unwrap().bottom_left() + point(ui_kit::screen_px(2.0), ui_kit::screen_px(-2.0));
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    for _ in 0..200 {
        cx.update(|window, cx| window.focus_next(cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("shift-f10");
        cx.run_until_parked();
        if led(&frame, cx).1 {
            menus += 1;
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
        }
    }
    let (tabs, _, said) = led(&frame, cx);
    assert!(menus >= 2, "the name in an answer and the one on a tool line each have a menu: {menus}");
    assert!(tabs.is_empty() && said.is_empty(), "the menu key opened a file: {tabs:?} {said:?}");
}

#[path = "file_menu_safety_tests.rs"]
mod safety;
