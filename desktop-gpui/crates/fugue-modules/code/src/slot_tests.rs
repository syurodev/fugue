use std::cell::RefCell;
use std::rc::Rc;

use fugue_store::{CodeTab, FileAt, LinkVerdict};
use gpui::{div, prelude::*, TestAppContext, VisualTestContext};

use super::*;

/// The slot in a box of a slot's size.
struct Host(Entity<CodeSlot>);

impl gpui::Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(ui_kit::screen_px(600.0)).h(ui_kit::screen_px(400.0)).child(self.0.clone())
    }
}

struct Bench<'a> {
    slot: Entity<CodeSlot>,
    state: CodeState,
    asked: Rc<RefCell<Vec<CodeAction>>>,
    cx: &'a mut VisualTestContext,
}

fn bench(cx: &mut TestAppContext) -> Bench<'_> {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let store = cx.new(|cx| SessionStore::demo(Vec::new(), "", cx));
    let slot = cx.new(|cx| CodeSlot::new("window", store, cx));
    let asked: Rc<RefCell<Vec<CodeAction>>> = Rc::default();
    let heard = asked.clone();
    cx.update(|cx| cx.subscribe(&slot, move |_, action: &CodeAction, _| heard.borrow_mut().push(action.clone())).detach());
    let shown = slot.clone();
    // Under the Kit's root, as in the app: it is what copies a selection.
    let (_, cx) = cx.add_window_view(|window, cx| {
        let host = cx.new(|_| Host(shown));
        gpui_component::Root::new(host, window, cx)
    });
    Bench { slot, state: CodeState::default(), asked, cx }
}

fn file(path: &str, content: &str) -> FileRead {
    FileRead {
        body: FileBody::Text { content: content.into(), total_lines: content.lines().count() as u64, truncated: false },
        language: if path.ends_with(".md") { "markdown".into() } else { "rust".into() },
        size: content.len() as u64,
        resolved_path: path.into(),
        // Outside every root, so that the read gives the tab no other name.
        root_name: String::new(),
        several_roots: false,
        root_relative_path: String::new(),
        stamp: format!("{path}:{}", content.len()),
        may_open: false,
    }
}

impl Bench<'_> {
    fn frames(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| window.draw(cx).clear(cx));
            self.cx.update(|window, cx| window.simulate_next_frame(cx));
        }
        self.cx.run_until_parked();
    }

    fn sync(&mut self) {
        let state = self.state.clone();
        self.slot.update(self.cx, |slot, cx| slot.sync(true, false, &state, cx));
        self.frames();
    }

    fn open(&mut self, workspace: &str, path: &str, line: Option<u32>) {
        self.state.open(workspace, CodeTab { path: path.into(), line, ..CodeTab::default() });
        self.sync();
    }

    /// The host's answer to the read the slot has asked.
    fn read(&mut self, content: &str) {
        let update = self.slot.read_with(self.cx, |slot, _| {
            let (_, tab) = slot.code.active().unwrap();
            slot.reads.answer(Ok(file(&tab.path, content))).unwrap()
        });
        let store = self.slot.read_with(self.cx, |slot, _| slot.store.clone());
        store.update(self.cx, |_, cx| cx.emit(update));
        self.frames();
    }

    fn column(&mut self) -> ui_kit::ColumnState {
        self.slot.update(self.cx, |slot, _| slot.reading_of_view().unwrap().column.clone())
    }

    fn top_piece(&mut self) -> usize {
        self.column().top().0
    }

    fn offset(&mut self) -> gpui::Pixels {
        self.column().top().1
    }

    /// Scrolls the page so that `within` of piece `at` is above the view.
    fn scroll_to(&mut self, at: usize, within: f32) {
        self.column().go_to(at, 0.0);
        self.slot.update(self.cx, |_, cx| cx.notify());
        self.frames();
        self.column().scroll_by(ui_kit::screen_px(within));
        self.slot.update(self.cx, |_, cx| cx.notify());
        self.frames();
    }

    fn line(&mut self) -> u32 {
        let jumps = self.state.jumps();
        self.slot.read_with(self.cx, |slot, cx| slot.position(jumps, cx)).unwrap().1
    }
}

/// Many pieces, one a part.
fn document() -> String {
    (0..300).map(|n| format!("## Part {n}\n\nWords of part {n}, enough of them to fill a line of the page.\n\n")).collect()
}

#[gpui::test]
fn a_document_is_found_where_it_was_left(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    let text = document();
    bench.open("w1", "a.md", None);
    bench.read(&text);
    bench.scroll_to(9, 7.0);
    let left = bench.offset();
    assert_eq!(bench.top_piece(), 9);
    // Another file, another workspace, and back. The second file is one the other workspace has not.
    bench.open("w1", "b.md", None);
    bench.read(&text);
    bench.scroll_to(5, 0.0);
    bench.open("w2", "a.md", None);
    bench.read(&text);
    assert_eq!(bench.top_piece(), 0, "the same path in another workspace is another file");
    bench.open("w1", "a.md", None);
    bench.read(&text);
    assert_eq!((bench.top_piece(), bench.offset()), (9, left));
    bench.open("w1", "b.md", None);
    bench.read(&text);
    assert_eq!(bench.top_piece(), 5, "kept while another workspace was shown");
}

#[gpui::test]
fn a_document_is_found_again_from_the_line_its_tab_kept(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    let text = document();
    bench.open("w1", "a.md", None);
    bench.read(&text);
    // Further down than the head that is shown ahead of the whole.
    bench.scroll_to(250, 0.0);
    let line = bench.line();
    assert_eq!(line, 1000, "the line of the piece at the top");
    // As after a restart: the tab has its line and the slot has nothing drawn.
    let mut state = CodeState::default();
    state.open("w1", CodeTab { path: "a.md".into(), ..CodeTab::default() });
    state.set_scroll(line);
    bench.slot.update(bench.cx, |slot, cx| {
        slot.readings.clear();
        slot.sync(false, false, &CodeState::default(), cx);
    });
    bench.state = state;
    bench.sync();
    bench.read(&text);
    assert_eq!((bench.top_piece(), bench.line()), (250, 1000));
}

#[gpui::test]
fn the_vault_keeps_no_page_and_the_place_comes_back(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    bench.open("w1", "a.md", None);
    bench.read(&document());
    let state = bench.state.clone();
    bench.slot.update(bench.cx, |slot, cx| slot.sync(true, true, &state, cx));
    bench.frames();
    assert!(bench.slot.read_with(bench.cx, |slot, _| slot.readings.is_empty()));
}

#[gpui::test]
fn a_document_too_long_to_read_is_shown_as_source(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    bench.open("w1", "a.md", None);
    bench.read(&"Words on a line of their own.\n\n".repeat(crate::reading::READING_MAX / 20));
    bench.slot.read_with(bench.cx, |slot, _| {
        assert!(slot.unreadable().is_some() && !slot.reading());
        assert!(slot.editor.is_some() && slot.readings.is_empty());
    });
}

/// The text of the pieces between two presses, as copied.
fn copied(bench: &mut Bench<'_>) -> String {
    bench.cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-c" });
    bench.cx.run_until_parked();
    bench.cx.update(|_, cx| ui_kit::clipboard_text(cx)).unwrap_or_default()
}

/// A point on the words of piece `at`, which is drawn.
fn on_words(bench: &mut Bench<'_>, at: usize, x: f32) -> gpui::Point<gpui::Pixels> {
    let column = bench.column();
    let (_, top, height) = column.drawn().into_iter().find(|piece| piece.0 == at).unwrap();
    let left = ui_kit::screen_px(x);
    gpui::point(column_left(&column) + left, top + height - ui_kit::screen_px(24.0))
}

fn column_left(column: &ui_kit::ColumnState) -> gpui::Pixels {
    use gpui_component::scroll::ScrollbarHandle as _;
    column.viewport_bounds().left()
}

#[gpui::test]
fn a_selection_over_pieces_copies_all_of_it_also_from_off_screen(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    bench.open("w1", "a.md", None);
    bench.read(&document());
    let from = on_words(&mut bench, 0, 17.0);
    bench.cx.simulate_mouse_down(from, gpui::MouseButton::Left, gpui::Modifiers::default());
    bench.cx.simulate_mouse_up(from, gpui::MouseButton::Left, gpui::Modifiers::default());
    // Far enough that the first piece has left the screen.
    bench.scroll_to(20, 0.0);
    let to = on_words(&mut bench, 22, 300.0);
    bench.cx.simulate_mouse_down(to, gpui::MouseButton::Left, gpui::Modifiers::shift());
    bench.cx.simulate_mouse_up(to, gpui::MouseButton::Left, gpui::Modifiers::shift());
    bench.frames();
    let text = copied(&mut bench);
    let at: Vec<usize> = (0..=22).map(|n| text.find(&format!("of part {n},")).unwrap_or_else(|| panic!("part {n} of {text:?}"))).collect();
    assert!(at.windows(2).all(|pair| pair[0] < pair[1]), "out of order");
}

#[gpui::test]
fn select_all_on_a_page_selects_the_whole_source(cx: &mut TestAppContext) {
    cx.update(crate::bind_keys);
    let mut bench = bench(cx);
    let text = document();
    bench.open("w1", "a.md", None);
    bench.read(&text);
    let at = on_words(&mut bench, 1, 40.0);
    bench.cx.simulate_click(at, gpui::Modifiers::default());
    bench.cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-a" } else { "ctrl-a" });
    bench.cx.run_until_parked();
    assert_eq!(bench.asked.borrow().last(), Some(&CodeAction::Source(true)));
    bench.state.set_source(true);
    bench.sync();
    bench.read(&text);
    assert_eq!(copied(&mut bench), text);
}

#[gpui::test]
fn a_named_line_is_gone_to_again_and_the_old_place_is_not_kept_over_it(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    let code: String = (0..4000).map(|n| format!("let line_{n} = {n};\n")).collect();
    bench.open("w1", "a.rs", None);
    bench.read(&code);
    // The same file, already in view, is asked for at a line.
    bench.state.open("w1", CodeTab { path: "a.rs".into(), line: Some(3000), ..CodeTab::default() });
    let jumps = bench.state.jumps();
    let stale = bench.slot.read_with(bench.cx, |slot, cx| slot.position(jumps, cx));
    assert!(stale.is_none(), "the line of before would be saved over the one asked for");
    bench.sync();
    for _ in 0..4 {
        bench.cx.executor().advance_clock(std::time::Duration::from_millis(100));
        bench.frames();
    }
    let jumps = bench.state.jumps();
    let (key, line) = bench.slot.read_with(bench.cx, |slot, cx| slot.position(jumps, cx)).unwrap();
    assert_eq!((key.0.as_str(), key.2.as_str()), ("w1", "a.rs"));
    assert!((2990..3000).contains(&line), "{line}");
}

#[gpui::test]
fn a_named_line_of_a_document_opens_its_piece(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    let text = document();
    bench.open("w1", "a.md", None);
    bench.read(&text);
    bench.open("w1", "a.md", Some(801));
    assert_eq!(bench.top_piece(), 200);
    let lit = bench.slot.update(bench.cx, |slot, _| slot.reading_of_view().unwrap().lit.map(|(piece, _)| piece));
    assert_eq!(lit, Some(200));
    // It tints once: a tab left and come back to is found as it is.
    bench.open("w1", "b.md", None);
    bench.read(&text);
    bench.open("w1", "a.md", None);
    bench.read(&text);
    let lit = bench.slot.update(bench.cx, |slot, _| slot.reading_of_view().unwrap().lit);
    assert_eq!((lit, bench.top_piece()), (None, 200));
}

#[gpui::test]
fn an_answer_that_comes_after_the_slot_closed_or_the_vault_locked_leads_nowhere(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    bench.open("w1", "a.md", None);
    bench.read("[b](b.md)");
    let answer = |bench: &mut Bench| {
        let at = FileAt { workspace_id: "w1".into(), root: String::new(), path: "a.md".into() };
        let verdict = LinkVerdict::File { path: "b.md".into(), line: None, line_end: None };
        let update = CodeUpdate::Followed { owner: 0, seq: 1, at, destination: "b.md".into(), result: Ok(verdict) };
        bench.asked.borrow_mut().clear();
        bench.slot.update(bench.cx, |slot, cx| slot.followed(&update, cx));
        bench.cx.run_until_parked();
        bench.asked.borrow().iter().any(|action| matches!(action, CodeAction::Open { .. }))
    };
    assert!(answer(&mut bench));
    let state = bench.state.clone();
    bench.slot.update(bench.cx, |slot, cx| slot.sync(false, false, &state, cx));
    assert!(!answer(&mut bench), "closed");
    bench.slot.update(bench.cx, |slot, cx| slot.sync(true, true, &state, cx));
    assert!(!answer(&mut bench), "locked");
}

#[gpui::test]
fn a_second_answer_of_the_same_text_does_not_lose_the_first_parse(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    bench.open("w1", "a.md", None);
    let text = document();
    let update = bench.slot.read_with(bench.cx, |slot, _| slot.reads.answer(Ok(file("a.md", &text))).unwrap());
    let store = bench.slot.read_with(bench.cx, |slot, _| slot.store.clone());
    // The same file twice, each in a text of its own, drawn in between and with the parse still under way.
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
fn a_named_line_of_a_file_that_changed_is_found_in_the_new_text(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    let text = document();
    bench.open("w1", "a.md", None);
    bench.read(&text);
    bench.open("w1", "b.md", None);
    bench.read(&text);
    // A part of forty more lines comes in above the named one.
    let grown = format!("{}{text}", "## New\n\nWords.\n\n".repeat(10));
    bench.state.open("w1", CodeTab { path: "a.md".into(), line: Some(841), ..CodeTab::default() });
    bench.sync();
    bench.read(&grown);
    let lit = bench.slot.update(bench.cx, |slot, _| slot.reading_of_view().unwrap().lit.map(|(piece, _)| piece));
    assert_eq!((lit, bench.top_piece()), (Some(210), 210));
    // Its tint is over once it has left the screen.
    bench.scroll_to(20, 0.0);
    assert_eq!(bench.slot.update(bench.cx, |slot, _| slot.reading_of_view().unwrap().lit), None);
}

#[gpui::test]
fn a_document_nested_too_deeply_is_shown_as_source_at_the_named_line(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    let deep = format!("{}{} x\n", "Words.\n\n".repeat(400), ">".repeat(3000));
    bench.open("w1", "a.md", Some(700));
    bench.read(&deep);
    bench.slot.read_with(bench.cx, |slot, _| assert!(slot.unreadable().is_some() && !slot.reading() && slot.editor.is_some()));
    for _ in 0..4 {
        bench.cx.executor().advance_clock(std::time::Duration::from_millis(100));
        bench.frames();
    }
    let line = bench.line();
    assert!((690..700).contains(&line), "{line}");
    // A text that can be read is read again.
    bench.read("# Short\n");
    bench.slot.read_with(bench.cx, |slot, _| assert!(slot.unreadable().is_none() && slot.reading()));
}

#[gpui::test]
fn a_tab_left_and_come_back_to_during_the_parse_gets_its_pieces(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    let text = document();
    bench.open("w1", "a.md", None);
    // Answered and drawn, the parse not yet run.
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
    let pieces = bench.slot.update(bench.cx, |slot, _| slot.reading_of_view().unwrap().pieces.len());
    assert!(pieces >= 300, "{pieces}");
}
