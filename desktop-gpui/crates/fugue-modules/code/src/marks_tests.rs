use fugue_store::{CodeState, CodeTab, FileBody, FileRead, SessionStore};
use gpui::prelude::*;
use gpui::{div, Context, Entity, Modifiers, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, Window};

use super::*;

/// A slot with one file open and an answer with a removed line taken in.
fn marked(cx: &mut TestAppContext) -> (Entity<CodeSlot>, CodeState) {
    let store = cx.new(|cx| SessionStore::demo(Vec::new(), "", cx));
    let slot = cx.new(|cx| CodeSlot::new("window", store.clone(), cx));
    let mut state = CodeState::default();
    state.open("w", CodeTab { path: "a.rs".into(), ..CodeTab::default() });
    slot.update(cx, |slot, cx| slot.sync(true, false, &state, cx));
    let read = FileRead {
        body: FileBody::Text { content: "one\n".into(), total_lines: 1, truncated: false },
        language: "rust".into(),
        size: 4,
        resolved_path: "a.rs".into(),
        root_name: String::new(),
        several_roots: false,
        root_relative_path: String::new(),
        stamp: "s".into(),
        may_open: false,
    };
    let update = slot.read_with(cx, |slot, _| slot.reads.answer_marked(read).unwrap());
    store.update(cx, |_, cx| cx.emit(update));
    cx.run_until_parked();
    slot.update(cx, |slot, cx| {
        assert!(slot.follow_marks());
        slot.toggle_old(1, cx);
        assert!(slot.follow_marks());
    });
    (slot, state)
}

#[gpui::test]
fn old_text_is_not_held_behind_the_vault_gate(cx: &mut TestAppContext) {
    cx.update(gpui_component::init);
    let (slot, state) = marked(cx);
    slot.update(cx, |slot, cx| {
        slot.sync(true, true, &state, cx);
        assert!(slot.marks.of.is_none() && slot.marks.unfolding.is_empty());
    });
}

#[gpui::test]
fn a_closed_window_holds_no_old_text(cx: &mut TestAppContext) {
    cx.update(gpui_component::init);
    let (slot, _) = marked(cx);
    slot.update(cx, |slot, cx| {
        slot.close(cx);
        assert!(slot.marks.of.is_none() && slot.marks.unfolding.is_empty());
    });
}

/// A view of about fifty rows: more than twice what a stepped-to line may lie below its top at the
/// end of a file.
struct Tall(Entity<CodeSlot>);

impl Render for Tall {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(ui_kit::screen_px(600.0)).h(ui_kit::screen_px(1000.0)).child(self.0.clone())
    }
}

fn frames(cx: &mut VisualTestContext) {
    for _ in 0..8 {
        cx.executor().advance_clock(std::time::Duration::from_millis(200));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|window, cx| window.simulate_next_frame(cx));
    }
    cx.run_until_parked();
}

fn step(slot: &Entity<CodeSlot>, step: Step, cx: &mut VisualTestContext) -> u32 {
    // As on a real window: the frame asked for by the press runs before the screen is drawn again.
    cx.update(|window, cx| {
        slot.update(cx, |slot, cx| slot.step_change(step, window, cx));
        window.simulate_next_frame(cx);
    });
    frames(cx);
    slot.read_with(cx, |slot, _| slot.marks.stepped.map_or(0, |stepped| stepped.line))
}

/// Reads a document before answering: the test scheduler takes no wake from a thread of its own.
fn at_once(content: std::sync::Arc<str>) -> fugue_docview::Answered<fugue_docview::Read> {
    let reading = fugue_docview::read_pieces(content);
    let cut = loop {
        match reading.taken() {
            Some(cut) => break cut.unwrap_or(Err(fugue_docview::Refusal::Slow)),
            None => std::thread::yield_now(),
        }
    };
    let (sender, answered) = fugue_docview::answer();
    sender.send(cut);
    answered
}

/// A file of four hundred lines shown in a tall view, with no marks yet.
struct Open<'a> {
    slot: Entity<CodeSlot>,
    store: Entity<SessionStore>,
    path: &'static str,
    cx: &'a mut VisualTestContext,
}

fn shown<'a>(path: &'static str, cx: &'a mut TestAppContext) -> Open<'a> {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let store = cx.new(|cx| SessionStore::demo(Vec::new(), "", cx));
    let slot = cx.new(|cx| CodeSlot::new("window", store.clone(), cx));
    let held = slot.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let host = cx.new(|_| Tall(held));
        gpui_component::Root::new(host, window, cx)
    });
    let mut state = CodeState::default();
    state.open("w", CodeTab { path: path.into(), ..CodeTab::default() });
    slot.update(cx, |slot, cx| {
        slot.read_pieces = at_once;
        slot.sync(true, false, &state, cx);
    });
    Open { slot, store, path, cx }
}

impl Open<'_> {
    /// Four hundred lines; a document has a paragraph on every second one.
    fn read(&self, stamp: &str, last: &str) -> FileRead {
        let markdown = self.path.ends_with(".md");
        let line = |n| if markdown && n % 2 == 0 { "\n".to_string() } else { format!("line {n}\n") };
        let content: String = (1..400).map(line).chain([format!("{last}\n")]).collect();
        FileRead {
            size: content.len() as u64,
            body: FileBody::Text { total_lines: 400, content: content.into(), truncated: false },
            language: if markdown { "markdown".into() } else { "rust".into() },
            resolved_path: self.path.into(),
            root_name: String::new(),
            several_roots: false,
            root_relative_path: String::new(),
            stamp: stamp.into(),
            may_open: false,
        }
    }

    /// Marks of one removed line at the top.
    fn removed(&mut self) {
        let read = self.read("s1", "end");
        let update = self.slot.read_with(self.cx, |slot, _| slot.reads.answer_marked(read).unwrap());
        self.answer(update);
    }

    fn added(&mut self, stamp: &str, last: &str, lines: &[u32]) {
        let read = self.read(stamp, last);
        let update = self.slot.read_with(self.cx, |slot, _| slot.reads.answer_added(read, lines).unwrap());
        self.answer(update);
    }

    fn answer(&mut self, update: fugue_store::CodeUpdate) {
        self.store.update(self.cx, |_, cx| cx.emit(update));
        frames(self.cx);
    }

    /// Scrolls down by `by`, or up when it is less than nothing.
    fn wheel(&mut self, by: f32) {
        let position = gpui::point(ui_kit::screen_px(300.0), ui_kit::screen_px(500.0));
        let delta = ScrollDelta::Pixels(gpui::point(ui_kit::screen_px(0.0), ui_kit::screen_px(-by)));
        self.cx.simulate_event(ScrollEvent { position, delta, ..ScrollEvent::default() });
        frames(self.cx);
    }

    fn first_line(&mut self) -> u32 {
        self.slot.read_with(self.cx, |slot, cx| slot.editor.as_ref().and_then(|shown| shown.text.first_line(cx)).unwrap())
    }

    fn press_red_line(&mut self) {
        let Some(line) = self.cx.debug_bounds("deleted-line") else { panic!("no red line") };
        self.cx.simulate_click(line.center(), Modifiers::default());
        frames(self.cx);
    }
}

#[gpui::test]
fn the_red_line_is_drawn_and_a_press_opens_the_removed_lines(cx: &mut TestAppContext) {
    // The code view, then the reading view.
    for path in ["a.rs", "a.md"] {
        let mut open = shown(path, cx);
        open.removed();
        assert!(open.cx.debug_bounds("old-block").is_none(), "{path}");
        open.press_red_line();
        assert!(open.cx.debug_bounds("old-block").is_some(), "{path}");
    }
}

#[gpui::test]
fn what_is_looked_at_stays_while_a_block_above_it_opens_and_goes(cx: &mut TestAppContext) {
    let mut open = shown("a.rs", cx);
    open.removed();
    open.wheel(2000.0);
    let line = open.first_line();
    assert!(line > 50, "{line}");
    open.slot.update(open.cx, |slot, cx| slot.toggle_old(1, cx));
    frames(open.cx);
    assert_eq!(open.first_line(), line, "opened above");
    // A new turn: the block above is no longer a change.
    open.added("s2", "end", &[399]);
    assert_eq!(open.first_line(), line, "gone from above");
}

#[gpui::test]
fn a_change_of_marks_alone_keeps_the_selection(cx: &mut TestAppContext) {
    let mut open = shown("a.rs", cx);
    open.added("s1", "end", &[10]);
    let slot = open.slot.clone();
    open.cx.update(|window, cx| {
        let shown = slot.read(cx).editor.as_ref().map(|shown| shown.text.focus_handle(cx)).unwrap();
        window.focus(&shown, cx);
        slot.update(cx, |slot, cx| slot.editor.as_ref().unwrap().text.select_all(window, cx));
    });
    frames(open.cx);
    open.added("s2", "end", &[11]);
    open.cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-c" });
    let copied = open.cx.update(|_, cx| ui_kit::clipboard_text(cx)).unwrap_or_default();
    assert!(copied.starts_with("line 1\n") && copied.ends_with("end\n"), "{}", copied.len());
}

#[gpui::test]
fn nothing_is_drawn_over_the_find_bar(cx: &mut TestAppContext) {
    let mut open = shown("a.rs", cx);
    open.removed();
    let slot = open.slot.clone();
    open.cx.update(|window, cx| {
        let shown = slot.read(cx).editor.as_ref().map(|shown| shown.text.focus_handle(cx)).unwrap();
        window.focus(&shown, cx);
    });
    let top = |cx: &mut VisualTestContext| cx.debug_bounds("deleted-line").map(|line| line.top());
    let before = top(open.cx);
    open.cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-f" } else { "ctrl-f" });
    frames(open.cx);
    assert!(top(open.cx) > before && before.is_some(), "the bar stands above the text: {before:?} {:?}", top(open.cx));
    // The line it stands above has just left the text area, under the bar.
    open.wheel(8.0);
    assert!(open.cx.debug_bounds("deleted-line").is_none());
}

#[gpui::test]
fn marks_of_a_new_text_are_not_drawn_on_the_old_pieces(cx: &mut TestAppContext) {
    let mut open = shown("a.md", cx);
    open.added("s1", "end", &[10]);
    open.slot.update(open.cx, |slot, _| {
        slot.read_pieces = |_| {
            let (answer, waits) = fugue_docview::answer();
            std::mem::forget(answer);
            waits
        }
    });
    let read = open.read("s2", "another end");
    let update = open.slot.read_with(open.cx, |slot, _| slot.reads.answer_marked(read).unwrap());
    open.answer(update);
    assert!(open.cx.debug_bounds("deleted-line").is_none());
}

#[gpui::test]
fn every_change_is_reached_in_a_tall_view_and_a_scroll_by_hand_is_followed(cx: &mut TestAppContext) {
    let changes = [10, 385, 392, 399];
    // The code view, then the reading view.
    for path in ["a.rs", "a.md"] {
        let mut open = shown(path, cx);
        open.added("s", "end", &changes);
        let (slot, cx) = (open.slot.clone(), &mut *open.cx);

        let next: Vec<u32> = (0..6).map(|_| step(&slot, Step::Next, cx)).collect();
        assert_eq!(next, [10, 385, 392, 399, 10, 385], "{path}");
        let back: Vec<u32> = (0..5).map(|_| step(&slot, Step::Previous, cx)).collect();
        assert_eq!(back, [10, 399, 392, 385, 10], "{path}");

        // To the end by steps, then up to the top by hand: the next change is the first in view.
        assert_eq!([step(&slot, Step::Previous, cx), step(&slot, Step::Previous, cx)], [399, 392], "{path}");
        open.wheel(-100_000.0);
        assert_eq!(step(&slot, Step::Next, open.cx), 10, "{path}");
    }
}

#[gpui::test]
fn every_press_goes_one_change_on_with_and_without_motion(cx: &mut TestAppContext) {
    for (path, reduced) in [("a.rs", false), ("a.rs", true), ("a.md", false), ("a.md", true)] {
        let mut open = shown(path, cx);
        open.cx.update(|_, cx| cx.set_reduce_motion(reduced));
        open.added("s1", "end", &[11, 101, 201, 301]);
        let mut press = |to| step(&open.slot, to, open.cx);
        let down: Vec<u32> = (0..5).map(|_| press(Step::Next)).collect();
        assert_eq!(down, [11, 101, 201, 301, 11], "{path}, reduced: {reduced}");
        let up: Vec<u32> = (0..4).map(|_| press(Step::Previous)).collect();
        assert_eq!(up, [301, 201, 101, 11], "{path}, reduced: {reduced}");
    }
}

#[path = "marks_move_tests.rs"]
mod moves;

#[path = "marks_press_tests.rs"]
mod presses;

#[path = "marks_read_tests.rs"]
mod reads;
