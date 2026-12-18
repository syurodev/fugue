//! The transcript view: draws a `Transcript` model (the host's rows, or the demo's items) by handing each visible row to the Kit
//! `MessageScroller`, which does the virtualisation, tail following and the jump-to-latest button.

use fugue_kit::{lucide, Tokens, ICON_SM, RADIUS_MD};
use fugue_store::{Transcript, NEAR_TOP_ROWS};
use gpui::prelude::*;
use gpui::{div, px, Context, Entity, IntoElement, Render, Window};
use gpui_component::h_flex;
use gpui_component::message_scroller::MessageScroller;
use gpui_kit_assets::IconName as Lucide;

use crate::row;
use crate::trow::{self, Ctx};

/// Room kept under the last row for the floating composer, so the newest row is never covered.
const COMPOSER_RESERVE: f32 = 116.0;

pub struct TranscriptView {
    transcript: Entity<Transcript>,
}

impl TranscriptView {
    pub fn new(transcript: Entity<Transcript>, cx: &mut Context<Self>) -> Self {
        cx.observe(&transcript, |_, _, cx| cx.notify()).detach();
        Self { transcript }
    }
}

fn centered(text: &'static str, cx: &gpui::App) -> impl IntoElement {
    div().size_full().flex().items_center().justify_center().text_size(px(13.0)).text_color(Tokens::of(cx).fg_muted).child(text)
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
        .child("The vault is locked. Unlock in the Electron app to read this transcript.")
}

impl Render for TranscriptView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let canvas_bg = Tokens::of(cx).canvas_bg;
        let model = self.transcript.read(cx);
        let (message, locked, scroll_state) = (model.message(), model.locked(), model.scroller().clone());
        let this = self.transcript.downgrade();
        let scroller = MessageScroller::new("transcript", scroll_state, move |ix, _, cx| {
            if ix < NEAR_TOP_ROWS {
                // Painting a row near the top means the reader is close to the oldest loaded row.
                let this = this.clone();
                cx.defer(move |cx| {
                    this.update(cx, |t, cx| t.request_older(cx)).ok();
                });
            }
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
