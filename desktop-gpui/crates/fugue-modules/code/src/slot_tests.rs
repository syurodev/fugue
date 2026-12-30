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
    let (_, cx) = cx.add_window_view(|_, _| Host(shown));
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

    fn top_piece(&mut self) -> usize {
        self.slot.update(self.cx, |slot, _| slot.reading_of_view().unwrap().list.logical_scroll_top().item_ix)
    }
}

/// Over 4 KiB, which the Kit reads behind the screen, and many pieces.
fn document() -> String {
    (0..300).map(|n| format!("## Part {n}\n\nWords of part {n}, enough of them to fill a line of the page.\n\n")).collect()
}

#[gpui::test]
fn a_document_is_found_where_it_was_left(cx: &mut TestAppContext) {
    let mut bench = bench(cx);
    let text = document();
    bench.open("w1", "a.md", None);
    bench.read(&text);
    bench.slot.update(bench.cx, |slot, cx| {
        slot.reading_of_view().unwrap().list.scroll_to(gpui::ListOffset { item_ix: 9, offset_in_item: ui_kit::screen_px(7.0) });
        cx.notify();
    });
    bench.frames();
    assert_eq!(bench.top_piece(), 9);
    // Another file, another workspace, and back. The second file is one the other workspace has not.
    bench.open("w1", "b.md", None);
    bench.read(&text);
    bench.slot.update(bench.cx, |slot, cx| {
        slot.reading_of_view().unwrap().list.scroll_to(gpui::ListOffset { item_ix: 5, offset_in_item: ui_kit::screen_px(0.0) });
        cx.notify();
    });
    bench.frames();
    bench.open("w2", "a.md", None);
    bench.read(&text);
    assert_eq!(bench.top_piece(), 0, "the same path in another workspace is another file");
    bench.open("w1", "a.md", None);
    bench.read(&text);
    let top = bench.slot.update(bench.cx, |slot, _| slot.reading_of_view().unwrap().list.logical_scroll_top());
    assert_eq!((top.item_ix, top.offset_in_item), (9, ui_kit::screen_px(7.0)));
    bench.open("w1", "b.md", None);
    bench.read(&text);
    assert_eq!(bench.top_piece(), 5, "kept while another workspace was shown");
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
    let (at, line, next) = bench.slot.update(bench.cx, |slot, _| {
        let reading = slot.reading_of_view().unwrap();
        let at = reading.list.logical_scroll_top().item_ix;
        (at, reading.chunks[at].line, reading.chunks[at + 1].line)
    });
    assert!(at > 0 && line <= 800 && next > 800, "{at}: {line}..{next}");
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
