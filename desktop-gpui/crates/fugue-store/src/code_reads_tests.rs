use fugue_hostlink::{ChangeKind, LineChange, LineMarks, LinkVerdict, RpcFailure};

use super::*;
use crate::code_tabs::CodeTab;

fn open(state: &mut CodeState, path: &str) {
    state.open("w", CodeTab { path: path.to_owned(), ..CodeTab::default() });
}

fn read(stamp: &str, body: FileBody) -> FileRead {
    FileRead {
        body,
        language: String::new(),
        size: 1,
        resolved_path: "/r/a".into(),
        root_name: "r".into(),
        several_roots: false,
        root_relative_path: "a".into(),
        stamp: stamp.into(),
        may_open: false,
    }
}

fn text(content: &str) -> FileBody {
    FileBody::Text { content: content.into(), total_lines: 1, truncated: false }
}

/// The commands as words: `read <path> <stamp>`, `watch <root>:<path>..`.
fn words(commands: &[CodeCommand]) -> Vec<String> {
    let word = |command: &CodeCommand| match command {
        CodeCommand::Read { at, stamp, .. } => format!("read {} {stamp}", at.path),
        CodeCommand::Watch { files, .. } => {
            let files: Vec<String> = files.iter().map(|at| format!("{}:{}", at.root, at.path)).collect();
            format!("watch {}", files.join(" "))
        }
        CodeCommand::Follow { .. } => "follow".to_owned(),
        CodeCommand::Check { .. } => "check".to_owned(),
    };
    commands.iter().map(word).collect()
}

fn at(root: &str, path: &str) -> FileAt {
    FileAt { workspace_id: "w".into(), root: root.into(), path: path.into() }
}

/// The host's answer to the read of the tab in view, as this window's.
fn answer(reads: &mut CodeReads, seq: u64, result: Result<FileRead, &str>) -> Vec<String> {
    let at = reads.want.clone().unwrap();
    let result = result.map(Box::new).map_err(|code| RpcFailure { code: code.into() });
    words(&reads.apply(&CodeUpdate::Read { owner: reads.owner, seq, at, result, marks: None }))
}

/// The host's answer to the set on its way.
fn watched(reads: &mut CodeReads, fine: bool) -> Vec<String> {
    let files = reads.sending.clone().unwrap();
    let result = if fine { Ok(()) } else { Err(RpcFailure { code: "workspace.not_found".into() }) };
    words(&reads.apply(&CodeUpdate::Watched { owner: reads.owner, files, result }))
}

fn changed(root: &str, path: &str) -> CodeUpdate {
    CodeUpdate::Changed { at: at(root, path), deleted: false }
}

/// A window with `/r/a` in view, read as `r:a` with stamp `s1`.
fn reading() -> (CodeReads, CodeState) {
    let (mut reads, mut state) = (CodeReads::new("win"), CodeState::default());
    open(&mut state, "/r/a");
    assert_eq!(words(&reads.sync(true, &state)), ["read /r/a "]);
    assert_eq!(answer(&mut reads, 1, Ok(read("s1", text("one")))), ["watch r:a"]);
    let named = reads.take_named().unwrap();
    assert!(named.from == at("", "/r/a") && named.to == at("r", "a"));
    state.name("w", &named.from.root, &named.from.path, (&named.to.root, &named.to.path), named.spelled);
    // The new name is the tab that is read already: nothing is read again.
    assert!(words(&reads.sync(true, &state)).is_empty() && reads.shown().is_some());
    (reads, state)
}

#[test]
fn only_the_tab_in_view_is_read_and_watched_and_nothing_while_the_slot_is_closed() {
    let (mut reads, mut state) = (CodeReads::new("win"), CodeState::default());
    open(&mut state, "a");
    open(&mut state, "b");
    assert!(words(&reads.sync(false, &state)).is_empty());
    // No root is named yet: nothing is watched, so no unusable root can refuse the set.
    assert_eq!(words(&reads.sync(true, &state)), ["read b "]);
    assert!(words(&reads.sync(true, &state)).is_empty());
    state.activate(0);
    assert_eq!(words(&reads.sync(true, &state)), ["read a "]);
    assert!(words(&reads.sync(false, &state)).is_empty());
    assert!(reads.shown().is_none() && words(&reads.apply(&CodeUpdate::Resync)).is_empty());
}

#[test]
fn a_change_of_the_watched_file_reads_it_again_with_its_stamp() {
    let (mut reads, state) = reading();
    // Once the set is in place the file is read once more, so no write falls between.
    assert_eq!(watched(&mut reads, true), ["read a s1"]);
    assert!(words(&reads.apply(&changed("r", "other"))).is_empty());
    assert_eq!(words(&reads.apply(&changed("r", "a"))), ["read a s1"]);
    answer(&mut reads, 2, Ok(read("s1", FileBody::Unchanged)));
    assert!(reads.shown().unwrap().body == text("one"), "what is shown stays");
    assert_eq!(words(&reads.apply(&CodeUpdate::Resync)), ["read a s1", "watch r:a"]);
    watched(&mut reads, true);
    assert_eq!(words(&reads.sync(false, &state)), ["watch "]);
}

#[test]
fn one_set_is_on_its_way_at_a_time_and_the_latest_waits() {
    let (mut reads, mut state) = reading();
    open(&mut state, "c");
    // The set of `a` has no answer yet: nothing else is sent.
    assert_eq!(words(&reads.sync(true, &state)), ["read c "]);
    let second = FileRead { root_relative_path: "c".into(), ..read("s2", text("c")) };
    assert!(answer(&mut reads, 2, Ok(second)).is_empty());
    assert_eq!(watched(&mut reads, true), ["watch r:c"]);
    assert_eq!(watched(&mut reads, true), ["read c s2"]);
}

#[test]
fn a_refused_set_waits_for_the_next_read_however_often_the_slot_syncs() {
    let (mut reads, state) = reading();
    assert!(watched(&mut reads, false).is_empty());
    for _ in 0..3 {
        assert!(words(&reads.sync(true, &state)).is_empty());
    }
    assert_eq!(answer(&mut reads, 2, Ok(read("s1", FileBody::Unchanged))), ["watch r:a"]);
    watched(&mut reads, false);
    assert_eq!(words(&reads.apply(&CodeUpdate::Resync)), ["read a s1", "watch r:a"]);
}

#[test]
fn with_no_host_the_refusals_end() {
    let (mut reads, mut state) = (CodeReads::new("win"), CodeState::default());
    state.open("w", CodeTab { root: "r".into(), path: "a".into(), ..CodeTab::default() });
    assert_eq!(words(&reads.sync(true, &state)), ["read a ", "watch r:a"]);
    // Every command is refused at once.
    assert!(watched(&mut reads, false).is_empty());
    assert_eq!(answer(&mut reads, 1, Err("unavailable")), ["watch r:a"]);
    assert!(watched(&mut reads, false).is_empty());
    assert!(words(&reads.sync(true, &state)).is_empty());
}

#[test]
fn a_deleted_file_stays_watched_and_is_read_when_it_comes_back() {
    let (mut reads, state) = reading();
    watched(&mut reads, true);
    assert!(answer(&mut reads, 2, Err("workspace.file_not_found")).is_empty(), "the watch is not dropped");
    assert!(words(&reads.sync(true, &state)).is_empty() && reads.take_gone().is_none());
    assert_eq!(words(&reads.apply(&changed("r", "a"))), ["read a "]);
}

#[test]
fn only_a_read_that_finds_no_workspace_says_it_is_gone() {
    let (mut reads, _state) = reading();
    for (seq, code) in [(2, "unavailable"), (3, "workspace.file_not_found"), (4, "workspace.root_missing")] {
        answer(&mut reads, seq, Err(code));
        assert!(reads.take_gone().is_none(), "{code}");
    }
    answer(&mut reads, 5, Err("workspace.not_found"));
    assert_eq!(reads.take_gone().as_deref(), Some("w"));
}

#[test]
fn a_new_connection_waits_for_the_set_on_its_way() {
    let (mut reads, mut state) = reading();
    // The set of `a` is on its way, and the slot closes: nothing more is sent before its answer.
    assert!(words(&reads.sync(false, &state)).is_empty());
    assert!(words(&reads.apply(&CodeUpdate::Resync)).is_empty());
    // Which of the two the host took last is not known: the empty set goes out after it.
    assert_eq!(watched(&mut reads, true), ["watch "]);
    open(&mut state, "c");
}

#[test]
fn a_closing_window_lets_go_of_its_files_even_with_a_set_on_its_way() {
    let (mut reads, _state) = reading();
    assert_eq!(words(&reads.close()), ["watch "]);
    assert!(reads.shown().is_none());
}

#[test]
fn a_name_the_grid_would_not_take_is_not_asked_for_again() {
    let (mut reads, mut state) = (CodeReads::new("win"), CodeState::default());
    open(&mut state, "link");
    reads.sync(true, &state);
    let odd = FileRead { root_relative_path: "a\nb".into(), ..read("s", text("x")) };
    answer(&mut reads, 1, Ok(odd));
    assert!(reads.take_named().is_none());
    assert!(words(&reads.sync(true, &state)).iter().all(|word| !word.starts_with("read")));
    assert!(reads.shown().is_some());
}

#[test]
fn an_answer_of_another_window_is_not_taken() {
    let (mut state, mut first, mut second) = (CodeState::default(), CodeReads::new("1"), CodeReads::new("2"));
    open(&mut state, "a");
    first.sync(true, &state);
    second.sync(true, &state);
    let of = |owner, seq, result| CodeUpdate::Read { owner, seq, at: at("", "a"), result, marks: None };
    // The other window's quicker "unchanged", then its error, cross this one's read.
    let unchanged = of(first.owner, 10, Ok(Box::new(read("s", FileBody::Unchanged))));
    let failed = of(first.owner, 11, Err(RpcFailure { code: "workspace.file_not_found".into() }));
    assert!(words(&second.apply(&unchanged)).is_empty() && words(&second.apply(&failed)).is_empty());
    second.apply(&of(second.owner, 9, Ok(Box::new(read("s", text("mine"))))));
    assert!(second.shown().unwrap().body == text("mine") && second.failure().is_none());
    let link =
        |owner| CodeUpdate::Followed { owner, seq: 12, at: at("", "a"), destination: "b.md".into(), result: Ok(LinkVerdict::Anchor) };
    assert!(second.owns(&link(second.asker)) && !second.owns(&link(first.asker)));
    let Some(CodeCommand::Follow { owner, destination, .. }) = second.follow("b.md") else { panic!("no follow") };
    assert_eq!((owner, destination.as_str()), (second.asker, "b.md"));
    // The click on "open" asks again, with the stamp of what is shown, and only its own window takes the answer.
    let Some(CodeCommand::Check { owner, stamp, .. }) = second.check() else { panic!("no check") };
    assert_eq!((owner, stamp.as_str()), (second.asker, "s"));
    let checked = |owner| CodeUpdate::Checked { owner, at: at("", "a"), result: Ok(Box::new(read("s", FileBody::Unchanged))) };
    assert!(second.owns(&checked(second.asker)) && !second.owns(&checked(first.asker)));
}

#[test]
fn the_answer_to_another_windows_set_is_not_taken() {
    let (mut reads, state) = reading();
    let files = reads.sending.clone().unwrap();
    let other = CodeReads::new("2").owner;
    assert!(words(&reads.apply(&CodeUpdate::Watched { owner: other, files, result: Ok(()) })).is_empty());
    assert!(reads.sending.is_some() && words(&reads.sync(true, &state)).is_empty());
}

#[test]
fn a_locked_vault_releases_the_content_and_the_watch_and_reads_nothing() {
    let (mut reads, state) = reading();
    watched(&mut reads, true);
    assert_eq!(words(&reads.set_locked(true)), ["watch "]);
    assert!(reads.shown().is_none() && reads.reread().is_none());
    assert!(words(&reads.apply(&changed("r", "a"))).is_empty());
    assert!(words(&reads.apply(&CodeUpdate::Resync)).iter().all(|word| !word.starts_with("read")));
    assert!(words(&reads.sync(true, &state)).iter().all(|word| !word.starts_with("read")));
    assert!(reads.set_locked(false).is_empty());
    assert_eq!(words(&reads.sync(true, &state)).first().map(String::as_str), Some("read a "));
}

#[test]
fn a_file_outside_every_root_is_not_watched_and_is_read_again_with_its_stamp() {
    let (mut reads, mut state) = (CodeReads::new("win"), CodeState::default());
    open(&mut state, "~/x");
    reads.sync(true, &state);
    let outside = FileRead { root_name: String::new(), resolved_path: "/h/x".into(), ..read("s", text("x")) };
    assert!(answer(&mut reads, 1, Ok(outside)).is_empty());
    assert!(reads.take_named().unwrap().to == at("", "/h/x"));
    // What a window that comes into focus sends.
    assert_eq!(words(reads.reread().as_slice()), ["read /h/x s"]);
}

#[test]
fn a_late_answer_is_dropped_and_a_lost_connection_keeps_what_is_shown() {
    let (mut reads, _state) = reading();
    answer(&mut reads, 5, Ok(read("s", text("new"))));
    answer(&mut reads, 4, Ok(read("s", text("old"))));
    assert!(reads.shown().unwrap().body == text("new"));
    answer(&mut reads, 7, Err("unavailable"));
    assert!(reads.shown().is_some() && reads.failure() == Some("unavailable"));
    answer(&mut reads, 8, Err("workspace.file_not_found"));
    assert!(reads.shown().is_none() && reads.failure() == Some("workspace.file_not_found"));
}

#[test]
fn a_link_that_ends_like_its_target_is_not_a_spelling_of_it() {
    for (path, spelled) in [("/r/docs/a", false), ("docs/a", false), ("/r/a", true), ("./a", true)] {
        let (mut reads, mut state) = (CodeReads::new("win"), CodeState::default());
        open(&mut state, path);
        reads.sync(true, &state);
        answer(&mut reads, 1, Ok(read("s", text("x"))));
        assert_eq!(reads.take_named().unwrap().spelled, spelled, "{path}");
    }
}

#[test]
fn an_answer_to_what_was_asked_before_the_slot_closed_or_locked_is_not_taken() {
    let (mut reads, mut state) = (CodeReads::new("w"), CodeState::default());
    open(&mut state, "a.md");
    let ask = |reads: &CodeReads| match reads.follow("b.md") {
        Some(CodeCommand::Follow { owner, at, destination }) => {
            CodeUpdate::Followed { owner, seq: 1, at, destination, result: Ok(LinkVerdict::Anchor) }
        }
        _ => panic!("nothing asked"),
    };
    reads.sync(true, &state);
    let before = ask(&reads);
    assert!(reads.owns(&before));
    reads.sync(false, &state);
    reads.sync(true, &state);
    assert!(!reads.owns(&before), "closed since");
    let before = ask(&reads);
    reads.set_locked(true);
    reads.set_locked(false);
    reads.sync(true, &state);
    assert!(!reads.owns(&before), "locked since");
}

fn marks(turn: &str) -> LineMarks {
    let gone = LineChange {
        kind: ChangeKind::Deleted,
        start_line: 1,
        line_count: 0,
        old_start_line: 1,
        old_line_count: 1,
        old_text: "x".into(),
        old_text_cut: false,
    };
    LineMarks::Ready { turn_id: turn.to_owned(), changes: vec![gone].into(), added: 0, removed: 1 }
}

/// The host's answer with marks to the read of the tab in view.
fn marked(reads: &mut CodeReads, seq: u64, read: FileRead, marks: Option<LineMarks>) {
    let at = reads.want.clone().unwrap();
    reads.apply(&CodeUpdate::Read { owner: reads.owner, seq, at, result: Ok(Box::new(read)), marks });
}

/// The session and the change asked for in full by a read command.
fn asked(command: Option<CodeCommand>) -> (String, u32) {
    let Some(CodeCommand::Read { ask, .. }) = command else { panic!("no read") };
    (ask.session_id, ask.full_old_line)
}

fn open_places(reads: &CodeReads) -> Option<bool> {
    match reads.marks()? {
        FileMarks::Ready(lines) => Some(lines.is_open(1)),
        _ => None,
    }
}

#[test]
fn marks_stay_with_the_content_they_were_answered_with() {
    let (mut reads, _) = reading();
    assert!(reads.marks().is_none());
    marked(&mut reads, 2, read("s2", text("two")), Some(marks("t")));
    assert!(reads.toggle_old(1));
    marked(&mut reads, 3, read("s2", FileBody::Unchanged), None);
    assert_eq!(open_places(&reads), Some(true));
    // New content without marks: a file that is no whole text has none.
    marked(&mut reads, 4, read("s3", FileBody::Binary), None);
    assert!(reads.marks().is_none() && !reads.toggle_old(1));
}

#[test]
fn a_read_asks_for_the_session_of_the_tab_and_for_the_change_to_be_whole() {
    let (mut reads, mut state) = reading();
    assert_eq!(asked(reads.reread()), (String::new(), 0));
    assert_eq!(asked(reads.show_all(7)), (String::new(), 7));
    // Later reads keep asking for it, so that it is not cut again.
    assert_eq!(asked(reads.reread()), (String::new(), 7));
    // The same file, clicked in a session: read again for that session's turn.
    state.open("w", CodeTab { root: "r".into(), path: "a".into(), session_id: Some("s1".into()), ..CodeTab::default() });
    let commands = reads.sync(true, &state);
    assert_eq!(commands.len(), 1);
    assert_eq!(asked(commands.into_iter().next()), ("s1".to_owned(), 0));
}

#[test]
fn a_locked_vault_takes_the_marks_and_their_old_text_away() {
    let (mut reads, _) = reading();
    marked(&mut reads, 2, read("s2", text("two")), Some(marks("t")));
    reads.set_locked(true);
    assert!(reads.marks().is_none());
}

#[test]
fn a_closed_window_holds_no_marks() {
    let (mut reads, _) = reading();
    marked(&mut reads, 2, read("s2", text("two")), Some(marks("t")));
    reads.close();
    assert!(reads.marks().is_none() && reads.shown().is_none());
}

#[test]
fn no_marks_stay_from_another_file_session_or_refused_read() {
    let marked = |reads: &mut CodeReads, seq: u64| {
        let mut update = reads.answer_marked(read("s1", text("one"))).unwrap();
        if let CodeUpdate::Read { seq: held, .. } = &mut update {
            *held = seq;
        }
        reads.apply(&update);
        assert!(reads.marks().is_some());
    };
    let (mut reads, mut state) = reading();
    marked(&mut reads, 2);
    // Clicked in a session: asked whole, and nothing of the other turn stands meanwhile.
    state.open("w", CodeTab { root: "r".into(), path: "a".into(), session_id: Some("s1".into()), ..CodeTab::default() });
    assert_eq!(words(&reads.sync(true, &state)), ["read a "]);
    assert!(reads.marks().is_none() && reads.shown().is_some());
    marked(&mut reads, 3);
    assert!(answer(&mut reads, 4, Err("fs.not_found")).is_empty());
    assert!(reads.marks().is_none());
    marked(&mut reads, 5);
    open(&mut state, "/r/b");
    reads.sync(true, &state);
    assert!(reads.marks().is_none());
}
