//! The rows of a subagent in a real layout: "Jump to latest" (FUG-646) and a file pressed in them (FUG-496).

use std::sync::{Arc, Mutex};

use fugue_store::{
    SubagentRowsPage, SubagentsStore, Transcript, TranscriptFileRefAnnotation, TranscriptMessageText, TranscriptRowItem,
    TranscriptRowRecord, TranscriptRowSpec, TranscriptTextAnnotations,
};
use gpui::prelude::*;
use gpui::{point, Modifiers, TestAppContext, VisualTestContext};
use gpui_component::Root;
use ui_kit::screen_px;

use crate::SubagentsSlotView;

const SESSION: &str = "session";

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

/// Whether the button of a run's rows has the dot, for a reader at their start.
fn dot_of_a_run(id: &str, cx: &mut TestAppContext) -> bool {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let row = |ix: usize| TranscriptRowRecord {
        key: format!("prompt:{ix}"),
        r#type: "prompt".into(),
        text: "A line of the run.".into(),
        ..Default::default()
    };
    let page = SubagentRowsPage { rows: (0..20).map(row).collect(), ..Default::default() };
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let transcript = cx.new(|cx| Transcript::demo_host_rows(SESSION, cx));
        let store = cx.new(|cx| SubagentsStore::demo(SESSION.into(), cx));
        store.update(cx, |store, cx| store.seed_detail(id, page, cx));
        shown = Some(store.clone());
        Root::new(
            cx.new(|cx| {
                SubagentsSlotView::new(
                    store,
                    transcript,
                    cx.new(|_| fugue_store::ApprovalsStore::new(None)),
                    |_, _| {},
                    std::sync::Arc::new(|_, _| {}),
                    |_, _, _| {},
                    cx,
                )
            }),
            window,
            cx,
        )
    });
    cx.simulate_resize(gpui::size(screen_px(700.0), screen_px(400.0)));
    draw(cx);
    let scroller = shown.unwrap().read_with(cx, |store, _| store.scroller().clone());
    scroller.update(cx, |s, cx| assert!(s.scroll_to_item(0, cx)));
    draw(cx);
    assert!(scroller.read_with(cx, |s, _| s.is_scrolled_up()));
    cx.debug_bounds("running-below").is_some()
}

#[gpui::test]
fn the_button_over_a_subagents_rows_has_a_dot_while_it_runs(cx: &mut TestAppContext) {
    assert!(dot_of_a_run("demo-sub-1", cx), "the run goes on");
}

#[gpui::test]
fn the_button_over_a_finished_subagents_rows_has_no_dot(cx: &mut TestAppContext) {
    assert!(!dot_of_a_run("demo-sub-4", cx), "the run is over");
}

#[gpui::test]
fn a_file_named_in_a_drawn_message_of_a_run_is_opened_by_a_press(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let text = "`src/a.rs`";
    let named = TranscriptFileRefAnnotation {
        kind: "code".into(),
        start: 1,
        end: 9,
        text: "src/a.rs".into(),
        path: "src/a.rs".into(),
        ..Default::default()
    };
    let annotations = Some(TranscriptTextAnnotations { file_refs: vec![named], ..Default::default() });
    let page = SubagentRowsPage {
        rows: vec![TranscriptRowRecord { key: "m1".into(), item_id: "m1".into(), r#type: "assistant".into(), ..Default::default() }],
        items: vec![TranscriptRowItem {
            item_id: "m1".into(),
            sequence: 1,
            revision: 1,
            spec: Some(TranscriptRowSpec { annotations, ..Default::default() }),
            message: Some(TranscriptMessageText { text: text.into(), ..Default::default() }),
        }],
        ..Default::default()
    };
    let pressed: Arc<Mutex<Vec<String>>> = Arc::default();
    let heard = pressed.clone();
    let open: fugue_docview::OpenFile = Arc::new(move |file, _| heard.lock().unwrap().push(file.path));
    let (_, cx) = cx.add_window_view(|window, cx| {
        let transcript = cx.new(|cx| Transcript::demo_host_rows(SESSION, cx));
        let store = cx.new(|cx| SubagentsStore::demo(SESSION.into(), cx));
        store.update(cx, |store, cx| store.seed_detail("demo-sub-1", page, cx));
        Root::new(
            cx.new(|cx| {
                SubagentsSlotView::new(
                    store,
                    transcript,
                    cx.new(|_| fugue_store::ApprovalsStore::new(None)),
                    |_, _| {},
                    open,
                    |_, _, _| {},
                    cx,
                )
            }),
            window,
            cx,
        )
    });
    cx.simulate_resize(gpui::size(screen_px(700.0), screen_px(400.0)));
    draw(cx);
    let Some(row) = cx.debug_bounds("transcript-row:m1") else { panic!("the row is not drawn") };
    // The span is the first thing of the message: pressed along its first lines until it answers.
    let points = (1..12).flat_map(|y| (1..12).map(move |x| (x, y)));
    for (x, y) in points {
        if !pressed.lock().unwrap().is_empty() {
            break;
        }
        let at = row.origin + point(screen_px(x as f32 * 8.0), screen_px(y as f32 * 4.0));
        cx.simulate_click(at, Modifiers::default());
        cx.run_until_parked();
    }
    assert_eq!(*pressed.lock().unwrap(), ["src/a.rs"]);
}

/// One long message of a run, at its end after a press and then in its middle, as the slot narrows (a slot opened
/// beside it, a drag).
#[gpui::test]
fn a_narrower_slot_keeps_the_readers_place_in_a_runs_rows(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let text = "A sentence of a long answer that wraps again in a narrow view. ".repeat(120);
    let page = SubagentRowsPage {
        rows: vec![TranscriptRowRecord { key: "m1".into(), item_id: "m1".into(), r#type: "assistant".into(), ..Default::default() }],
        items: vec![TranscriptRowItem {
            item_id: "m1".into(),
            sequence: 1,
            revision: 1,
            spec: Some(TranscriptRowSpec::default()),
            message: Some(TranscriptMessageText { text, ..Default::default() }),
        }],
        ..Default::default()
    };
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let transcript = cx.new(|cx| Transcript::demo_host_rows(SESSION, cx));
        let store = cx.new(|cx| SubagentsStore::demo(SESSION.into(), cx));
        store.update(cx, |store, cx| store.seed_detail("demo-sub-1", page, cx));
        shown = Some(store.clone());
        Root::new(
            cx.new(|cx| {
                SubagentsSlotView::new(
                    store,
                    transcript,
                    cx.new(|_| fugue_store::ApprovalsStore::new(None)),
                    |_, _| {},
                    Arc::new(|_, _| {}),
                    |_, _, _| {},
                    cx,
                )
            }),
            window,
            cx,
        )
    });
    let narrow = |width: f32, cx: &mut VisualTestContext| {
        cx.simulate_resize(gpui::size(screen_px(width), screen_px(400.0)));
        draw(cx);
    };
    narrow(900.0, cx);
    let store = shown.unwrap();
    let scroller = store.read_with(cx, |store, _| store.scroller().clone());
    scroller.update(cx, |s, cx| s.scroll_to_end(cx));
    draw(cx);
    store.update(cx, |store, cx| store.hold_view(cx));
    draw(cx);
    narrow(500.0, cx);
    assert!(scroller.read_with(cx, |s, _| !s.is_scrolled_up()), "left the end");

    let middle = gpui::ListOffset { item_ix: 0, offset_in_item: screen_px(100.0) };
    narrow(900.0, cx);
    scroller.update(cx, |s, cx| assert!(s.scroll_to_offset(middle, cx)));
    draw(cx);
    narrow(500.0, cx);
    let top = scroller.read_with(cx, |s, _| s.logical_scroll_top().offset_in_item);
    // About twice as far down a row about twice as tall.
    assert!(top > screen_px(130.0) && top < screen_px(250.0), "not the same place: {top:?}");
    assert!(scroller.read_with(cx, |s, _| s.is_scrolled_up()), "the view went to the end");

    // A press high in a view at its end: the end would lose the line, so the line stays and the button shows.
    narrow(900.0, cx);
    scroller.update(cx, |s, cx| s.scroll_to_end(cx));
    draw(cx);
    assert!(cx.debug_bounds("running-below").is_none());
    let high = point(screen_px(20.0), screen_px(150.0));
    cx.simulate_click(high, Modifiers::none());
    draw(cx);
    narrow(500.0, cx);
    assert!(scroller.read_with(cx, |s, _| s.is_scrolled_up()), "the pressed line left the view");
    assert!(cx.debug_bounds("running-below").is_some(), "no button to the end");
}

/// The running row says what the run does: no strip over the rows says it again, so they do not move as tools start
/// and end. A step that waits for the user is still said, in the header.
#[gpui::test]
fn an_open_run_has_no_strip_over_its_rows_and_says_a_waiting_step_in_its_header(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let page = SubagentRowsPage {
        rows: vec![TranscriptRowRecord { key: "m1".into(), item_id: "m1".into(), r#type: "assistant".into(), ..Default::default() }],
        items: vec![TranscriptRowItem {
            item_id: "m1".into(),
            sequence: 1,
            revision: 1,
            spec: Some(TranscriptRowSpec::default()),
            message: Some(TranscriptMessageText { text: "A line of the run.".into(), ..Default::default() }),
        }],
        ..Default::default()
    };
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let transcript = cx.new(|cx| Transcript::demo_host_rows(SESSION, cx));
        let store = cx.new(|cx| SubagentsStore::demo(SESSION.into(), cx));
        store.update(cx, |store, cx| store.seed_detail("demo-sub-1", page, cx));
        shown = Some(store.clone());
        let approvals = cx.new(|_| fugue_store::ApprovalsStore::new(None));
        Root::new(
            cx.new(|cx| SubagentsSlotView::new(store, transcript, approvals, |_, _| {}, Arc::new(|_, _| {}), |_, _, _| {}, cx)),
            window,
            cx,
        )
    });
    cx.simulate_resize(gpui::size(screen_px(700.0), screen_px(400.0)));
    draw(cx);
    let store = shown.unwrap();
    let step = store.read_with(cx, |store, _| store.state().list().runs[0].now.clone().unwrap());
    assert!(!step.label.is_empty() && !step.warning, "a tool runs");
    let seen = |now: Option<fugue_store::SubagentNowBar>, cx: &mut VisualTestContext| {
        let mut list = store.read_with(cx, |store, _| store.state().list().clone());
        list.runs[0].now = now;
        store.update(cx, |store, cx| store.seed(SESSION, list, false, Default::default(), cx));
        draw(cx);
        assert!(cx.debug_bounds("subagent-now-bar").is_none(), "a strip stands over the rows");
        let row = cx.debug_bounds("transcript-row:m1").unwrap_or_else(|| panic!("the row is not drawn"));
        (row.origin.y, cx.debug_bounds("subagent-waiting").is_some())
    };
    let (top, waits) = seen(Some(step.clone()), cx);
    assert!(!waits);
    assert_eq!(seen(None, cx), (top, false), "the rows moved when the tool ended");
    let ask = fugue_store::SubagentNowBar { warning: true, label: "Waiting for approval".into(), ..step };
    assert_eq!(seen(Some(ask), cx), (top, true));
}
