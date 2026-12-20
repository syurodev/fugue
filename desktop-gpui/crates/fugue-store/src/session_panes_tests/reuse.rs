//! Windows that come and go on one store (FUG-430): a window that takes the id of one that closed gets that record's answers
//! and the closed one gets none, and two windows drafting in one workspace never take each other's answers.
//! Run on the GPUI test context.

use std::time::Duration;

use fugue_hostlink::{Command, ComposerCommand, ComposerUpdate, LayoutCommand, LayoutUpdate, LinkState, SavedLayout, Update};
use gpui::{AppContext as _, Entity, TestAppContext};

use super::{apply, linked, Linked};
use crate::composer_model::Target;
use crate::grid_types::SessionOpening;
use crate::layout::{LayoutEvent, MAIN_WINDOW_ID};
use crate::window_state::WindowState;
use crate::GridModel;

fn open_window(l: &Linked, id: &'static str, cx: &mut TestAppContext) -> Entity<WindowState> {
    let store = l.store.clone();
    cx.new(|cx| WindowState::new(id, store, cx))
}

fn connect(l: &Linked, cx: &mut TestAppContext) {
    apply(l, Update::Link(LinkState::Connected { host_version: "1".into() }), cx);
}

fn layout_commands(l: &mut Linked) -> Vec<LayoutCommand> {
    let mut out = Vec::new();
    while let Ok(command) = l.sent.try_recv() {
        if let Command::Layout(command) = command {
            out.push(command);
        }
    }
    out
}

fn owner_of(window: &Entity<WindowState>, cx: &mut TestAppContext) -> u64 {
    cx.update(|cx| window.read(cx).layout().read(cx).owner())
}

fn loaded_for(owner: u64, document: &[u8]) -> Update {
    Update::Layout(LayoutUpdate::Loaded {
        generation: 1,
        window_id: MAIN_WINDOW_ID.into(),
        result: Ok(SavedLayout { revision: 2, document: document.to_vec() }),
        owner,
    })
}

#[gpui::test]
fn a_window_that_takes_the_id_of_a_closed_one_gets_its_record_and_saves_it(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    connect(&l, cx);
    let first = open_window(&l, MAIN_WINDOW_ID, cx);
    let stale = owner_of(&first, cx);
    drop(first);
    cx.update(|_| {});
    cx.run_until_parked();
    layout_commands(&mut l);

    let second = open_window(&l, MAIN_WINDOW_ID, cx);
    let fresh = owner_of(&second, cx);
    assert_ne!(stale, fresh);
    assert!(layout_commands(&mut l).iter().any(|c| matches!(c, LayoutCommand::Load { owner, .. } if *owner == fresh)));

    let mut grid = GridModel::new();
    grid.place_session("sess-a", SessionOpening::Plain);
    let document = crate::layout_doc::encode(&grid, None).unwrap_or_default();
    // An answer meant for the closed window's store reaches no one; the new window's own reaches it.
    apply(&l, loaded_for(stale, &document), cx);
    assert!(!cx.update(|cx| second.read(cx).layout().read(cx).restore_ready()));
    apply(&l, loaded_for(fresh, &document), cx);
    assert!(cx.update(|cx| second.read(cx).layout().read(cx).restore_ready()));
    let layout = cx.update(|cx| second.read(cx).layout().clone());
    cx.update(|cx| layout.update(cx, |s, _| s.take_restore()));
    cx.update(|cx| layout.update(cx, |s, cx| s.restored(&grid, true, cx)));

    // A later change is written, under the new store's token.
    grid.place_session("sess-b", SessionOpening::Plain);
    cx.update(|cx| layout.update(cx, |s, cx| s.changed(&grid, cx)));
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert!(layout_commands(&mut l).iter().any(|c| matches!(c, LayoutCommand::Put { owner, .. } if *owner == fresh)));
}

#[gpui::test]
fn a_closed_window_is_no_longer_a_target_for_layout_or_draft_answers(cx: &mut TestAppContext) {
    let l = linked(cx);
    let window = open_window(&l, MAIN_WINDOW_ID, cx);
    assert_eq!(cx.update(|cx| (l.store.read(cx).live_layouts().len(), l.store.read(cx).live_drafts().len())), (1, 1));
    drop(window);
    cx.update(|_| {});
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| (l.store.read(cx).live_layouts().len(), l.store.read(cx).live_drafts().len())), (0, 0));
}

fn read_draft_requesters(l: &mut Linked) -> Vec<u64> {
    let mut out = Vec::new();
    while let Ok(command) = l.sent.try_recv() {
        if let Command::Composer(ComposerCommand::ReadDraft { requester, .. }) = command {
            out.push(requester);
        }
    }
    out
}

#[gpui::test]
fn two_windows_drafting_in_one_workspace_take_only_their_own_answers(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    let a = open_window(&l, crate::layout::WINDOW_IDS[0], cx);
    let b = open_window(&l, crate::layout::WINDOW_IDS[1], cx);
    connect(&l, cx);
    let (da, db) = cx.update(|cx| (a.read(cx).draft_composer().clone(), b.read(cx).draft_composer().clone()));
    for draft in [&da, &db] {
        cx.update(|cx| {
            draft.update(cx, |c, cx| {
                c.want(Target::Draft("w1".into()), cx);
                c.sync(Some("draft:w1"), "", cx);
            })
        });
    }
    let asked = read_draft_requesters(&mut l);
    let (ra, rb) = cx.update(|cx| (da.read(cx).requester(), db.read(cx).requester()));
    assert_ne!(ra, rb);
    assert!(asked.contains(&ra) && asked.contains(&rb));

    // The answer to window A's read is A's alone: B shows no menu and keeps its own draft state.
    let answer = ComposerUpdate::Draft {
        seq: u64::MAX / 2,
        workspace_id: "w1".into(),
        session_id: None,
        result: Ok(Box::new(crate::composer_tests::draft(false))),
        requester: ra,
    };
    apply(&l, Update::Composer(answer), cx);
    let has_menu =
        |c: &Entity<crate::composer::ComposerStore>, cx: &mut TestAppContext| cx.update(|cx| c.read(cx).state().draft().is_some());
    assert_eq!((has_menu(&da, cx), has_menu(&db, cx)), (true, false));
}

fn draft_events(c: &Entity<crate::composer::ComposerStore>, cx: &mut TestAppContext) -> std::rc::Rc<std::cell::RefCell<Vec<String>>> {
    use crate::composer::ComposerEvent;
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = seen.clone();
    cx.update(|cx| {
        cx.subscribe(c, move |_, event: &ComposerEvent, _| match event {
            ComposerEvent::Open(id) => log.borrow_mut().push(format!("open {id}")),
            ComposerEvent::Clear { key, text } => log.borrow_mut().push(format!("clear {key} {text}")),
            _ => {}
        })
        .detach()
    });
    seen
}

#[gpui::test]
fn two_drafts_sending_at_once_each_settle_only_on_their_own_started(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    let a = open_window(&l, crate::layout::WINDOW_IDS[0], cx);
    let b = open_window(&l, crate::layout::WINDOW_IDS[1], cx);
    connect(&l, cx);
    let (da, db) = cx.update(|cx| (a.read(cx).draft_composer().clone(), b.read(cx).draft_composer().clone()));
    let (ra, rb) = cx.update(|cx| (da.read(cx).requester(), db.read(cx).requester()));
    for (draft, token) in [(&da, ra), (&db, rb)] {
        cx.update(|cx| {
            draft.update(cx, |c, cx| {
                c.want(Target::Draft("w1".into()), cx);
                c.sync(Some("draft:w1"), "", cx);
            })
        });
        let answer = ComposerUpdate::Draft {
            seq: u64::MAX / 2,
            workspace_id: "w1".into(),
            session_id: None,
            result: Ok(Box::new(crate::composer_tests::draft(false))),
            requester: token,
        };
        apply(&l, Update::Composer(answer), cx);
    }
    read_draft_requesters(&mut l);
    let (seen_a, seen_b) = (draft_events(&da, cx), draft_events(&db, cx));
    cx.update(|cx| da.update(cx, |c, cx| c.submit("from a", cx)));
    cx.update(|cx| db.update(cx, |c, cx| c.submit("from b", cx)));
    let mut starts = Vec::new();
    while let Ok(command) = l.sent.try_recv() {
        if let Command::Composer(ComposerCommand::Start { requester, command_id, text, .. }) = command {
            starts.push((requester, command_id, text));
        }
    }
    let of = |token: u64| starts.iter().find(|(r, ..)| *r == token).cloned();
    let (Some((_, id_a, text_a)), Some((_, id_b, text_b))) = (of(ra), of(rb)) else {
        assert_eq!(starts.len(), 2, "each draft sends its own start");
        return;
    };
    assert_eq!((starts.len(), text_a.as_str(), text_b.as_str()), (2, "from a", "from b"));
    let writing = |cx: &mut TestAppContext| cx.update(|cx| (da.read(cx).writing(), db.read(cx).writing()));
    assert_eq!(writing(cx), (true, true));

    let started = |session: &str, id: &str, token: u64| {
        Update::Composer(ComposerUpdate::Started {
            workspace_id: "w1".into(),
            result: Ok(crate::composer_tests::started(session, id, Ok(()))),
            requester: token,
        })
    };
    apply(&l, started("sess-b", &id_b, rb), cx);
    assert_eq!(writing(cx), (true, false));
    assert_eq!(*seen_b.borrow(), ["clear draft:w1 from b".to_owned(), "open sess-b".to_owned()]);
    assert!(seen_a.borrow().is_empty());

    apply(&l, started("sess-a", &id_a, ra), cx);
    assert_eq!(writing(cx), (false, false));
    assert_eq!(*seen_a.borrow(), ["clear draft:w1 from a".to_owned(), "open sess-a".to_owned()]);
}

#[gpui::test]
fn a_restore_the_cap_refuses_leaves_the_stored_layout_unwritten_until_a_change(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    connect(&l, cx);
    let window = open_window(&l, MAIN_WINDOW_ID, cx);
    let layout = cx.update(|cx| window.read(cx).layout().clone());
    let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = events.clone();
    cx.update(|cx| cx.subscribe(&layout, move |_, event: &LayoutEvent, _| seen.borrow_mut().push(*event)).detach());
    let mut stored = GridModel::new();
    stored.place_session("sess-a", SessionOpening::Plain);
    let document = crate::layout_doc::encode(&stored, None).unwrap_or_default();
    layout_commands(&mut l);
    apply(&l, loaded_for(owner_of(&window, cx), &document), cx);
    assert!(cx.update(|cx| layout.update(cx, |s, _| s.take_restore())).is_some());
    // The frame refused it: the window keeps an empty grid and nothing is written for it.
    let empty = GridModel::new();
    cx.update(|cx| layout.update(cx, |s, _| s.declined(&empty)));
    cx.update(|cx| layout.update(cx, |s, cx| s.changed(&empty, cx)));
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert!(layout_commands(&mut l).is_empty());
    // A change the user makes is saved.
    let mut changed = GridModel::new();
    changed.place_session("sess-z", SessionOpening::Plain);
    cx.update(|cx| {
        layout.update(cx, |s, cx| {
            s.touch();
            s.changed(&changed, cx)
        })
    });
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert!(layout_commands(&mut l).iter().any(|c| matches!(c, LayoutCommand::Put { .. })));
}

#[gpui::test]
fn after_a_refused_restore_a_settings_pane_choice_alone_writes_nothing(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    connect(&l, cx);
    let window = open_window(&l, MAIN_WINDOW_ID, cx);
    let layout = cx.update(|cx| window.read(cx).layout().clone());
    let mut stored = GridModel::new();
    stored.place_session("sess-a", SessionOpening::Plain);
    let document = crate::layout_doc::encode(&stored, None).unwrap_or_default();
    layout_commands(&mut l);
    apply(&l, loaded_for(owner_of(&window, cx), &document), cx);
    cx.update(|cx| layout.update(cx, |s, _| s.take_restore()));
    let empty = GridModel::new();
    cx.update(|cx| layout.update(cx, |s, _| s.declined(&empty)));
    cx.update(|cx| layout.update(cx, |s, cx| s.set_settings_pane("host", cx)));
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert!(layout_commands(&mut l).is_empty());
    let mut changed = GridModel::new();
    changed.place_session("sess-z", SessionOpening::Plain);
    cx.update(|cx| {
        layout.update(cx, |s, cx| {
            s.touch();
            s.changed(&changed, cx)
        })
    });
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert!(layout_commands(&mut l).iter().any(|c| matches!(c, LayoutCommand::Put { .. })));
}
