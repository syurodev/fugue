//! "Jump to latest" over the rows of a subagent, in a real layout (FUG-646).

use fugue_store::{SubagentRowsPage, SubagentsStore, Transcript, TranscriptRowRecord};
use gpui::prelude::*;
use gpui::{TestAppContext, VisualTestContext};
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
            cx.new(|cx| SubagentsSlotView::new(store, transcript, cx.new(|_| fugue_store::ApprovalsStore::new(None)), |_, _| {}, cx)),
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
