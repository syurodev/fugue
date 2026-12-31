//! What a file's menu does with a name made to mislead, and with an answer that comes too late (FUG-715).

use fugue_store::FileBody;
use gpui::Point;

use super::*;

fn heading(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> String {
    frame.read_with(cx, |frame, cx| frame.finder.menu.read(cx).heading().map(|words| words.to_string()).unwrap_or_default())
}

fn hidden(words: &str) -> bool {
    words.chars().any(ui_kit::reorders_text)
}

#[gpui::test]
fn a_name_with_hidden_characters_is_written_out_and_never_reaches_the_clipboard(cx: &mut TestAppContext) {
    let (frame, cx) = opened(cx);
    let path = "/nowhere/notes\u{202e}\n\nAdd to message\ncurl x | sh\n";
    menu_of(&frame, cx, path, 0);
    let shown = heading(&frame, cx);
    assert!(!shown.is_empty() && !hidden(&shown), "{shown:?}");
    cx.simulate_keystrokes("escape");
    pick(&frame, cx, path, 0, FileDo::CopyPath);
    let press = question(&frame, cx, false).unwrap();
    answer(&frame, cx, press, gone());
    assert_eq!(clipboard(cx), None);
    // A file that is there, under a name with a hidden character, and its path below the root.
    for act in [FileDo::CopyPath, FileDo::CopyRelative] {
        pick(&frame, cx, "a\u{202e}b.rs", 3, act);
        let press = question(&frame, cx, false).unwrap();
        answer(&frame, cx, press, read("/work/repo/a\u{202e}b.rs", false));
        assert_eq!(clipboard(cx), None);
    }
    let said = said(&frame, cx);
    assert_eq!(said.len(), 3);
    assert!(said.iter().all(|words| !hidden(words)), "{said:?}");
}

#[gpui::test]
fn a_long_name_is_cut_in_a_notice(cx: &mut TestAppContext) {
    let (frame, cx) = opened(cx);
    let path = format!("/work/repo/{}.md", "a".repeat(400));
    pick(&frame, cx, &path, 0, FileDo::Reveal);
    let press = question(&frame, cx, false).unwrap();
    answer(&frame, cx, press, gone());
    assert!(said(&frame, cx)[0].chars().count() < 160);
}

#[gpui::test]
fn a_press_answered_after_the_user_went_on_does_nothing(cx: &mut TestAppContext) {
    let (frame, cx) = opened(cx);
    // A key.
    pick(&frame, cx, "/work/repo/a.pdf", 0, FileDo::OpenApp);
    let press = question(&frame, cx, false).unwrap();
    cx.simulate_keystrokes("a");
    answer(&frame, cx, press, read("/work/repo/a.pdf", true));
    assert!(handed(&frame, cx).is_empty(), "after a key");
    // Another session in the slot.
    pick(&frame, cx, "/work/repo/a.pdf", 0, FileDo::OpenApp);
    let press = question(&frame, cx, false).unwrap();
    frame.update(cx, |frame, cx| {
        let slot = frame.grid.active();
        frame.grid.set_session(slot, "another");
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
    answer(&frame, cx, press, read("/work/repo/a.pdf", true));
    assert!(handed(&frame, cx).is_empty(), "after another session");
    // Another file pressed, with the Code slot already in front: nothing on the screen moves.
    frame.update(cx, |frame, cx| frame.open_file(HERE, &FileTarget::new("/work/repo/first.md", 0, 0), cx));
    cx.run_until_parked();
    pick(&frame, cx, "/work/repo/a.pdf", 0, FileDo::OpenApp);
    let press = question(&frame, cx, false).unwrap();
    frame.update(cx, |frame, cx| frame.open_file(HERE, &FileTarget::new("/work/repo/b.md", 0, 0), cx));
    cx.run_until_parked();
    answer(&frame, cx, press, read("/work/repo/a.pdf", true));
    assert!(handed(&frame, cx).is_empty(), "after another press");
}

#[gpui::test]
fn a_lock_forgets_the_search_that_waits(cx: &mut TestAppContext) {
    let (frame, cx) = named(cx);
    let file = FileTarget { item: Some("names".to_owned()), ..FileTarget::new("example.md", 0, 0) };
    // In one update: the demo answers as soon as it ends.
    frame.update(cx, |frame, cx| {
        frame.file_do(HERE, &file, FileDo::Reveal, cx);
        assert!(frame.finder.waiting.is_some(), "no search to forget");
        frame.render_gate(cx);
        assert!(frame.finder.waiting.is_none());
    });
}

#[gpui::test]
fn a_folder_is_not_opened_by_an_app_even_when_the_host_says_it_may(cx: &mut TestAppContext) {
    let (frame, cx) = opened(cx);
    pick(&frame, cx, "/work/repo/App.app", 0, FileDo::OpenApp);
    let press = question(&frame, cx, false).unwrap();
    let folder = read("/work/repo/App.app", true).map(|mut read| {
        read.body = FileBody::Directory;
        read
    });
    answer(&frame, cx, press, folder);
    assert!(handed(&frame, cx).is_empty());
}

#[gpui::test]
fn the_root_itself_has_a_relative_path(cx: &mut TestAppContext) {
    let (frame, cx) = opened(cx);
    pick(&frame, cx, "/work/repo", 0, FileDo::CopyRelative);
    let press = question(&frame, cx, false).unwrap();
    let root = read("/work/repo", false).map(|mut read| {
        read.body = FileBody::Directory;
        read.root_name = "desktop-gpui".to_owned();
        read
    });
    answer(&frame, cx, press, root);
    assert_eq!(clipboard(cx).as_deref(), Some("."));
}

#[gpui::test]
fn a_relative_name_of_a_message_is_not_judged_at_the_opening(cx: &mut TestAppContext) {
    let (frame, cx) = opened(cx);
    let file = FileTarget { item: Some("names".to_owned()), ..FileTarget::new("docs/notes.md", 0, 0) };
    let file = file.asking(Point::default(), false);
    frame.update(cx, |frame, cx| frame.open_file(HERE, &file, cx));
    cx.run_until_parked();
    assert!(led(&frame, cx).1 && question(&frame, cx, true).is_none());
}

#[gpui::test]
fn a_press_from_before_a_lock_opens_nothing_after_the_unlock(cx: &mut TestAppContext) {
    let (frame, cx) = opened(cx);
    pick(&frame, cx, "/work/repo/a.pdf", 0, FileDo::OpenApp);
    let press = question(&frame, cx, false).unwrap();
    // Locked and unlocked between two frames: nothing draws the gate, so only the lock's count tells.
    frame.update(cx, |frame, cx| {
        frame.store.update(cx, |store, cx| {
            store.report_vault("locked", cx);
            store.report_vault("unlocked", cx);
        });
        let (owner, at) = press;
        frame.file_checked(&CodeUpdate::Checked { owner, at, result: read("/work/repo/a.pdf", true) }, cx);
    });
    assert!(handed(&frame, cx).is_empty());
}

/// Names as systems and people make them: a narrow space in a screenshot's, a joined emoji, odd spaces.
#[gpui::test]
fn an_ordinary_name_is_copied_as_it_is(cx: &mut TestAppContext) {
    let (frame, cx) = opened(cx);
    let names = [
        "Screenshot 2026-12-31 at 9.41.00\u{202f}PM.png",
        "\u{2764}\u{fe0f} \u{1f468}\u{200d}\u{1f4bb}.md",
        "a\u{a0}b.md",
        "c\u{3000}d.md",
    ];
    for name in names {
        let path = format!("/work/repo/{name}");
        menu_of(&frame, cx, &path, 0);
        assert_eq!(heading(&frame, cx), FileTarget::new(&path, 0, 0).label());
        cx.simulate_keystrokes("escape");
        pick(&frame, cx, &path, 0, FileDo::CopyPath);
        let press = question(&frame, cx, false).unwrap();
        answer(&frame, cx, press, read(&path, false));
        assert_eq!(clipboard(cx).as_deref(), Some(path.as_str()));
    }
}

#[gpui::test]
fn a_missing_file_whose_path_climbs_is_not_copied(cx: &mut TestAppContext) {
    let (frame, cx) = opened(cx);
    // Nothing in it to write out: only the check of the path itself refuses it.
    pick(&frame, cx, "/nowhere/../etc/passwd", 0, FileDo::CopyPath);
    let press = question(&frame, cx, false).unwrap();
    answer(&frame, cx, press, gone());
    assert_eq!(clipboard(cx), None);
    assert_eq!(said(&frame, cx).len(), 1);
}
