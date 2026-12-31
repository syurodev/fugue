//! A file pressed in a transcript (FUG-496), on the real frame.

use std::time::Instant;

use fugue_module_session::{FileTarget, TranscriptEvent};
use fugue_store::{CodeCommand, SessionStore, SlotKind, Split};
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

const HERE: &str = sample_data::ACTIVE_SESSION_ID;
const OTHERS: [&str; 5] = ["other-1", "other-2", "other-3", "other-4", "other-5"];

/// Tells the frame what the host says of a session that has a pane.
fn sits(frame: &Entity<AppFrame>, cx: &mut VisualTestContext, session: &str, workspace: &str, root: &str, state: &str) {
    frame.update(cx, |frame, cx| {
        let composer = frame.store.read(cx).pane(session).unwrap().composer.clone();
        composer.update(cx, |composer, _| composer.sits(workspace, root, state));
    });
}

fn press(frame: &Entity<AppFrame>, cx: &mut VisualTestContext, path: &str) {
    frame.update(cx, |frame, cx| frame.open_file(HERE, &FileTarget::new(path, 0, 0), cx));
    cx.run_until_parked();
}

/// Gives `session` the pane the frame makes for a session a slot shows.
fn shown(frame: &Entity<AppFrame>, cx: &mut VisualTestContext, session: &str) {
    frame.update(cx, |frame, cx| {
        let slot = frame.grid.active();
        frame.grid.set_session(slot, session);
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
}

#[gpui::test]
fn a_relative_path_is_read_below_the_root_the_session_works_in(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    shown(&frame, cx, HERE);
    // A workspace the sidebar does not list: the session's own word for it is enough.
    sits(&frame, cx, HERE, "ws-two-roots", "web", "ready");
    press(&frame, cx, "src/main.ts");
    press(&frame, cx, "/abs/api/main.rs");
    press(&frame, cx, "~/notes.md");
    frame.read_with(cx, |frame, _| {
        assert_eq!(frame.grid.code().shown(), Some("ws-two-roots"));
        let roots: Vec<&str> = frame.grid.code().tabs().map(|tab| tab.root.as_str()).collect();
        assert_eq!(roots, ["web", "", ""]);
    });
}

#[gpui::test]
fn a_file_named_in_either_list_of_a_session_opens(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    shown(&frame, cx, HERE);
    frame.update(cx, |frame, cx| frame.show_run(HERE, Some("demo-sub-1"), crate::subagent_slots::Ask::Plain, cx));
    cx.run_until_parked();
    let (transcript, subagents) = frame.read_with(cx, |frame, _| {
        let run = frame.run_slots.values().next().unwrap();
        (frame.session_views[HERE].transcript.clone(), run.view.clone())
    });
    transcript.update(cx, |_, cx| cx.emit(TranscriptEvent::OpenFile(FileTarget::new("src/a.rs", 0, 0))));
    cx.run_until_parked();
    let open = subagents.read_with(cx, |view, _| view.opener());
    cx.update(|_, cx| open(FileTarget::new("src/b.rs", 0, 0), cx));
    cx.run_until_parked();
    frame.read_with(cx, |frame, _| {
        let paths: Vec<&str> = frame.grid.code().tabs().map(|tab| tab.path.as_str()).collect();
        assert_eq!(paths, ["src/a.rs", "src/b.rs"]);
    });
}

#[gpui::test]
fn a_pressed_file_is_read_with_the_marks_of_its_session(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    let mut sent = frame.update(cx, |frame, cx| frame.store.update(cx, |store, _| store.watch_code()));
    press(&frame, cx, "src/a.rs");
    let asked = |command| match command {
        CodeCommand::Read { at, ask, .. } => Some((at.path, ask.session_id)),
        _ => None,
    };
    let reads: Vec<(String, String)> = sent().into_iter().filter_map(asked).collect();
    assert_eq!(reads, [("src/a.rs".to_owned(), HERE.to_owned())]);
}

#[gpui::test]
fn the_vault_opens_no_file(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    frame.update(cx, |frame, cx| frame.store.update(cx, |store, cx| store.gate_demo(cx)));
    press(&frame, cx, "src/a.rs");
    frame.read_with(cx, |frame, _| {
        assert_eq!(frame.grid.code().tabs().len(), 0);
        assert!(!frame.grid.is_open(SlotKind::Code));
    });
}

/// Three columns of two: `HERE` in the first slot, pressed in, and another session in each of the rest.
fn crowded(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) {
    frame.update(cx, |frame, cx| {
        let first = frame.grid.active();
        for _ in 0..2 {
            frame.grid.split(first, Split::Right);
        }
        for column in frame.grid.slots().iter().map(|slot| slot.id).collect::<Vec<_>>() {
            frame.grid.split(column, Split::Down);
        }
        for (slot, session) in frame.grid.slots().into_iter().zip([HERE].into_iter().chain(OTHERS)) {
            frame.grid.open_kind(slot.id, SlotKind::Session);
            frame.grid.set_session(slot.id, session);
        }
        frame.grid.focus(first);
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
}

fn kinds(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> Vec<SlotKind> {
    frame.read_with(cx, |frame, _| frame.grid.slots().iter().map(|slot| slot.kind).collect())
}

#[gpui::test]
fn the_slot_pressed_is_never_replaced_nor_one_at_work(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    // Words wait in the last one; its view takes them when it is made.
    frame.update(cx, |frame, cx| frame.store.update(cx, |store, _| store.keep_session_text(OTHERS[4], "half a message".into())));
    crowded(&frame, cx);
    for session in OTHERS {
        sits(&frame, cx, session, "ws-fugue", "", "running");
    }
    press(&frame, cx, "src/a.rs");
    assert_eq!(kinds(&frame, cx), [SlotKind::Session; 6], "every turn runs");
    frame.read_with(cx, |frame, _| assert_eq!(frame.grid.code().tabs().len(), 0, "no slot shows it, so no tab"));
    // A turn of the vendor's own, and the draft of a new session, are kept too.
    sits(&frame, cx, OTHERS[1], "ws-fugue", "", "ready");
    frame.update(cx, |frame, cx| {
        let composer = frame.store.read(cx).pane(OTHERS[1]).unwrap().composer.clone();
        composer.update(cx, |composer, _| composer.runs_on_its_own());
    });
    press(&frame, cx, "src/a.rs");
    assert_eq!(kinds(&frame, cx), [SlotKind::Session; 6], "the vendor's own turn");
    // The one slot nothing else keeps.
    sits(&frame, cx, OTHERS[1], "ws-fugue", "", "ready");
    let draft = frame.read_with(cx, |frame, _| {
        let slots = frame.grid.slots();
        slots.iter().find(|slot| frame.grid.session_in(slot.id) == Some(OTHERS[1])).unwrap().id
    });
    frame.update(cx, |frame, _| frame.draft_slot = Some(draft));
    press(&frame, cx, "src/a.rs");
    assert_eq!(kinds(&frame, cx), [SlotKind::Session; 6], "the draft");
    frame.update(cx, |frame, _| frame.draft_slot = None);
    sits(&frame, cx, OTHERS[1], "ws-fugue", "", "running");
    sits(&frame, cx, OTHERS[4], "ws-fugue", "", "ready");
    press(&frame, cx, "src/a.rs");
    assert_eq!(kinds(&frame, cx), [SlotKind::Session; 6], "words not yet sent");
    sits(&frame, cx, OTHERS[1], "ws-fugue", "", "ready");
    press(&frame, cx, "src/a.rs");
    let mut expected = [SlotKind::Session; 6];
    expected[2] = SlotKind::Code;
    assert_eq!(kinds(&frame, cx), expected);
}

#[gpui::test]
fn a_name_behind_a_pressed_link_waits_in_the_slot_for_its_file(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    let open = |cx: &mut VisualTestContext, anchor: Option<&str>| {
        let file = FileTarget { anchor: anchor.map(str::to_owned), ..FileTarget::new("docs/guide.md", 0, 0) };
        frame.update(cx, |frame, cx| frame.open_file(HERE, &file, cx));
        cx.run_until_parked();
        frame.read_with(cx, |frame, cx| frame.code.read(cx).seeking().map(str::to_owned))
    };
    assert_eq!(open(cx, Some("the-cache")).as_deref(), Some("the-cache"));
    // A tab left in its source is turned back for a name.
    frame.update(cx, |frame, cx| {
        frame.grid.code_mut().set_source(true);
        frame.grid_changed(cx);
    });
    assert_eq!(open(cx, Some("the-cache")).as_deref(), Some("the-cache"));
    frame.read_with(cx, |frame, _| assert!(!frame.grid.code().active().unwrap().1.source));
    assert_eq!(open(cx, None), None, "the last press is the one that counts");
}

#[gpui::test]
fn a_slot_without_the_session_is_not_replaced_by_the_file_pressed_in_it(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    crowded(&frame, cx);
    for session in OTHERS {
        sits(&frame, cx, session, "ws-fugue", "", "running");
    }
    // A run's rows are pressed in a Subagents slot, and every other slot is at work.
    frame.update(cx, |frame, cx| {
        let first = frame.grid.active();
        frame.grid.open_kind(first, SlotKind::Subagents);
        // The session itself is in another slot: only the press keeps the one pressed in.
        let next = frame.grid.slots()[1].id;
        frame.grid.set_session(next, HERE);
        frame.grid.focus(first);
        frame.grid_changed(cx);
    });
    cx.run_until_parked();
    press(&frame, cx, "src/a.rs");
    let mut expected = [SlotKind::Session; 6];
    expected[0] = SlotKind::Subagents;
    assert_eq!(kinds(&frame, cx), expected);
    frame.read_with(cx, |frame, _| assert_eq!(frame.grid.code().tabs().len(), 0));
}

#[gpui::test]
fn a_lock_drops_the_texts_read_for_their_links(cx: &mut TestAppContext) {
    let (frame, cx) = demo(cx);
    let before = cx.update(|_, cx| fugue_module_session::linked_locks(cx));
    frame.update(cx, |frame, cx| {
        frame.store.update(cx, |store, cx| {
            store.gate_demo(cx);
            store.report_vault("locked", cx);
        })
    });
    cx.run_until_parked();
    assert!(cx.update(|_, cx| fugue_module_session::linked_locks(cx)) > before);
}

/// The demo's answer that names files, in the view of the open session.
fn named(cx: &mut TestAppContext) -> (Entity<AppFrame>, &mut VisualTestContext) {
    let (frame, cx) = demo(cx);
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

/// Clicks down the transcript until a link answers; says how far down it was.
fn click_link(frame: &Entity<AppFrame>, cx: &mut VisualTestContext, from: f32) -> f32 {
    let Some(list) = cx.debug_bounds("transcript-column") else { panic!("the transcript is not drawn") };
    let answered = |frame: &Entity<AppFrame>, cx: &mut VisualTestContext| {
        frame.read_with(cx, |frame, cx| (frame.grid.code().tabs().len(), frame.finder.menu.read(cx).is_open(), frame.finder.said))
    };
    let before = answered(frame, cx);
    let mut y = from;
    while y < f32::from(list.size.height) {
        for x in (0..30).map(|step| 8.0 + 16.0 * step as f32) {
            cx.simulate_click(list.origin + gpui::point(ui_kit::screen_px(x), ui_kit::screen_px(y)), gpui::Modifiers::none());
            cx.run_until_parked();
            if answered(frame, cx) != before {
                return y;
            }
        }
        y += 4.0;
    }
    panic!("no link below {from}");
}

fn tabs(frame: &Entity<AppFrame>, cx: &mut VisualTestContext) -> Vec<(String, String)> {
    frame.read_with(cx, |frame, _| frame.grid.code().tabs().map(|tab| (tab.root.clone(), tab.path.clone())).collect())
}

#[gpui::test]
fn a_pressed_name_offers_its_files_opens_the_one_and_says_when_there_is_none(cx: &mut TestAppContext) {
    let (frame, cx) = named(cx);
    // Two files: a menu, driven by the keys.
    let first = click_link(&frame, cx, 0.0);
    assert!(frame.read_with(cx, |frame, cx| frame.finder.menu.read(cx).is_open()), "no menu");
    assert!(tabs(&frame, cx).is_empty(), "a file opened before one was picked");
    cx.simulate_keystrokes("down down enter");
    cx.run_until_parked();
    let picked = ("desktop-gpui".to_owned(), "other-service/docs/plans/2026-12-31-example.md".to_owned());
    assert_eq!(tabs(&frame, cx), std::slice::from_ref(&picked));
    // One file: it opens where the host found it.
    let second = click_link(&frame, cx, first + 16.0);
    let only = ("desktop-gpui".to_owned(), "some-service/docs/plans/example.patch".to_owned());
    assert_eq!(tabs(&frame, cx), [picked.clone(), only.clone()]);
    // None: a notice, and no tab.
    click_link(&frame, cx, second + 16.0);
    assert_eq!(tabs(&frame, cx), [picked, only]);
    assert_eq!(frame.read_with(cx, |frame, _| frame.finder.said), 1);
}
