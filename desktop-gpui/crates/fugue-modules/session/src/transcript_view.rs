//! The transcript view: draws a `Transcript` model (the host's rows, or the demo's items) by handing each visible row to the Kit
//! `MessageScroller`, which does the virtualisation, tail following and the jump-to-latest button.

use fugue_store::{AppMove, ApprovalsStore, Lit, Shimmer, Transcript, TranscriptPhase};
use gpui::SharedString;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use ui_kit::{
    button, copy_exactly, lucide, next_step, waiting, while_selecting, ButtonKind, ControlSize, SweepClock, Tokens, GUTTER, ICON_SM,
    RADIUS_MD, TEXT_BODY,
};

use gpui::prelude::*;
use gpui::{div, ClickEvent, Context, Div, Entity, IntoElement, Render, Window};
use gpui_component::h_flex;
use gpui_component::message_scroller::MessageScroller;
use gpui_kit_assets::IconName as Lucide;

use crate::approval_tail::ApprovalTail;
use crate::keep_place::KeepPlace;
use crate::row;
use crate::sent_room::{self, Roomier as _};
use crate::to_end::{Goal, Step, ToEnd};
use crate::trow::{self, Ctx};
use ui_kit::px;

/// Room kept under the last row, between it and the composer that stands below the transcript.
const LIST_BOTTOM_PAD: f32 = 12.0;

/// The height of what surrounds the transcript (title bar, pane header, composer), for the first frame only.
const CHROME_ESTIMATE: f32 = 260.0;

/// What the transcript asks of the frame.
pub enum TranscriptEvent {
    /// A question's "Answer in Inbox" link: open the Inbox on this request.
    OpenInbox(String),
    /// A resumed SendMessage row or a subagent report, with the run: open the subagents slot (FUG-592).
    OpenSubagents(String),
    /// A file named in the transcript was pressed: show it in the Code slot (FUG-496).
    OpenFile(fugue_docview::FileTarget),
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
    /// The approval cards as drawn, the departing ones included.
    tail: ApprovalTail,
    keep: KeepPlace,
    /// The way back to the end, while it is slid.
    to_end: ToEnd,
    /// When the place that shimmers sweeps (FUG-706).
    sweep: SweepClock<Shimmer>,
}

impl TranscriptView {
    pub fn new(transcript: Entity<Transcript>, approvals: Entity<ApprovalsStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&transcript, |_, _, cx| cx.notify()).detach();
        cx.observe(&approvals, |this, approvals, cx| {
            if let Some((gone, after)) = this.tail.follow(approvals.read(cx)) {
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(after).await;
                    this.update(cx, |this, cx| {
                        this.tail.expire(&gone, this.approvals.read(cx).state());
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
            cx.notify();
        })
        .detach();
        transcript.update(cx, |t, _| t.can_slide());
        let mut tail = ApprovalTail::default();
        tail.follow(approvals.read(cx));
        Self {
            transcript,
            approvals,
            seen: None,
            pane_h: Rc::new(Cell::new(0.0)),
            tail,
            keep: KeepPlace::default(),
            to_end: ToEnd::default(),
            sweep: SweepClock::default(),
        }
    }

    /// Tells the model the first row in view, when it or the number of rows changed. Called once the list is laid out:
    /// the layout itself moves the view (a row asks to be scrolled to, the pane grows), and no draw follows that.
    fn tell_viewport(&mut self, cx: &mut Context<Self>) {
        // Where the reader is comes from the scroller, not from the rows it paints: a row painted near the top says
        // nothing about a view at rest.
        let model = self.transcript.read(cx);
        let Some(rows) = model.rows() else { return };
        let key = (model.scroller().read(cx).logical_scroll_top().item_ix, rows.rows().len());
        if self.seen != Some(key) {
            self.seen = Some(key);
            let transcript = self.transcript.clone();
            cx.defer(move |cx| {
                transcript.update(cx, |t, cx| t.viewport(key.0, cx));
            });
        }
    }
}

impl TranscriptView {
    /// Starts a slide when one was asked for, to the end or to a message just sent, and takes the next step of it.
    fn slide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let asked = self.transcript.update(cx, |t, _| t.take_slide_asked());
        if ui_kit::motion_off(window, cx) {
            // What was asked for, or was on its way, is there at once.
            if self.to_end.stop() || asked {
                self.transcript.update(cx, |t, cx| match t.sliding_to() {
                    Some(_) => t.slide_over(true, cx),
                    None => t.app_moves(AppMove::End, cx),
                });
            }
            return;
        }
        if asked {
            self.to_end.start(now);
        }
        let model = self.transcript.read(cx);
        let (scroller, message) = (model.scroller().clone(), model.sliding_to());
        let goal = match message {
            Some(ix) => Goal::Row { ix, above: sent_room::margins(LIST_BOTTOM_PAD).above },
            None => Goal::End { under: LIST_BOTTOM_PAD },
        };
        let transcript = self.transcript.clone();
        let key_at = move |ix: usize, cx: &gpui::App| transcript.read(cx).rows()?.rows().get(ix).map(|row| row.key.clone());
        let step = self.to_end.step(&scroller, goal, key_at, now, cx);
        self.transcript.update(cx, |t, cx| match (step, message) {
            (Some(Step::There), Some(_)) => t.slide_over(true, cx),
            (Some(Step::There), None) => t.app_moves(AppMove::End, cx),
            (Some(Step::Going), Some(_)) => t.slid(cx),
            (Some(Step::Left), Some(_)) => t.slide_over(false, cx),
            _ => {}
        });
        // The list's own notify is dropped while this view draws: the next step is asked for here.
        if self.to_end.going() {
            next_step(window);
        }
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.slide(window, cx);
        let canvas_bg = Tokens::of(cx).canvas_bg;
        let (at_message, fits) = self.transcript.update(cx, |t, cx| (t.keep_view(cx), t.reply_fits(cx)));
        let port = self.transcript.read(cx).room().map(|room| sent_room::port(room.clone()));
        let model = self.transcript.read(cx);
        let (message, locked, scroll_state) = (model.message(), model.locked(), model.scroller().clone());
        let session = model.open_session().map(str::to_owned);
        let turn_runs = model.turn_runs();
        let pending = session.as_deref().is_some_and(|id| self.approvals.read(cx).state().for_session(id).next().is_some());
        let place = model.shimmer(pending);
        let retry = model.rows().is_some_and(|s| s.phase() == TranscriptPhase::Failed && s.rows().is_empty());
        let loading = model.rows().is_some_and(|s| s.phase() == TranscriptPhase::Loading && s.rows().is_empty());
        let shimmers = (place != Shimmer::None && !cx.reduce_motion()).then(|| place.clone());
        let lit = Lit::new(place, self.sweep.follow(shimmers, !window.is_window_active(), |this: &mut Self| &mut this.sweep, cx));
        let held = self.transcript.downgrade();
        let hold: trow::HoldFn = Arc::new(move |cx| {
            held.update(cx, |t, cx| t.hold_view(cx)).ok();
        });
        let view = cx.entity().downgrade();
        // Until the first layout has been measured, the window less the chrome around the transcript stands in for it.
        let measured = self.pane_h.get();
        let pane_h = if measured > 0.0 { measured } else { f32::from(window.viewport_size().height - px(CHROME_ESTIMATE)).max(0.0) };
        let tail = self.tail.render(session.as_deref(), &self.approvals, &view, pane_h, window, cx);
        let reserve = LIST_BOTTOM_PAD;
        let this = self.transcript.downgrade();
        let inbox_view = view.clone();
        let open_inbox: trow::OpenInboxFn = Rc::new(move |id, cx| {
            inbox_view.update(cx, |_, cx| cx.emit(TranscriptEvent::OpenInbox(id))).ok();
        });
        let run_view = view.clone();
        let open_run: trow::OpenRunFn = Rc::new(move |id, cx| {
            run_view.update(cx, |_, cx| cx.emit(TranscriptEvent::OpenSubagents(id))).ok();
        });
        let file_view = view.clone();
        let open_file: fugue_docview::OpenFile = Arc::new(move |file, cx| {
            file_view.update(cx, |_, cx| cx.emit(TranscriptEvent::OpenFile(file))).ok();
        });
        let row_hold = hold.clone();
        let (keep, list) = (self.keep.clone(), scroll_state.clone());
        let scroll_state_of_keep = scroll_state.clone();
        let moved = self.transcript.downgrade();
        let told = move |step, cx: &mut gpui::App| {
            moved.update(cx, |t, cx| t.app_moves(step, cx)).ok();
        };
        let seen = self.to_end.seen();
        let given = ui_kit::given_up(cx);
        let jump = self.transcript.downgrade();
        let button = ui_kit::jump_to_latest(turn_runs, cx);
        let scroller = MessageScroller::new("transcript", scroll_state, move |ix, window, cx| {
            let still = ui_kit::motion_off(window, cx);
            // A live session draws the host's rows; the synthetic demo draws its flat items.
            let live = this
                .read_with(cx, |t, cx| {
                    t.rows().map(|state| {
                        state.rows().get(ix).map(|row| {
                            let drawn = trow::render(
                                row,
                                &Ctx {
                                    state,
                                    this: &this,
                                    ix,
                                    model: t,
                                    open_inbox: Rc::clone(&open_inbox),
                                    open_run: Some(Rc::clone(&open_run)),
                                    open_file: open_file.clone(),
                                    run: None,
                                    hold: row_hold.clone(),
                                    shimmer: &lit,
                                    still,
                                },
                                cx,
                            );
                            // Under the message that waits for an answer, and part of its row, so the room counts them.
                            let drawn = match t.gap_words().filter(|_| ix + 1 == state.rows().len()) {
                                Some(label) => {
                                    let words = crate::trow_live::words(label, lit.words(), cx);
                                    gpui::div().w_full().child(drawn).child(words).into_any_element()
                                }
                                None => drawn,
                            };
                            let rolled = (ui_kit::given_up(cx) - given) as f32;
                            match t.room_row(ix, sent_room::margins(reserve).roomier(rolled), at_message) {
                                Some(place) => sent_room::row(drawn, row.key.clone(), place, reserve, this.clone()),
                                None => drawn,
                            }
                        })
                    })
                })
                .ok()
                .flatten();
            if let Some(drawn) = live {
                let drawn = drawn.unwrap_or_else(|| gpui::div().into_any_element());
                return ToEnd::row(&seen, ix, keep.row(ix, drawn, list.clone()));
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
            ToEnd::row(&seen, ix, keep.row(ix, row::render(&item, expanded, &this, on_toggle, cx), list.clone()))
        })
        .with_list_style(gpui::StyleRefinement::default().pb(px(reserve)).px(px(GUTTER)))
        .with_row_style(gpui::StyleRefinement::default().pb(px(0.0)))
        .with_bottom_fade(canvas_bg)
        // A reply that is all in view has nothing further down, whatever the list says of its own end.
        .jump_button(!fits)
        .with_jump_button_renderer(move |pressed| {
            // The Kit's own press jumps. A key is answered at once, as the keyboard stays instant.
            button(pressed).on_click(move |click, _, cx| {
                let keyed = matches!(click, ClickEvent::Keyboard(_));
                jump.update(cx, |t, cx| if keyed { t.app_moves(AppMove::End, cx) } else { t.jump_to_end(cx) }).ok();
            })
        });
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
                let grew = (pane_h.get() - h).abs() > 0.5;
                if grew {
                    pane_h.set(h);
                }
                weak.update(cx, |this, cx| {
                    this.tell_viewport(cx);
                    // Once the frame is done: GPUI asks for no frame for a notify made while one is drawn.
                    if grew {
                        let id = cx.entity_id();
                        cx.defer(move |cx| cx.notify(id));
                    }
                })
                .ok();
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
            .child({
                let column = gpui::div().relative().flex_1().min_h_0().debug_selector(|| "transcript-column".into());
                let column = while_selecting(column, move |cx| hold(cx)).children(port).child(self.to_end.frame());
                self.keep.around(column, &scroll_state_of_keep, at_message, told, body)
            })
            .children(tail)
            .child(measure)
    }
}
