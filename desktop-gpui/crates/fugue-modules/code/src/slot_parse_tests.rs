use std::cell::RefCell;

use fugue_docview::{answer, Answer, Answered, Read};
use fugue_store::{CodeCommand, LinkVerdict};

use super::*;
use crate::reading::LIMIT;

type Asked = Vec<Answer<Read>>;

thread_local!(static ASKED: RefCell<Asked> = RefCell::default());

/// A reader that answers when the test does.
fn held(_: std::sync::Arc<str>) -> Answered<Read> {
    let (sender, answered) = answer();
    ASKED.with_borrow_mut(|asked| asked.push(sender));
    answered
}

fn asked() -> usize {
    ASKED.with_borrow(Vec::len)
}

#[gpui::test]
fn one_document_is_read_at_a_time_and_one_too_slow_is_shown_as_source(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    bench.slot.update(bench.cx, |slot, _| slot.read_pieces = held);
    bench.open("w1", "a.md", None);
    bench.read("# A\n");
    bench.open("w1", "b.md", None);
    bench.read("# B\n");
    assert_eq!(asked(), 1, "the second waits");
    bench.cx.executor().advance_clock(LIMIT);
    bench.frames();
    assert_eq!(asked(), 1, "the thread past its limit is still the only one");
    bench.open("w1", "a.md", None);
    bench.read("# A\n");
    bench.slot.read_with(bench.cx, |slot, _| assert!(slot.unreadable().is_some() && slot.editor.is_some()));
    // It was told to stop, and the reason says time, not nesting.
    assert!(ASKED.with_borrow(|asked| asked[0].given_up()));
    bench.slot.read_with(bench.cx, |slot, _| assert!(slot.unreadable().is_some_and(|why| why.starts_with("Takes too long"))));
    // It ends at last: the one that waits has its turn.
    drop(ASKED.with_borrow_mut(|asked| asked.remove(0)));
    bench.open("w1", "b.md", None);
    bench.read("# B\n");
    bench.frames();
    assert_eq!(asked(), 1);
    // A new text of the slow file is read again.
    bench.open("w1", "a.md", None);
    bench.read("# A, shorter\n");
    bench.slot.read_with(bench.cx, |slot, _| assert!(slot.unreadable().is_none()));
}

#[gpui::test]
fn a_second_answer_of_the_same_text_does_not_lose_the_first_parse(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    bench.open("w1", "a.md", None);
    let text = document();
    let update = bench.slot.read_with(bench.cx, |slot, _| slot.reads.answer(Ok(file("a.md", &text))).unwrap());
    let store = bench.slot.read_with(bench.cx, |slot, _| slot.store.clone());
    // Twice, each in a text of its own, drawn in between, the parse still under way.
    let again = bench.slot.read_with(bench.cx, |slot, _| slot.reads.answer(Ok(file("a.md", &text))));
    for update in [Some(update), again].into_iter().flatten() {
        bench.cx.update(|window, cx| {
            store.update(cx, |_, cx| cx.emit(update));
            window.draw(cx).clear(cx);
        });
    }
    bench.frames();
    let pieces = bench.slot.update(bench.cx, |slot, _| slot.reading_of_view().unwrap().pieces.len());
    assert!(pieces >= 300, "{pieces}");
}

#[gpui::test]
fn a_tab_left_and_come_back_to_during_the_parse_gets_its_pieces(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    let text = document();
    bench.open("w1", "a.md", None);
    let answer = |bench: &mut Bench| {
        let update = bench.slot.read_with(bench.cx, |slot, _| {
            let (_, tab) = slot.code.active().unwrap();
            slot.reads.answer(Ok(file(&tab.path, &text))).unwrap()
        });
        let store = bench.slot.read_with(bench.cx, |slot, _| slot.store.clone());
        bench.cx.update(|window, cx| {
            store.update(cx, |_, cx| cx.emit(update));
            window.draw(cx).clear(cx);
        });
    };
    answer(&mut bench);
    for path in ["b.md", "a.md"] {
        bench.state.open("w1", CodeTab { path: path.into(), ..CodeTab::default() });
        let state = bench.state.clone();
        bench.cx.update(|window, cx| {
            bench.slot.update(cx, |slot, cx| slot.sync(true, false, &state, cx));
            window.draw(cx).clear(cx);
        });
    }
    answer(&mut bench);
    bench.frames();
    assert!(bench.slot.update(bench.cx, |slot, _| slot.reading_of_view().unwrap().pieces.len()) >= 300);
}

#[gpui::test]
fn a_reread_keeps_the_place_by_piece_until_the_text_above_it_changes(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    let text = document();
    bench.open("w1", "a.md", None);
    bench.read(&text);
    bench.scroll_to(9, 30.0);
    let (top, offset, line) = (bench.top_piece(), bench.offset(), bench.line());
    bench.read(&format!("{text}\n## Added below\n\ntext\n"));
    assert_eq!((bench.top_piece(), bench.offset()), (top, offset));
    // Every piece another text, so that none is found again, and the added ones longer: the line read is kept.
    let added: String = (0..8).map(|n| format!("## New {n}\n\na\n\nb\n\nc\n\n")).collect();
    bench.read(&format!("{added}{}", text.replace("Words", "Other words")));
    assert!(bench.line().abs_diff(line) <= 2, "{} {line}", bench.line());
}

/// The host's verdict on a link pressed in the file in view.
fn followed(bench: &mut Bench, destination: &str, verdict: LinkVerdict) {
    let commands = bench.slot.update(bench.cx, |slot, _| slot.reads.follow(destination));
    let Some(CodeCommand::Follow { owner, at, destination }) = commands.into_iter().next() else { panic!("no follow") };
    let store = bench.slot.read_with(bench.cx, |slot, _| slot.store.clone());
    let update = CodeUpdate::Followed { owner, seq: 1, at, destination, result: Ok(verdict) };
    store.update(bench.cx, |_, cx| cx.emit(update));
    bench.frames();
}

#[gpui::test]
fn a_link_with_a_name_goes_to_that_heading_or_says_there_is_none(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    bench.open("w1", "a.md", None);
    bench.read(&document());
    followed(&mut bench, "#part-200", LinkVerdict::Anchor);
    assert!(bench.line().abs_diff(800) <= 4, "{}", bench.line());
    assert!(bench.slot.read_with(bench.cx, |slot, _| slot.notice.is_none()));
    followed(&mut bench, "#no-such-part", LinkVerdict::Anchor);
    assert_eq!(bench.slot.read_with(bench.cx, |slot, _| slot.notice.clone()), Some("This heading was not found.".into()));
    // In another file: it waits for that file to be opened and read.
    followed(&mut bench, "b.md#part-100", LinkVerdict::File { path: "b.md".into(), line: None, line_end: None });
    assert!(bench.asked.borrow().contains(&CodeAction::Source(false)), "a tab left in its source is turned back");
    bench.open("w1", "b.md", None);
    bench.read(&document());
    assert!(bench.line().abs_diff(400) <= 4, "{}", bench.line());
}

#[gpui::test]
fn a_page_behind_that_is_refused_leaves_the_jump_of_the_one_in_view(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    bench.slot.update(bench.cx, |slot, _| slot.read_pieces = held);
    bench.open("w1", "a.md", Some(3));
    bench.read("# A\n\ntext\n");
    bench.open("w1", "b.rs", Some(700));
    bench.cx.executor().advance_clock(LIMIT);
    bench.frames();
    bench.slot.read_with(bench.cx, |slot, _| {
        assert_eq!(slot.pending, slot.active_key());
        assert!(slot.pending.as_ref().is_some_and(|key| key.2 == "b.rs"));
    });
}

#[gpui::test]
fn a_name_not_gone_to_yet_is_dropped_with_its_tab(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    // The link is pressed while its document has no pieces yet.
    bench.slot.update(bench.cx, |slot, _| slot.read_pieces = held);
    bench.open("w1", "a.md", None);
    bench.read(&document());
    followed(&mut bench, "#part-200", LinkVerdict::Anchor);
    assert!(bench.slot.read_with(bench.cx, |slot, _| slot.aim.is_some()), "not gone to yet");
    bench.open("w1", "b.md", None);
    bench.slot.update(bench.cx, |slot, _| slot.read_pieces = at_once);
    bench.read(&document());
    // The reading that never answered is given up, and the next one starts.
    bench.cx.executor().advance_clock(LIMIT);
    bench.frames();
    assert!(bench.slot.read_with(bench.cx, |slot, _| slot.aim.is_none()));
    assert_eq!((bench.top_piece(), bench.slot.read_with(bench.cx, |slot, _| slot.notice.clone())), (0, None));
}

#[gpui::test]
fn a_name_from_outside_the_slot_is_gone_to_once_its_file_is_read(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    let go = |bench: &mut Bench, name: &str| {
        bench.slot.update(bench.cx, |slot, cx| slot.go_to(Some(name.to_owned()), cx));
        bench.frames();
    };
    bench.open("w1", "a.md", None);
    go(&mut bench, "part-200");
    bench.read(&document());
    assert!(bench.line().abs_diff(800) <= 4, "{}", bench.line());
    assert!(bench.slot.read_with(bench.cx, |slot, _| slot.notice.is_none()));
    bench.open("w1", "b.md", None);
    go(&mut bench, "no-such-part");
    bench.read(&document());
    assert_eq!(bench.top_piece(), 0);
    assert_eq!(bench.slot.read_with(bench.cx, |slot, _| slot.notice.clone()), Some("This heading was not found.".into()));
}

#[gpui::test]
fn a_name_waited_for_moves_with_a_file_the_host_spells_another_way(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    bench.open("w1", "a.md", None);
    bench.slot.update(bench.cx, |slot, cx| {
        slot.go_to(Some("part".to_owned()), cx);
        let from = slot.active_key().unwrap();
        let to = (from.0.clone(), from.1.clone(), "A.md".to_owned());
        slot.aim_renamed(&from, &to);
        slot.seek(&to, cx);
        assert_eq!(slot.seeking(), Some("part"), "still waited for under its new name");
    });
}

#[gpui::test]
fn a_name_waited_for_is_dropped_on_lock_close_workspace_and_the_way_back(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    let wait = |bench: &mut Bench| {
        bench.open("w1", "a.md", None);
        bench.slot.update(bench.cx, |slot, cx| slot.go_to(Some("part".to_owned()), cx));
    };
    let held = |bench: &mut Bench| bench.slot.read_with(bench.cx, |slot, _| slot.seeking().is_some());
    let sync = |bench: &mut Bench, open: bool, locked: bool| {
        let state = bench.state.clone();
        bench.slot.update(bench.cx, |slot, cx| slot.sync(open, locked, &state, cx));
    };
    for (open, locked) in [(true, true), (false, false)] {
        wait(&mut bench);
        sync(&mut bench, open, locked);
        assert!(!held(&mut bench), "open {open}, locked {locked}");
        sync(&mut bench, true, false);
    }
    wait(&mut bench);
    bench.slot.update(bench.cx, |slot, cx| slot.close(cx));
    assert!(!held(&mut bench), "the window closes");
    wait(&mut bench);
    bench.open("w2", "a.md", None);
    assert!(!held(&mut bench), "another workspace");
    // A link to another file, left for the first tab before that file was read.
    bench.open("w1", "a.md", None);
    bench.read(&document());
    followed(&mut bench, "b.md#part-100", LinkVerdict::File { path: "b.md".into(), line: None, line_end: None });
    bench.open("w1", "b.md", None);
    assert!(held(&mut bench), "on its way");
    bench.open("w1", "a.md", None);
    assert!(!held(&mut bench), "back where it was pressed");
}

#[gpui::test]
fn a_read_that_names_the_file_another_way_takes_the_name_waited_for_along(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    bench.slot.update(bench.cx, |slot, _| slot.read_pieces = held);
    bench.open("w1", "a.md", None);
    bench.slot.update(bench.cx, |slot, cx| slot.go_to(Some("no-such-part".to_owned()), cx));
    // As the grid does: it takes the name as soon as the slot tells it, before anything is drawn again.
    let mut grid = bench.state.clone();
    let slot = bench.slot.clone();
    bench.cx.update(|_, cx| {
        cx.subscribe(&slot, move |slot, action: &CodeAction, cx| {
            if let CodeAction::Renamed(Renamed { from, to, spelled }) = action {
                grid.name(&from.workspace_id, &from.root, &from.path, (&to.root, &to.path), *spelled);
                slot.update(cx, |slot, cx| slot.sync(true, false, &grid, cx));
            }
        })
        .detach();
    });
    let update = bench.slot.read_with(bench.cx, |slot, _| {
        let named = FileRead { root_name: "r".into(), root_relative_path: "a.md".into(), ..file("a.md", "# Part\n") };
        slot.reads.answer(Ok(named)).unwrap()
    });
    let store = bench.slot.read_with(bench.cx, |slot, _| slot.store.clone());
    store.update(bench.cx, |_, cx| cx.emit(update));
    bench.frames();
    let parsed = ASKED.with_borrow_mut(|asked| asked.remove(0));
    let reading = fugue_docview::read_pieces("# Part\n".into());
    let cut = loop {
        match reading.taken() {
            Some(cut) => break cut.unwrap_or(Err(fugue_docview::Refusal::Slow)),
            None => std::thread::yield_now(),
        }
    };
    parsed.send(cut);
    bench.frames();
    // Looked for under the new name, and said to be missing. Left under the old one it would be dropped in silence.
    let said = bench.slot.read_with(bench.cx, |slot, _| slot.notice.clone());
    assert_eq!(said, Some("This heading was not found.".into()));
}
