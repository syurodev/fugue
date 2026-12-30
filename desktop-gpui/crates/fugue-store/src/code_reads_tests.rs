use fugue_hostlink::RpcFailure;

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
        CodeCommand::Read { at, stamp } => format!("read {} {stamp}", at.path),
        CodeCommand::Watch { files, .. } => {
            let files: Vec<String> = files.iter().map(|at| format!("{}:{}", at.root, at.path)).collect();
            format!("watch {}", files.join(" "))
        }
        CodeCommand::Follow { .. } => "follow".to_owned(),
    };
    commands.iter().map(word).collect()
}

fn answer(reads: &mut CodeReads, seq: u64, path: &str, result: Result<FileRead, &str>) -> Vec<String> {
    let at = FileAt { workspace_id: "w".into(), root: String::new(), path: path.into() };
    let result = result.map(Box::new).map_err(|code| RpcFailure { code: code.into() });
    words(&reads.apply(&CodeUpdate::Read { seq, at, result }))
}

#[test]
fn only_the_tab_in_view_is_read_and_nothing_while_the_slot_is_closed() {
    let (mut reads, mut state) = (CodeReads::new("win"), CodeState::default());
    open(&mut state, "a");
    open(&mut state, "/abs/b");
    assert!(words(&reads.sync(false, &state)).is_empty());
    assert_eq!(words(&reads.sync(true, &state)), ["read /abs/b ", "watch :a"]);
    assert!(words(&reads.sync(true, &state)).is_empty());
    state.activate(0);
    assert_eq!(words(&reads.sync(true, &state)), ["read a "]);
    assert_eq!(words(&reads.sync(false, &state)), ["watch "]);
    assert!(reads.shown().is_none() && words(&reads.apply(&CodeUpdate::Resync)).is_empty());
}

#[test]
fn a_change_of_the_watched_file_reads_it_again_with_its_stamp() {
    let (mut reads, mut state) = (CodeReads::new("win"), CodeState::default());
    open(&mut state, "/r/a");
    reads.sync(true, &state);
    // The read says where the file is below a root, which is then watched.
    assert_eq!(answer(&mut reads, 1, "/r/a", Ok(read("s1", text("one")))), ["watch r:a"]);
    let changed =
        |path: &str| CodeUpdate::Changed { at: FileAt { workspace_id: "w".into(), root: "r".into(), path: path.into() }, deleted: false };
    assert!(words(&reads.apply(&changed("other"))).is_empty());
    assert_eq!(words(&reads.apply(&changed("a"))), ["read /r/a s1"]);
    answer(&mut reads, 2, "/r/a", Ok(read("s1", FileBody::Unchanged)));
    assert!(reads.shown().unwrap().body == text("one"), "what is shown stays");
    assert_eq!(words(&reads.apply(&CodeUpdate::Resync)), ["read /r/a s1", "watch r:a"]);
}

#[test]
fn a_late_answer_is_dropped_and_a_lost_connection_keeps_what_is_shown() {
    let (mut reads, mut state) = (CodeReads::new("win"), CodeState::default());
    open(&mut state, "a");
    reads.sync(true, &state);
    answer(&mut reads, 5, "a", Ok(read("s", text("new"))));
    answer(&mut reads, 4, "a", Ok(read("s", text("old"))));
    assert!(answer(&mut reads, 6, "b", Ok(read("s", text("b")))).is_empty());
    assert!(reads.shown().unwrap().body == text("new"));
    answer(&mut reads, 7, "a", Err("unavailable"));
    assert!(reads.shown().is_some() && reads.failure() == Some("unavailable"));
    answer(&mut reads, 8, "a", Err("workspace.file_not_found"));
    assert!(reads.shown().is_none() && reads.failure() == Some("workspace.file_not_found"));
}
