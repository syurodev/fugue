//! The transcript view: draws a `Transcript` model (the host's rows, or the demo's items) by handing each visible row to the Kit
//! `MessageScroller`, which does the virtualisation, tail following and the jump-to-latest button.

use fugue_kit::{button, lucide, ButtonKind, ControlSize, Tokens, ICON_SM, RADIUS_MD, TEXT_BODY};
use fugue_store::{Transcript, TranscriptPhase};
use gpui::prelude::*;
use gpui::{div, px, Context, Div, Entity, IntoElement, Render, Window};
use gpui_component::h_flex;
use gpui_component::message_scroller::MessageScroller;
use gpui_kit_assets::IconName as Lucide;

use crate::row;
use crate::trow::{self, Ctx};

/// Room kept under the last row for the floating composer, so the newest row is never covered.
const COMPOSER_RESERVE: f32 = 116.0;

pub struct TranscriptView {
    transcript: Entity<Transcript>,
    /// The first row in view and the number of rows when the model was last told: it is told again only when either
    /// moved, so a view at rest asks for nothing and draws nothing.
    seen: Option<(usize, usize)>,
}

impl TranscriptView {
    pub fn new(transcript: Entity<Transcript>, cx: &mut Context<Self>) -> Self {
        cx.observe(&transcript, |_, _, cx| cx.notify()).detach();
        Self { transcript, seen: None }
    }
}

fn note(text: &'static str, cx: &gpui::App) -> Div {
    div().text_size(px(TEXT_BODY)).text_color(Tokens::of(cx).fg_muted).child(text)
}

fn centered(text: &'static str, cx: &gpui::App) -> impl IntoElement {
    div().size_full().flex().items_center().justify_center().child(note(text, cx))
}

fn locked_banner(cx: &gpui::App) -> impl IntoElement {
    let t = Tokens::of(cx);
    h_flex()
        .flex_shrink_0()
        .mx_4()
        .mt_3()
        .px_3()
        .py_2()
        .gap_2()
        .items_center()
        .rounded(px(RADIUS_MD))
        .bg(t.tone_warning.bg)
        .text_color(t.tone_warning.fg)
        .text_size(px(12.0))
        .child(lucide(Lucide::Lock, ICON_SM, cx))
        .child("Unlock the vault to read this session.")
}

/// The failed first read: the message and a way to ask again.
fn failed(transcript: Entity<Transcript>, text: &'static str, cx: &gpui::App) -> impl IntoElement {
    let retry = button("transcript-retry", "Retry", ButtonKind::Secondary, ControlSize::Compact)
        .on_click(move |_, _, cx| transcript.update(cx, |t, cx| t.retry(cx)));
    gpui::div().size_full().flex().flex_col().gap_3().items_center().justify_center().child(note(text, cx)).child(retry)
}

impl Render for TranscriptView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let canvas_bg = Tokens::of(cx).canvas_bg;
        let model = self.transcript.read(cx);
        let (message, locked, scroll_state) = (model.message(), model.locked(), model.scroller().clone());
        let retry = model.rows().is_some_and(|s| s.phase() == TranscriptPhase::Failed && s.rows().is_empty());
        // Where the reader is comes from the scroller, not from the rows it paints: a row painted near the top says
        // nothing about a view at rest.
        let key = (scroll_state.read(cx).logical_scroll_top().item_ix, model.rows().map_or(0, |s| s.rows().len()));
        if model.rows().is_some() && self.seen != Some(key) {
            self.seen = Some(key);
            let transcript = self.transcript.clone();
            cx.defer(move |cx| {
                transcript.update(cx, |t, _| t.viewport(key.0));
            });
        }
        let this = self.transcript.downgrade();
        let scroller = MessageScroller::new("transcript", scroll_state, move |ix, _, cx| {
            // A live session draws the host's rows; the synthetic demo draws its flat items.
            let live = this
                .read_with(cx, |t, cx| {
                    t.rows().map(|state| state.rows().get(ix).map(|row| trow::render(row, &Ctx { state, this: &this, ix }, cx)))
                })
                .ok()
                .flatten();
            if let Some(drawn) = live {
                return drawn.unwrap_or_else(|| gpui::div().into_any_element());
            }
            let Some((item, expanded)) =
                this.read_with(cx, |t, _| t.items().get(ix).map(|item| (item.clone(), t.is_expanded(item.id)))).ok().flatten()
            else {
                return gpui::div().into_any_element();
            };
            let on_toggle = {
                let (this, id) = (this.clone(), item.id);
                move |cx: &mut gpui::App| {
                    this.update(cx, |t, cx| t.toggle(id, cx)).ok();
                }
            };
            row::render(&item, expanded, on_toggle, cx)
        })
        .with_list_style(gpui::StyleRefinement::default().pb(px(COMPOSER_RESERVE)).px(px(20.0)))
        .with_row_style(gpui::StyleRefinement::default().pb(px(0.0)))
        .with_bottom_fade(canvas_bg);
        let body = match message {
            Some(text) if retry => failed(self.transcript.clone(), text, cx).into_any_element(),
            Some(text) => centered(text, cx).into_any_element(),
            None => scroller.into_any_element(),
        };
        gpui::div()
            .size_full()
            .flex()
            .flex_col()
            .when(locked, |el| el.child(locked_banner(cx)))
            .child(gpui::div().flex_1().min_h_0().child(body))
    }
}
