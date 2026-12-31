use fugue_hostlink::{CommandGroup, CommandMenu, CommandRow, DirItem, Found, FoundPath};

use super::*;

#[derive(Default)]
struct Tickets(u64);

fn session() -> MenuContext {
    MenuContext { session_id: Some("s".into()), vendor: None, workspace_id: "w".into(), root_name: "app".into() }
}

fn update(state: &mut MenuState, tickets: &mut Tickets, text: &str) -> Vec<(u64, MenuRead)> {
    state.update(text, Some(text.len()), Some(session()), &mut || {
        tickets.0 += 1;
        tickets.0
    })
}

fn menu(rows: &[(&str, bool)]) -> MenuAnswer {
    let rows = rows
        .iter()
        .map(|(name, disabled)| CommandRow { key: (*name).into(), name: (*name).into(), disabled: *disabled, ..CommandRow::default() })
        .collect();
    MenuAnswer::Commands(CommandMenu { note: String::new(), groups: vec![CommandGroup { label: "Commands".into(), rows }], show: true })
}

#[test]
fn a_late_answer_is_never_shown_and_enter_is_held_until_the_right_one() {
    let (mut s, mut t) = (MenuState::default(), Tickets::default());
    let first = update(&mut s, &mut t, "/c")[0].0;
    // Nothing answered yet: nothing is drawn and Enter neither picks nor sends.
    assert!(!s.is_open());
    assert_eq!(s.decide(MenuKey::Enter), Decision::Swallow);
    assert_eq!(s.decide(MenuKey::Up), Decision::Pass);
    let second = update(&mut s, &mut t, "/co")[0].0;
    assert!(!s.answer(first, Ok(menu(&[("clear", false)]))));
    assert!(!s.is_open());
    assert!(s.answer(second, Ok(menu(&[("compact", false)]))));
    assert_eq!(s.decide(MenuKey::Enter), Decision::Pick);
    // The next word's answer is out: the old row cannot be picked.
    update(&mut s, &mut t, "/com");
    assert!(s.is_open());
    assert_eq!(s.decide(MenuKey::Enter), Decision::Swallow);
    assert_eq!(s.pick(0), None);
}

#[test]
fn disabled_rows_are_skipped_and_never_picked() {
    let (mut s, mut t) = (MenuState::default(), Tickets::default());
    let ticket = update(&mut s, &mut t, "/")[0].0;
    s.answer(ticket, Ok(menu(&[("a", true), ("b", false), ("c", true), ("d", false)])));
    assert_eq!(s.cursor(), Some(1));
    s.move_cursor(MenuKey::Down);
    assert_eq!(s.cursor(), Some(3));
    s.move_cursor(MenuKey::Down);
    assert_eq!(s.cursor(), Some(1), "wraps");
    s.move_cursor(MenuKey::Up);
    assert_eq!(s.cursor(), Some(3));
    s.move_cursor(MenuKey::Home);
    assert_eq!(s.cursor(), Some(1));
    assert_eq!(s.pick(0), None);
    assert!(!s.hover(2));
    assert_eq!(s.pick(1).map(|e| e.insert), Some("/b ".into()));
    // Only disabled rows: Enter is held, Tab and the arrows are the field's.
    let ticket = update(&mut s, &mut t, "/x")[0].0;
    s.answer(ticket, Ok(menu(&[("a", true)])));
    assert_eq!(s.decide(MenuKey::Enter), Decision::Swallow);
    assert_eq!(s.decide(MenuKey::Tab), Decision::Pass);
    assert_eq!(s.decide(MenuKey::Down), Decision::Pass);
}

#[test]
fn a_note_alone_takes_only_escape_and_an_empty_answer_closes() {
    let (mut s, mut t) = (MenuState::default(), Tickets::default());
    let ticket = update(&mut s, &mut t, "/x")[0].0;
    s.answer(ticket, Ok(MenuAnswer::Commands(CommandMenu { note: "Commands load later".into(), groups: Vec::new(), show: true })));
    assert!(s.is_open());
    for key in [MenuKey::Enter, MenuKey::Tab, MenuKey::Up, MenuKey::End] {
        assert_eq!(s.decide(key), Decision::Pass, "{key:?}");
    }
    assert_eq!(s.decide(MenuKey::Escape), Decision::Dismiss);
    let ticket = update(&mut s, &mut t, "/xy")[0].0;
    s.answer(ticket, Ok(MenuAnswer::Commands(CommandMenu::default())));
    assert!(!s.is_open());
    assert_eq!(s.decide(MenuKey::Enter), Decision::Pass);
    let ticket = update(&mut s, &mut t, "/xyz")[0].0;
    s.answer(ticket, Err(()));
    assert_eq!(s.decide(MenuKey::Enter), Decision::Pass);
}

#[test]
fn escape_holds_until_the_text_or_word_changes() {
    let (mut s, mut t) = (MenuState::default(), Tickets::default());
    let ticket = update(&mut s, &mut t, "/co")[0].0;
    s.answer(ticket, Ok(menu(&[("compact", false)])));
    s.dismiss();
    assert!(!s.is_open());
    assert_eq!(s.decide(MenuKey::Enter), Decision::Pass);
    assert!(update(&mut s, &mut t, "/co").is_empty());
    assert!(!s.is_open());
    let ticket = update(&mut s, &mut t, "/com")[0].0;
    s.answer(ticket, Ok(menu(&[("compact", false)])));
    assert!(s.is_open());
}

#[test]
fn a_refresh_keeps_the_rows_usable_and_the_highlight_by_key() {
    let (mut s, mut t) = (MenuState::default(), Tickets::default());
    let ticket = update(&mut s, &mut t, "/")[0].0;
    s.answer(ticket, Ok(menu(&[("a", false), ("b", false)])));
    s.move_cursor(MenuKey::Down);
    let refreshed = s.refresh(&mut || {
        t.0 += 1;
        t.0
    });
    assert!(refreshed.is_some(), "an open slash menu reads again");
    let Some((ticket, _)) = refreshed else { return };
    assert_eq!(s.decide(MenuKey::Enter), Decision::Pick);
    s.answer(ticket, Ok(menu(&[("new", false), ("a", false), ("b", false)])));
    assert_eq!(s.cursor(), Some(2));
}

#[test]
fn a_failed_refresh_keeps_the_menu_and_a_failed_new_query_closes_it() {
    let (mut s, mut t) = (MenuState::default(), Tickets::default());
    let ticket = update(&mut s, &mut t, "/")[0].0;
    s.answer(ticket, Ok(menu(&[("a", false), ("b", false)])));
    let refreshed = s.refresh(&mut || {
        t.0 += 1;
        t.0
    });
    assert!(refreshed.is_some());
    let Some((ticket, _)) = refreshed else { return };
    assert!(!s.answer(ticket, Err(())));
    assert!(s.is_open());
    assert_eq!(titles(&s).len(), 2);
    assert_eq!(s.decide(MenuKey::Enter), Decision::Pick);
    let ticket = update(&mut s, &mut t, "/a")[0].0;
    s.answer(ticket, Err(()));
    assert!(!s.is_open());
    assert_eq!(s.decide(MenuKey::Enter), Decision::Pass);
}

#[test]
fn a_return_to_the_field_reads_an_open_slash_menu_again_once() {
    let (mut s, mut t) = (MenuState::default(), Tickets::default());
    let ticket = update(&mut s, &mut t, "/")[0].0;
    s.answer(ticket, Ok(menu(&[("old", false)])));
    // The same word on return asks nothing by itself; the refresh that follows does.
    assert!(update(&mut s, &mut t, "/").is_empty());
    let mut next = || {
        t.0 += 1;
        t.0
    };
    let refreshed = s.refresh(&mut next);
    assert!(refreshed.is_some());
    assert!(s.refresh(&mut next).is_none(), "one read at a time");
    let Some((ticket, _)) = refreshed else { return };
    s.answer(ticket, Ok(menu(&[("new", false)])));
    assert_eq!(titles(&s), ["/new"]);
}

fn dir(entries: &[(&str, bool, bool)]) -> MenuAnswer {
    MenuAnswer::Dir(entries.iter().map(|(n, is_dir, ignored)| DirItem { name: (*n).into(), is_dir: *is_dir, ignored: *ignored }).collect())
}

fn titles(s: &MenuState) -> Vec<String> {
    s.view().map(|v| v.items().map(|i| i.title.clone()).collect()).unwrap_or_default()
}

#[test]
fn a_folder_is_browsed_folders_first_without_ignored_or_unsafe_names() {
    let (mut s, mut t) = (MenuState::default(), Tickets::default());
    let reads = update(&mut s, &mut t, "@");
    assert!(matches!(reads.as_slice(), [(_, MenuRead::Dir { path, .. })] if path.is_empty()));
    assert!(s.is_open(), "a mention shows its loading line at once");
    assert_eq!(s.decide(MenuKey::Enter), Decision::Swallow);
    s.answer(reads[0].0, Ok(dir(&[("b.rs", false, false), ("src", true, false), ("target", true, true), ("a\nb", false, false)])));
    assert_eq!(titles(&s), ["src/", "b.rs"]);
    assert_eq!(s.pick(0).map(|e| e.insert), Some("@src/".into()));
    // Inside the folder: listed once, then filtered here.
    let reads = update(&mut s, &mut t, "@src/");
    assert!(matches!(reads.as_slice(), [(_, MenuRead::Dir { path, .. })] if path == "src"));
    s.answer(reads[0].0, Ok(dir(&[("lib.rs", false, false), ("main.rs", false, false)])));
    assert!(update(&mut s, &mut t, "@src/ma").is_empty());
    assert_eq!(titles(&s), ["main.rs"]);
    assert_eq!(s.pick(0).map(|e| e.insert), Some("@src/main.rs ".into()));
}

#[test]
fn a_bare_needle_searches_and_keeps_only_this_folders_files() {
    let (mut s, mut t) = (MenuState::default(), Tickets::default());
    let reads = update(&mut s, &mut t, "@ma");
    assert!(matches!(reads.as_slice(), [(_, MenuRead::Find { query, .. }), (_, MenuRead::Dir { .. })] if query == "ma"));
    let found = |root: &str, path: &str| FoundPath { root_name: root.into(), path: path.into() };
    s.answer(
        reads[0].0,
        Ok(MenuAnswer::Found(Found {
            files: vec![found("other", "x/main.go"), found("app", "src/main.rs")],
            truncated: false,
            ..Default::default()
        })),
    );
    assert_eq!(s.decide(MenuKey::Enter), Decision::Swallow, "the top folders are still out");
    s.answer(reads[1].0, Ok(dir(&[("manual", true, false), ("make.sh", false, false)])));
    assert_eq!(titles(&s), ["manual/", "main.rs"]);
    assert_eq!(s.view().map(|v| v.header.as_str()), Some(""), "the sections name what is listed");
    assert_eq!(s.view().and_then(|v| v.items().nth(1)).map(|i| i.detail.as_str()), Some("src"));
    assert_eq!(s.pick(1).map(|e| e.insert), Some("@src/main.rs ".into()));
    // Nothing matches: a line of words, and Enter is the field's again.
    let reads = update(&mut s, &mut t, "@mazz");
    assert_eq!(reads.len(), 1, "the root is listed once");
    s.answer(reads[0].0, Ok(MenuAnswer::Found(Found { files: Vec::new(), truncated: false, ..Default::default() })));
    assert_eq!(s.view().map(|v| v.message.as_str()), Some("No matching files"));
    assert_eq!(s.view().map(|v| v.header.as_str()), Some("Files and folders"), "with no section it is the only heading");
    assert_eq!(s.decide(MenuKey::Enter), Decision::Pass);
}

#[test]
fn a_mention_with_no_folder_to_search_does_not_open() {
    let mut s = MenuState::default();
    let context = MenuContext { root_name: String::new(), ..session() };
    assert!(s.update("@a", Some(2), Some(context), &mut || 1).is_empty());
    assert!(!s.is_open());
    assert_eq!(s.decide(MenuKey::Enter), Decision::Pass);
    assert!(s.update("/a", None, Some(session()), &mut || 1).is_empty(), "a selection opens nothing");
}

fn found(files: &[&str], truncated: bool) -> MenuAnswer {
    let files = files.iter().map(|path| FoundPath { root_name: "app".into(), path: (*path).into() }).collect();
    MenuAnswer::Found(Found { files, truncated, ..Default::default() })
}

fn said(s: &MenuState) -> &str {
    s.view().map_or("", |v| v.message.as_str())
}

#[test]
fn folders_that_could_not_be_listed_are_said_and_asked_again() {
    let (mut s, mut t) = (MenuState::default(), Tickets::default());
    let reads = update(&mut s, &mut t, "@ma");
    s.answer(reads[0].0, Ok(found(&["src/main.rs"], false)));
    s.answer(reads[1].0, Err(()));
    assert_eq!(titles(&s), ["main.rs"]);
    assert_eq!(said(&s), "Could not list folders");
    let reads = update(&mut s, &mut t, "@man");
    assert!(matches!(reads.as_slice(), [(_, MenuRead::Find { .. }), (_, MenuRead::Dir { .. })]));
    s.answer(reads[0].0, Ok(found(&[], false)));
    s.answer(reads[1].0, Ok(dir(&[("manual", true, false)])));
    assert_eq!((titles(&s), said(&s)), (vec!["manual/".to_owned()], ""));
}

#[test]
fn an_empty_search_of_a_partial_index_does_not_claim_no_match() {
    let (mut s, mut t) = (MenuState::default(), Tickets::default());
    let reads = update(&mut s, &mut t, "@zz");
    s.answer(reads[0].0, Ok(found(&[], true)));
    s.answer(reads[1].0, Ok(dir(&[])));
    assert_eq!(said(&s), "Some files are not indexed");
}
