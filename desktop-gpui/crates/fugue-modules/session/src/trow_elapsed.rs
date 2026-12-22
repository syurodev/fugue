//! A running compaction's elapsed time (FUG-551), drawn by a small view of its own. The view owns an
//! `ElapsedTicker` and observes only it, so the once-a-second tick repaints this label and nothing else. The state is
//! kept by `use_keyed_state`, which drops it (and its task) when the row is not drawn for a frame, so a row outside the
//! viewport does not tick (a row in the list's overdraw band is drawn and does; that is a few rows).

use gpui::prelude::*;
use gpui::{div, App, Context, ElementId, Entity, SharedString, Window};

use fugue_store::ElapsedTicker;
use ui_kit::px;
use ui_kit::{tabular_figures, Tokens, TEXT_SM};

struct ElapsedView {
    ticker: Entity<ElapsedTicker>,
}

impl ElapsedView {
    fn new(started_ms: i64, updated_ms: i64, cx: &mut Context<Self>) -> Self {
        let ticker = cx.new(|cx| ElapsedTicker::new(started_ms, updated_ms, cx));
        cx.observe(&ticker, |_, _, cx| cx.notify()).detach();
        Self { ticker }
    }
}

impl Render for ElapsedView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = self.ticker.read(cx).label().unwrap_or_default();
        div()
            .flex_shrink_0()
            .text_size(px(TEXT_SM))
            .font_features(tabular_figures())
            .text_color(Tokens::of(cx).fg_muted)
            .child(SharedString::from(label))
    }
}

/// The label of the compaction `item_id`, from the host's times (0 is unknown).
#[derive(IntoElement)]
pub struct ElapsedLabel {
    item_id: String,
    started_ms: i64,
    updated_ms: i64,
}

impl ElapsedLabel {
    /// `None` when the start is unknown: there is no timer then.
    pub fn new(item_id: &str, started_ms: i64, updated_ms: i64) -> Option<Self> {
        (started_ms > 0).then(|| Self { item_id: item_id.to_owned(), started_ms, updated_ms })
    }
}

impl RenderOnce for ElapsedLabel {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = ElementId::from(SharedString::from(format!("elapsed:{}", self.item_id)));
        let (started, updated) = (self.started_ms, self.updated_ms);
        let view = window.use_keyed_state(id, cx, move |_, cx| ElapsedView::new(started, updated, cx));
        let ticker = view.read(cx).ticker.clone();
        ticker.update(cx, |t, cx| t.set(started, updated, cx));
        view
    }
}
