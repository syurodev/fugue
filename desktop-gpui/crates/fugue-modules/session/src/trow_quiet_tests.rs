//! A quiet row whose detail the host opens by itself, as a hook that failed is.

use fugue_store::{
    RowDetail, SubagentRowsPage, SubagentsStore, Transcript, TranscriptHookRow, TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec,
};
use gpui::prelude::*;
use gpui::{div, Context, Entity, TestAppContext, Window};
use ui_kit::px;

use crate::trow::Ctx;

struct One {
    transcript: Entity<Transcript>,
    store: Entity<SubagentsStore>,
}

impl Render for One {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (session, run) = (self.transcript.downgrade(), self.store.downgrade());
        let state = self.store.read(cx).state().detail_rows();
        let ctx = Ctx {
            state,
            this: &session,
            ix: 0,
            model: self.transcript.read(cx),
            open_inbox: std::rc::Rc::new(|_, _| {}),
            open_run: None,
            open_file: std::sync::Arc::new(|_, _| {}),
            run: Some(&run),
            hold: std::sync::Arc::new(|_| {}),
            shimmer: &Default::default(),
            still: false,
        };
        let row = state.rows().first().and_then(|row| super::other(row, &ctx, cx));
        div().w(px(600.0)).children(row)
    }
}

/// Whether a hook's row draws its detail before anyone pressed it.
fn detail_drawn(failed: bool, cx: &mut TestAppContext) -> bool {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let transcript = cx.new(|cx| Transcript::demo_host_rows("s1", cx));
    let store = cx.new(|cx| SubagentsStore::demo("s1".into(), cx));
    let hook = TranscriptHookRow { title: "Hook".into(), output: "it failed".into(), ..Default::default() };
    let spec = TranscriptRowSpec { opens: true, result_danger: failed, detail: Some(RowDetail::Hook(hook)), ..Default::default() };
    let page = SubagentRowsPage {
        rows: vec![TranscriptRowRecord { key: "h1".into(), item_id: "h1".into(), r#type: "other".into(), ..Default::default() }],
        items: vec![TranscriptRowItem { item_id: "h1".into(), sequence: 1, revision: 1, spec: Some(spec), message: None }],
        ..Default::default()
    };
    store.update(cx, |store, cx| store.seed_detail("demo-sub-1", page, cx));
    let (_, cx) = cx.add_window_view(|_, _| One { transcript, store });
    cx.run_until_parked();
    cx.debug_bounds("unfold-under:tool:h1").is_some_and(|bounds| f32::from(bounds.size.height) > 0.0)
}

#[gpui::test]
fn a_failed_hook_is_open_without_a_press(cx: &mut TestAppContext) {
    assert!(detail_drawn(true, cx));
}

#[gpui::test]
fn a_hook_that_did_not_fail_is_closed(cx: &mut TestAppContext) {
    assert!(!detail_drawn(false, cx));
}
