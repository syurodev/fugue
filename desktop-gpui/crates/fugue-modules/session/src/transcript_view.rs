//! The transcript view: draws a `Transcript` model (the host's rows, or the demo's items) by handing each visible row to the Kit
//! `MessageScroller`, which does the virtualisation, tail following and the jump-to-latest button.

use fugue_store::{ApprovalsStore, Transcript, TranscriptPhase};
use gpui::SharedString;
use std::cell::Cell;
use std::rc::Rc;
use ui_kit::{
    button, copy_exactly, lucide, scroll_y, waiting, ButtonKind, ControlSize, Tokens, COLUMN, GUTTER, ICON_SM, RADIUS_MD, TEXT_BODY,
    TEXT_SM,
};

use gpui::prelude::*;
use gpui::{div, Context, Div, Entity, IntoElement, Render, Window};
use gpui_component::h_flex;
use gpui_component::message_scroller::MessageScroller;
use gpui_kit_assets::IconName as Lucide;

use crate::approval_card;
use crate::row;
use crate::trow::{self, Ctx};
use ui_kit::{px, screen_px};

/// Room kept under the last row, between it and the composer that stands below the transcript.
const LIST_BOTTOM_PAD: f32 = 12.0;

/// The most of the pane's height the pending approvals may take before they scroll, and the least they are given.
const CARDS_MAX_SHARE: f32 = 0.7;
const REGION_MIN_H: f32 = 200.0;

/// The height of what surrounds the transcript (title bar, pane header, composer), for the first frame only.
const CHROME_ESTIMATE: f32 = 260.0;

/// The space above the cards, inside the approvals region.
const CARDS_TOP_PAD: f32 = 12.0;

/// The least a card may be capped to, so a tiny pane never asks for a negative or empty box.
const CARD_MIN_H: f32 = 160.0;

/// What the transcript asks of the frame.
pub enum TranscriptEvent {
    /// A question's "Answer in Inbox" link: open the Inbox on this request.
    OpenInbox(String),
    /// The background line (`None`: the list) or a resumed SendMessage row (the run): open the subagents slot (FUG-592).
    OpenSubagents(Option<String>),
}

impl gpui::EventEmitter<TranscriptEvent> for TranscriptView {}

pub struct TranscriptView {
    transcript: Entity<Transcript>,
    /// The pending approvals of the open session are drawn after its last row (FUG-416).
    approvals: Entity<ApprovalsStore>,
    /// The first row in view and the number of rows when the model was last told: it is told again only when either
    /// moved, so a view at rest asks for nothing and draws nothing.
    seen: Option<(usize, usize)>,
    /// The height of the pane the transcript fills, as laid out (FUG-420): the approvals are capped to a share of it.
    pane_h: Rc<Cell<f32>>,
}

impl TranscriptView {
    pub fn new(transcript: Entity<Transcript>, approvals: Entity<ApprovalsStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&transcript, |_, _, cx| cx.notify()).detach();
        cx.observe(&approvals, |_, _, cx| cx.notify()).detach();
        Self { transcript, approvals, seen: None, pane_h: Rc::new(Cell::new(0.0)) }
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

/// The cards of the open session, after its last row: a card for a confirm request, a read-only row for a question. They sit
/// in their own region under the list, so they stay in view while the history above is scrolled. Cards that can be answered
/// come first, so the first one's action row is in view when the region opens; a line counts what lies below.
fn approvals_tail(
    session: Option<&str>,
    store: &Entity<ApprovalsStore>,
    view: &gpui::WeakEntity<TranscriptView>,
    pane_h: f32,
    cx: &gpui::App,
) -> Option<gpui::AnyElement> {
    let mut entries: Vec<_> = store.read(cx).state().for_session(session?).collect();
    if entries.is_empty() {
        return None;
    }
    entries.sort_by_key(|e| e.request.is_read_only());
    // The floor never exceeds the pane itself.
    // `pane_h` was measured: it is screen pixels already, so only the design sizes around it are scaled.
    let max_h = screen_px((pane_h * CARDS_MAX_SHARE).max(f32::from(px(REGION_MIN_H)).min(pane_h)));
    // A card is never taller than the region, so its action row is in view from the top; the region scrolls between cards.
    let card_max = (max_h - px(CARDS_TOP_PAD)).max(px(CARD_MIN_H).min(max_h));
    // Keyed by the first request: once it is answered the region starts again at the top, on the next card.
    let region_id = format!("approvals-tail-{}", entries[0].request.request_id);
    let below = entries.len() - 1;
    let cards = entries.into_iter().map(|e| {
        if !e.request.is_read_only() {
            return approval_card::card(e, store, Some(card_max), cx);
        }
        let (view, id) = (view.clone(), e.request.request_id.clone());
        let open: approval_card::OpenInbox = Box::new(move |_, _, cx| {
            view.update(cx, |_, cx| cx.emit(TranscriptEvent::OpenInbox(id.clone()))).ok();
        });
        approval_card::read_only(e, Some(open), cx)
    });
    let column = gpui::div().w_full().max_w(px(COLUMN)).flex().flex_col().gap_3().children(cards);
    let region = scroll_y(region_id, max_h).flex_shrink_0().px(px(GUTTER)).pt(px(CARDS_TOP_PAD)).flex().justify_center().child(column);
    let count = (below > 0).then(|| {
        let text = if below == 1 { "1 other request waiting".to_owned() } else { format!("{below} other requests waiting") };
        gpui::div()
            .px(px(GUTTER))
            .pt_1()
            .flex()
            .justify_center()
            .text_size(px(TEXT_SM))
            .text_color(Tokens::of(cx).fg_muted)
            .child(gpui::div().w_full().max_w(px(COLUMN)).child(text))
    });
    Some(gpui::div().flex_shrink_0().pb_2().child(region).children(count).into_any_element())
}

impl Render for TranscriptView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let canvas_bg = Tokens::of(cx).canvas_bg;
        let model = self.transcript.read(cx);
        let (message, locked, scroll_state) = (model.message(), model.locked(), model.scroller().clone());
        let session = model.open_session().map(str::to_owned);
        let live_turn = model.live_placement().line;
        let retry = model.rows().is_some_and(|s| s.phase() == TranscriptPhase::Failed && s.rows().is_empty());
        let loading = model.rows().is_some_and(|s| s.phase() == TranscriptPhase::Loading && s.rows().is_empty());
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
        let view = cx.entity().downgrade();
        // Until the first layout has been measured, the window less the chrome around the transcript stands in for it.
        let measured = self.pane_h.get();
        let pane_h = if measured > 0.0 { measured } else { f32::from(window.viewport_size().height - px(CHROME_ESTIMATE)).max(0.0) };
        let live_line = live_turn.map(|turn| crate::trow_live::line(&turn, cx));
        let background = self.transcript.read(cx).background_line().map(str::to_owned);
        let list_view = view.clone();
        let background = background.map(|label| {
            let view = list_view.clone();
            let open = move |cx: &mut gpui::App| {
                view.update(cx, |_, cx| cx.emit(TranscriptEvent::OpenSubagents(None))).ok();
            };
            crate::trow_live::background(&label, open, cx)
        });
        let tail = approvals_tail(session.as_deref(), &self.approvals, &view, pane_h, cx);
        let reserve = LIST_BOTTOM_PAD;
        let this = self.transcript.downgrade();
        let inbox_view = view.clone();
        let open_inbox: trow::OpenInboxFn = Rc::new(move |id, cx| {
            inbox_view.update(cx, |_, cx| cx.emit(TranscriptEvent::OpenInbox(id))).ok();
        });
        let run_view = view.clone();
        let open_run: trow::OpenRunFn = Rc::new(move |id, cx| {
            run_view.update(cx, |_, cx| cx.emit(TranscriptEvent::OpenSubagents(Some(id)))).ok();
        });
        let scroller = MessageScroller::new("transcript", scroll_state, move |ix, _, cx| {
            // A live session draws the host's rows; the synthetic demo draws its flat items.
            let live = this
                .read_with(cx, |t, cx| {
                    t.rows().map(|state| {
                        state.rows().get(ix).map(|row| {
                            trow::render(
                                row,
                                &Ctx {
                                    state,
                                    this: &this,
                                    ix,
                                    model: t,
                                    open_inbox: Rc::clone(&open_inbox),
                                    open_run: Some(Rc::clone(&open_run)),
                                    toggle_override: None,
                                },
                                cx,
                            )
                        })
                    })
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
            row::render(&item, expanded, &this, on_toggle, cx)
        })
        .with_list_style(gpui::StyleRefinement::default().pb(px(reserve)).px(px(GUTTER)))
        .with_row_style(gpui::StyleRefinement::default().pb(px(0.0)))
        .with_bottom_fade(canvas_bg);
        let body = match message {
            // Keyed by session, so each one waits its own short while before the placeholder shows.
            Some(_) if loading => {
                let id = SharedString::from(format!("transcript-wait:{}", session.as_deref().unwrap_or_default()));
                waiting(id, "Loading the transcript\u{2026}", cx).into_any_element()
            }
            Some(text) if retry => failed(self.transcript.clone(), text, cx).into_any_element(),
            Some(text) => centered(text, cx).into_any_element(),
            None => scroller.into_any_element(),
        };
        let (pane_h, weak) = (self.pane_h.clone(), view.clone());
        let measure = gpui::canvas(
            move |bounds, _, cx| {
                let h = f32::from(bounds.size.height);
                if (pane_h.get() - h).abs() > 0.5 {
                    pane_h.set(h);
                    weak.update(cx, |_, cx| cx.notify()).ok();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        copy_exactly(gpui::div())
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .when(locked, |el| el.child(locked_banner(cx)))
            .child(gpui::div().flex_1().min_h_0().child(body))
            .children(live_line)
            .children(background)
            .children(tail)
            .child(measure)
    }
}
