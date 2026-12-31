//! What the transcripts draw of a running turn (FUG-711): no line under the rows, the host's words only where the first
//! row will come, and the row that takes their place standing where they stood.

use std::cell::Cell;
use std::rc::Rc;

use fugue_store::{
    ApprovalsStore, LiveTurn, SessionStore, SubagentRowsPage, SubagentWording, SubagentsStore, Transcript, TranscriptRowItem,
    TranscriptRowRecord, TranscriptRowSpec, TranscriptWorkGroup,
};
use gpui::prelude::*;
use gpui::{Bounds, Entity, Pixels, TestAppContext, VisualTestContext};
use gpui_component::Root;
use ui_kit::screen_px;

use crate::{SubagentCard, SubagentsSlotView, TranscriptView};

const SESSION: &str = "s1";

fn setup(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        // Rows stand still at once, so their places can be read.
        cx.set_reduce_motion(true);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        crate::install_composer(cx);
    });
}

fn draw(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.simulate_next_frame(cx);
        });
    }
    cx.run_until_parked();
}

fn place(selector: &'static str, cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    draw(cx);
    cx.debug_bounds(selector)
}

/// A row of the newest turn; a message is one nothing answers yet.
fn row(key: &str, kind: &str) -> TranscriptRowRecord {
    let unanswered = kind == "user";
    TranscriptRowRecord { key: key.into(), r#type: kind.into(), item_id: key.into(), current_turn: true, unanswered, ..Default::default() }
}

fn work(key: &str) -> TranscriptRowRecord {
    let group = TranscriptWorkGroup { running: true, header: "Running".into(), ..Default::default() };
    TranscriptRowRecord { group: Some(group), ..row(key, "work") }
}

/// The item of the sent message, without which the row draws nothing.
fn message() -> Vec<TranscriptRowItem> {
    let spec = TranscriptRowSpec::default();
    vec![TranscriptRowItem { item_id: "u".into(), revision: 1, sequence: 1, spec: Some(spec), message: None }]
}

#[gpui::test]
fn the_first_row_takes_the_place_of_the_words_and_nothing_jumps(cx: &mut TestAppContext) {
    setup(cx);
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let transcript = cx.new(|cx| Transcript::demo_host_rows("another", cx));
        let approvals = cx.new(|_| ApprovalsStore::new(None));
        shown = Some(transcript.clone());
        Root::new(cx.new(|cx| TranscriptView::new(transcript, approvals, cx)), window, cx)
    });
    cx.simulate_resize(gpui::size(screen_px(900.0), screen_px(700.0)));
    let transcript: Entity<Transcript> = shown.unwrap_or_else(|| panic!("not drawn or not built"));
    transcript.update(cx, |t, cx| {
        t.report_rows(SESSION, vec![row("u", "user")], message(), cx);
        t.set_turn(false, false, cx);
        t.set_live_turn(Some(LiveTurn { label: "Requesting\u{2026}".into(), tokens: String::new() }), cx);
    });
    let words = place("turn-words", cx).unwrap_or_else(|| panic!("no words for a turn with no row"));
    let sent = place("transcript-row:u", cx).unwrap_or_else(|| panic!("not drawn or not built"));

    transcript.update(cx, |t, cx| t.report_rows(SESSION, vec![row("u", "user"), work("w")], message(), cx));
    assert_eq!(place("turn-words", cx), None, "nothing stands under a row that runs");
    assert_eq!(place("transcript-row:u", cx).unwrap_or_else(|| panic!("not drawn or not built")).origin, sent.origin);
    let first = place("transcript-row:w", cx).unwrap_or_else(|| panic!("not drawn or not built"));
    assert_eq!((first.origin.y, first.size.height), (words.origin.y, words.size.height), "as tall as the row's line");
}

#[gpui::test]
fn a_thought_that_answers_first_takes_the_place_of_the_words(cx: &mut TestAppContext) {
    setup(cx);
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let transcript = cx.new(|cx| Transcript::demo_host_rows("another", cx));
        let approvals = cx.new(|_| ApprovalsStore::new(None));
        shown = Some(transcript.clone());
        Root::new(cx.new(|cx| TranscriptView::new(transcript, approvals, cx)), window, cx)
    });
    cx.simulate_resize(gpui::size(screen_px(900.0), screen_px(700.0)));
    let transcript: Entity<Transcript> = shown.unwrap_or_else(|| panic!("not drawn or not built"));
    let turn = LiveTurn { label: "Requesting\u{2026}".into(), tokens: "9 thinking tokens".into() };
    transcript.update(cx, |t, cx| {
        t.report_rows(SESSION, vec![row("u", "user")], message(), cx);
        t.set_turn(false, false, cx);
        t.set_live_turn(Some(turn), cx);
    });
    let words = place("turn-words", cx).unwrap_or_else(|| panic!("no words for a turn with no row"));
    transcript.update(cx, |t, cx| t.report_rows(SESSION, vec![row("u", "user"), row("w", "reasoning")], thought(), cx));
    let first = place("transcript-row:w", cx).unwrap_or_else(|| panic!("not drawn or not built"));
    assert_eq!((first.origin.y, first.size.height), (words.origin.y, words.size.height));
    assert!(place("thought-tokens", cx).is_some(), "the lead's thought has the host's count");
}

/// The message and a thought being written.
fn thought() -> Vec<TranscriptRowItem> {
    let spec = TranscriptRowSpec { label: "Thinking".into(), running: true, ..Default::default() };
    let mut items = message();
    items.push(TranscriptRowItem { item_id: "w".into(), revision: 1, sequence: 2, spec: Some(spec), message: None });
    items
}

#[gpui::test]
fn a_runs_thought_has_no_token_count_of_the_lead(cx: &mut TestAppContext) {
    setup(cx);
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let transcript = cx.new(|cx| Transcript::demo_host_rows(SESSION, cx));
        let store = cx.new(|cx| SubagentsStore::demo(SESSION.into(), cx));
        let approvals = cx.new(|_| ApprovalsStore::new(None));
        shown = Some((transcript.clone(), store.clone()));
        let view = |cx: &mut gpui::Context<SubagentsSlotView>| {
            SubagentsSlotView::new(store, transcript, approvals, |_, _| {}, std::sync::Arc::new(|_, _| {}), |_, _, _| {}, cx)
        };
        Root::new(cx.new(view), window, cx)
    });
    cx.simulate_resize(gpui::size(screen_px(700.0), screen_px(500.0)));
    let (transcript, store) = shown.unwrap_or_else(|| panic!("not drawn or not built"));
    let mut page = run_page(vec![row("w", "reasoning")]);
    page.items = thought();
    store.update(cx, |store, cx| store.seed_detail("demo-sub-1", page, cx));
    draw(cx);
    // The lead's own rows end in a thought, so the store holds a count for it.
    transcript.update(cx, |t, cx| {
        // Read anew: the view has asked for this session already, and nothing answers it.
        t.select(None, cx);
        t.report_rows(SESSION, vec![row("u", "user"), row("w", "reasoning")], thought(), cx);
        t.set_live_turn(Some(LiveTurn { label: String::new(), tokens: "9 thinking tokens".into() }), cx);
    });
    assert!(transcript.read_with(cx, |t, _| t.thinking_tokens()).is_some(), "the lead holds a count");
    assert!(place("transcript-row:w", cx).is_some(), "the run's thought is drawn");
    assert_eq!(place("thought-tokens", cx), None);
}

/// A run's first step stands under its prompt and model lines: a thought there takes the words' gap too.
#[gpui::test]
fn a_runs_first_thought_takes_the_place_of_its_words(cx: &mut TestAppContext) {
    setup(cx);
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let transcript = cx.new(|cx| Transcript::demo_host_rows(SESSION, cx));
        let store = cx.new(|cx| SubagentsStore::demo(SESSION.into(), cx));
        let approvals = cx.new(|_| ApprovalsStore::new(None));
        shown = Some(store.clone());
        let view = |cx: &mut gpui::Context<SubagentsSlotView>| {
            SubagentsSlotView::new(store, transcript, approvals, |_, _| {}, std::sync::Arc::new(|_, _| {}), |_, _, _| {}, cx)
        };
        Root::new(cx.new(view), window, cx)
    });
    cx.simulate_resize(gpui::size(screen_px(700.0), screen_px(500.0)));
    let store: Entity<SubagentsStore> = shown.unwrap_or_else(|| panic!("not drawn or not built"));
    let prompt = TranscriptRowRecord { text: "Look".into(), ..run_row("p", "prompt") };
    let empty = TranscriptRowRecord { active: true, ..run_row("e", "empty") };
    store.update(cx, |store, cx| store.seed_detail("demo-sub-1", run_page(vec![prompt.clone(), empty]), cx));
    let words = place("turn-words", cx).unwrap_or_else(|| panic!("no words for a run with no step"));
    let mut page = run_page(vec![prompt, run_row("w", "reasoning")]);
    page.items = thought();
    store.update(cx, |store, cx| store.seed_detail("demo-sub-1", page, cx));
    let first = place("transcript-row:w", cx).unwrap_or_else(|| panic!("not drawn or not built"));
    assert_eq!((first.origin.y, first.size.height), (words.origin.y, words.size.height));
}

/// A row of a run, which the host marks with nothing.
fn run_row(key: &str, kind: &str) -> TranscriptRowRecord {
    TranscriptRowRecord { key: key.into(), r#type: kind.into(), item_id: key.into(), ..Default::default() }
}

fn run_page(rows: Vec<TranscriptRowRecord>) -> SubagentRowsPage {
    let wording = SubagentWording { empty_running_title: "Subagent is running".into(), ..Default::default() };
    SubagentRowsPage { rows, items: Vec::new(), has_more: false, next_before_sequence: 0, wording }
}

#[gpui::test]
fn a_run_ends_in_no_dot_and_its_words_give_their_place_to_the_first_step(cx: &mut TestAppContext) {
    setup(cx);
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let transcript = cx.new(|cx| Transcript::demo_host_rows(SESSION, cx));
        let store = cx.new(|cx| SubagentsStore::demo(SESSION.into(), cx));
        let approvals = cx.new(|_| ApprovalsStore::new(None));
        shown = Some(store.clone());
        let view = |cx: &mut gpui::Context<SubagentsSlotView>| {
            SubagentsSlotView::new(store, transcript, approvals, |_, _| {}, std::sync::Arc::new(|_, _| {}), |_, _, _| {}, cx)
        };
        Root::new(cx.new(view), window, cx)
    });
    cx.simulate_resize(gpui::size(screen_px(700.0), screen_px(500.0)));
    let store: Entity<SubagentsStore> = shown.unwrap_or_else(|| panic!("not drawn or not built"));

    let empty = TranscriptRowRecord { active: true, ..row("e", "empty") };
    store.update(cx, |store, cx| store.seed_detail("demo-sub-1", run_page(vec![empty]), cx));
    let words = place("turn-words", cx).unwrap_or_else(|| panic!("no words for a run with no step"));

    let steps = vec![work("w"), row("live", "live")];
    store.update(cx, |store, cx| store.seed_detail("demo-sub-1", run_page(steps), cx));
    assert_eq!(place("turn-words", cx), None);
    let first = place("transcript-row:w", cx).unwrap_or_else(|| panic!("not drawn or not built"));
    assert_eq!((first.origin.y, first.size.height), (words.origin.y, words.size.height));
    assert_eq!(
        place("run-live-row", cx).unwrap_or_else(|| panic!("not drawn or not built")).size.height,
        screen_px(0.0),
        "nothing is drawn at the end of the run"
    );
}

/// A key pressed and let go: GPUI clicks on the release of Enter.
fn press(key: &'static str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(key);
    let keystroke = gpui::Keystroke::parse(key).unwrap_or_else(|_| panic!("not a key"));
    cx.update(|window, cx| {
        window.dispatch_event(gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }), cx);
    });
    draw(cx);
}

/// With no line under the transcript, the avatars at the composer are the way to the runs: by the keyboard too.
#[gpui::test]
fn the_avatars_open_the_list_of_runs_from_the_keyboard(cx: &mut TestAppContext) {
    setup(cx);
    let opened = Rc::new(Cell::new(0));
    let (count, mut shown) = (opened.clone(), None);
    let (_, cx) = cx.add_window_view(|window, cx| {
        let store = cx.new(|cx| SubagentsStore::demo(SESSION.into(), cx));
        let sessions = cx.new(|cx| SessionStore::demo(Vec::new(), "", cx));
        let open = move |_: Option<String>, _: bool, _: &mut gpui::App| count.set(count.get() + 1);
        let card = cx.new(|cx| SubagentCard::new(store, sessions, SESSION.into(), open, cx.focus_handle(), window, cx));
        shown = Some(card.clone());
        Root::new(card, window, cx)
    });
    cx.simulate_resize(gpui::size(screen_px(700.0), screen_px(500.0)));
    let card: Entity<SubagentCard> = shown.unwrap_or_else(|| panic!("not drawn or not built"));
    draw(cx);
    cx.update(|window, cx| window.focus_next(cx));
    draw(cx);
    press("enter", cx);
    assert!(cx.read(|cx| card.read(cx).shell.open), "Enter on the pill opens the card");
    // The card's title is its first stop: it opens the slot on the list.
    press("tab", cx);
    press("enter", cx);
    assert_eq!((opened.get(), cx.read(|cx| card.read(cx).shell.open)), (1, false));
}

/// The gap above a thought says whether it is the first answer to a message: a row of hooks between does not count.
#[gpui::test]
fn a_thought_under_hooks_takes_the_gap_of_a_first_answer(cx: &mut TestAppContext) {
    setup(cx);
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let transcript = cx.new(|cx| Transcript::demo_host_rows("another", cx));
        let approvals = cx.new(|_| ApprovalsStore::new(None));
        shown = Some(transcript.clone());
        Root::new(cx.new(|cx| TranscriptView::new(transcript, approvals, cx)), window, cx)
    });
    cx.simulate_resize(gpui::size(screen_px(900.0), screen_px(700.0)));
    let transcript: Entity<Transcript> = shown.unwrap_or_else(|| panic!("not drawn or not built"));
    let thought = |preamble: bool, cx: &mut VisualTestContext| {
        let hooks = TranscriptRowRecord { preamble, ..work("h") };
        let spec = TranscriptRowSpec { label: "Thinking".into(), ..Default::default() };
        let item = TranscriptRowItem { item_id: "r".into(), revision: 1, sequence: 9, spec: Some(spec), message: None };
        let items = message().into_iter().chain([item]).collect();
        transcript.update(cx, |t, cx| t.report_rows(SESSION, vec![row("u", "user"), hooks, row("r", "reasoning")], items, cx));
        place("transcript-row:r", cx).unwrap_or_else(|| panic!("not drawn or not built")).size.height
    };
    let first = thought(true, cx);
    let later = thought(false, cx);
    assert_ne!(first, later);
}
