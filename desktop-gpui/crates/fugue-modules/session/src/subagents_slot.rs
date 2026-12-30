//! Master-detail Subagents slot view (FUG-555): lists all subagent runs for a session (active
//! first, then newest) and drills into a run's paged transcript with Now bar, Stop button, tail
//! following, and Jump to latest. All fixed text comes from `TranscriptSubagentWording`.

use std::rc::Rc;
use std::sync::Arc;

use fugue_store::{ApprovalsStore, Lit, Shimmer, SubagentRun, SubagentsPhase, SubagentsStore, Transcript};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, ElementId, Entity, FontWeight, IntoElement, Render, SharedString, Window};
use gpui_component::message_scroller::MessageScroller;
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;

use ui_kit::{
    button, labeled_icon_button, lucide, pill, pressable, running_dot, scroll_y, waiting, while_selecting, ButtonKind, ControlSize,
    EmptyState, SweepClock, Tokens, COLUMN, GUTTER, ICON_SM, RADIUS_CARD, TEXT_CAPTION, TEXT_SM,
};

use crate::subagents_now_bar::now_bar;
use crate::trow::{Ctx, HoldFn, OpenInboxFn};
use crate::trow_subagent;
use ui_kit::px;

const LIST_ROW_MIN_H: f32 = 48.0;
const HEADER_GAP: f32 = 8.0;

pub struct SubagentsSlotView {
    store: Entity<SubagentsStore>,
    transcript: Entity<Transcript>,
    /// A pending request of the session keeps a run's live line still (FUG-706).
    approvals: Entity<ApprovalsStore>,
    /// When the open run's shimmering place sweeps, and what of it sweeps in this frame.
    sweep: SweepClock<Shimmer>,
    lit: Lit,
    on_open_inbox: OpenInboxFn,
}

impl SubagentsSlotView {
    pub fn new(
        store: Entity<SubagentsStore>,
        transcript: Entity<Transcript>,
        approvals: Entity<ApprovalsStore>,
        on_open_inbox: impl Fn(String, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        cx.observe(&transcript, |_, _, cx| cx.notify()).detach();
        cx.observe(&approvals, |_, _, cx| cx.notify()).detach();
        Self { store, transcript, approvals, sweep: SweepClock::default(), lit: Lit::default(), on_open_inbox: Rc::new(on_open_inbox) }
    }

    /// Where the open run sweeps in this frame; no list and no locked run shimmers.
    fn light(&mut self, cx: &mut Context<Self>) {
        let state = self.store.read(cx).state();
        let open = !state.locked() && state.selected_run().is_some();
        let pending = state.session().is_some_and(|id| self.approvals.read(cx).state().for_session(id).next().is_some());
        let place = if open { self.transcript.read(cx).run_shimmer(state.detail_rows(), pending) } else { Shimmer::None };
        let shimmers = (place != Shimmer::None && !cx.reduce_motion()).then(|| place.clone());
        self.lit = Lit::new(place, self.sweep.follow(shimmers, |this: &mut Self| &mut this.sweep, cx));
    }

    fn phase_icon(phase: &str, cx: &App) -> AnyElement {
        let t = Tokens::of(cx);
        match phase {
            "running" | "background" => {
                div().flex_shrink_0().w(px(ICON_SM)).flex().justify_center().child(running_dot(cx)).into_any_element()
            }
            "finished" => {
                div().flex_shrink_0().child(lucide(Lucide::CircleCheck, ICON_SM, cx).text_color(t.status_success)).into_any_element()
            }
            "failed" => {
                div().flex_shrink_0().child(lucide(Lucide::CircleAlert, ICON_SM, cx).text_color(t.status_danger)).into_any_element()
            }
            _ => div().flex_shrink_0().text_color(t.icon_muted).child(lucide(Lucide::CircleMinus, ICON_SM, cx)).into_any_element(),
        }
    }

    fn phase_badge(run: &SubagentRun, cx: &App) -> Option<AnyElement> {
        if run.is_active() || run.phase_label.is_empty() {
            return None;
        }
        let t = Tokens::of(cx);
        let (bg, fg) = match run.phase.as_str() {
            "finished" => (t.tone_success.bg, t.tone_success.fg),
            "failed" => (t.tone_danger.bg, t.tone_danger.fg),
            _ => (t.tone_neutral.bg, t.tone_neutral.fg),
        };
        Some(pill(run.phase_label.clone(), bg, fg, cx).into_any_element())
    }

    fn render_locked() -> AnyElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .px(px(GUTTER))
            .child(EmptyState::new(Lucide::Lock, "Vault is locked").description("Unlock the vault to view subagent runs and transcripts."))
            .into_any_element()
    }

    fn render_list(&self, cx: &App) -> AnyElement {
        let state = self.store.read(cx).state();
        let wording = state.wording();
        match state.list_phase() {
            SubagentsPhase::Loading if state.list().runs.is_empty() => {
                return waiting("subagents-wait", "Loading subagents\u{2026}", cx).into_any_element();
            }
            SubagentsPhase::Failed if state.list().runs.is_empty() => {
                let retry_store = self.store.clone();
                let retry = button("subagents-retry", "Retry", ButtonKind::Secondary, ControlSize::Compact)
                    .on_click(move |_, _, cx| retry_store.update(cx, |s, cx| s.retry_list(cx)));
                return div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .items_center()
                    .justify_center()
                    .child(div().text_size(px(TEXT_SM)).text_color(Tokens::of(cx).fg_muted).child("Could not load subagents."))
                    .child(retry)
                    .into_any_element();
            }
            _ => {}
        }

        let runs = state.ordered_runs();
        if runs.is_empty() {
            let mut empty = EmptyState::new(Lucide::Bot, wording.empty_title.clone());
            if !wording.empty_description.is_empty() {
                empty = empty.description(wording.empty_description.clone());
            }
            return div().size_full().flex().items_center().justify_center().px(px(GUTTER)).child(empty).into_any_element();
        }

        let t = Tokens::of(cx);
        let rows: Vec<AnyElement> = runs
            .into_iter()
            .enumerate()
            .map(|(ix, run)| {
                let store = self.store.clone();
                let run_id = run.id.clone();
                let status_color = if run.danger { t.status_danger } else { t.fg_muted };
                let row = h_flex()
                    .id(ElementId::from(SharedString::from(format!("subagent-row:{}", run.id))))
                    .w_full()
                    .min_h(px(LIST_ROW_MIN_H))
                    .px_4()
                    .py_2()
                    .gap_3()
                    .items_center()
                    .when(ix > 0, |el| el.border_t_1().border_color(t.border_subtle))
                    .child(Self::phase_icon(&run.phase, cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(TEXT_SM))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(t.fg)
                                    .child(SharedString::from(run.title.clone())),
                            )
                            .when(!run.status_line.is_empty(), |el| {
                                el.child(
                                    div()
                                        .truncate()
                                        .text_size(px(TEXT_CAPTION))
                                        .text_color(status_color)
                                        .child(SharedString::from(run.status_line.clone())),
                                )
                            }),
                    )
                    .child(div().flex_shrink_0().text_color(t.icon_muted).child(lucide(Lucide::ChevronRight, ICON_SM, cx)));
                pressable(row, move |cx| store.update(cx, |s, cx| s.open_run(run_id.clone(), cx)), cx).into_any_element()
            })
            .collect();

        let card = v_flex()
            .w_full()
            .max_w(px(COLUMN))
            .rounded(px(RADIUS_CARD))
            .border_1()
            .border_color(t.border_subtle)
            .bg(t.surface_base)
            .overflow_hidden()
            .children(rows);

        scroll_y("subagents-list-scroll", px(9999.0))
            .size_full()
            .px(px(GUTTER))
            .py_4()
            .flex()
            .items_start()
            .justify_center()
            .child(card)
            .into_any_element()
    }

    fn render_detail(&self, run: &SubagentRun, cx: &App) -> AnyElement {
        let t = Tokens::of(cx);
        let store = self.store.read(cx);
        let state = store.state();
        let wording = state.wording().clone();
        let scroll_state = store.scroller().clone();
        let scrolled_up = scroll_state.read(cx).is_scrolled_up();
        let row_count = state.detail_rows().rows().len();
        let has_more = state.detail_has_more();

        let back_store = self.store.clone();
        let back_btn = labeled_icon_button(
            "subagent-back-button",
            wording.back_label.clone(),
            ButtonKind::Ghost,
            Lucide::ArrowLeft,
            ControlSize::Compact,
            cx,
        )
        .on_click(move |_, _, cx| back_store.update(cx, |s, cx| s.back_to_list(cx)));

        let stop_btn = (state.can_stop_selected() && !wording.stop_label.is_empty()).then(|| {
            let stop_store = self.store.clone();
            labeled_icon_button(
                "subagent-stop-button",
                wording.stop_label.clone(),
                ButtonKind::Secondary,
                Lucide::Square,
                ControlSize::Compact,
                cx,
            )
            .on_click(move |_, _, cx| stop_store.update(cx, |s, cx| s.stop_selected(cx)))
        });

        let header = div().flex_shrink_0().w_full().px(px(GUTTER)).pt_3().flex().justify_center().child(
            h_flex()
                .w_full()
                .max_w(px(COLUMN))
                .pb_2()
                .gap(px(HEADER_GAP))
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(t.border_subtle)
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .items_center()
                        .child(back_btn)
                        .child(div().flex_shrink_0().text_color(t.fg_subtle).text_size(px(TEXT_SM)).child("/"))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(TEXT_SM))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.fg)
                                .child(SharedString::from(run.title.clone())),
                        ),
                )
                .child(h_flex().flex_shrink_0().gap_2().items_center().children(Self::phase_badge(run, cx)).children(stop_btn)),
        );

        let now = run.now.as_ref().filter(|_| run.is_active() && !state.locked()).map(|model| {
            div()
                .flex_shrink_0()
                .w_full()
                .px(px(GUTTER))
                .pt_2()
                .flex()
                .justify_center()
                .child(div().w_full().max_w(px(COLUMN)).child(now_bar(model, cx)))
        });

        let load_more = has_more.then(|| {
            let more_store = self.store.clone();
            div().flex_shrink_0().w_full().pt_2().flex().justify_center().child(
                button("subagent-load-earlier", "Load earlier", ButtonKind::Ghost, ControlSize::Compact)
                    .on_click(move |_, _, cx| more_store.update(cx, |s, cx| s.load_older(cx))),
            )
        });

        let sub_weak = self.store.downgrade();
        let tr_weak = self.transcript.downgrade();
        let open_inbox = Rc::clone(&self.on_open_inbox);
        let row_wording = wording.clone();
        let held = self.store.downgrade();
        let hold: HoldFn = Arc::new(move |cx| {
            held.update(cx, |s, cx| s.hold_view(cx)).ok();
        });
        let row_hold = hold.clone();
        let lit = self.lit.clone();
        let scroller = MessageScroller::new("subagent-transcript", scroll_state, move |ix, _, cx| {
            let Ok(tr) = tr_weak.upgrade().ok_or(()) else { return div().into_any_element() };
            sub_weak
                .read_with(cx, |sub, cx| {
                    let detail = sub.state().detail_rows();
                    let row = detail.rows().get(ix)?;
                    let model = tr.read(cx);
                    let ctx = Ctx {
                        state: detail,
                        this: &tr_weak,
                        ix,
                        model,
                        open_inbox: Rc::clone(&open_inbox),
                        open_run: None,
                        run: Some(&sub_weak),
                        hold: row_hold.clone(),
                        shimmer: &lit,
                    };
                    Some(trow_subagent::render(row, &row_wording, &ctx, cx))
                })
                .ok()
                .flatten()
                .unwrap_or_else(|| div().into_any_element())
        })
        .with_list_style(gpui::StyleRefinement::default().pb(px(16.0)).px(px(GUTTER)))
        .with_row_style(gpui::StyleRefinement::default().pb(px(0.0)))
        .with_bottom_fade(t.canvas_bg)
        // The host words the button of this slot, so it is drawn below; the Kit's own stands in when there are no words.
        .jump_button(wording.jump_to_latest_label.is_empty())
        .with_jump_button_renderer(ui_kit::over_rows);

        let jump = (row_count > 0 && scrolled_up && !wording.jump_to_latest_label.is_empty()).then(|| {
            let jump_store = self.store.clone();
            let button = labeled_icon_button(
                "subagent-jump-latest",
                wording.jump_to_latest_label.clone(),
                ButtonKind::Secondary,
                Lucide::ArrowDown,
                ControlSize::Compact,
                cx,
            );
            let button = button.on_click(move |_, _, cx| jump_store.update(cx, |s, cx| s.jump_to_latest(cx)));
            // The dot says that the run goes on below, and the tooltip says it in the host's words.
            let button = if run.is_active() {
                button.child(running_dot(cx).debug_selector(|| "running-below".into())).tooltip(run.phase_label.clone())
            } else {
                button
            };
            div().absolute().bottom_3().right_4().child(ui_kit::over_rows(button))
        });

        v_flex()
            .relative()
            .size_full()
            .child(header)
            .children(now)
            .children(load_more)
            .child(
                while_selecting(div().flex_1().min_h_0(), move |cx| hold(cx)).child(match state.detail_phase() {
                    SubagentsPhase::Loading if row_count == 0 => {
                        let id = SharedString::from(format!("subagent-wait:{}", run.id));
                        waiting(id, "Loading the transcript\u{2026}", cx).into_any_element()
                    }
                    SubagentsPhase::Failed if row_count == 0 => div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(TEXT_SM))
                        .text_color(t.fg_muted)
                        .child("Could not load this subagent's transcript.")
                        .into_any_element(),
                    _ => scroller.into_any_element(),
                }),
            )
            .children(jump)
            .into_any_element()
    }
}

impl Render for SubagentsSlotView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.light(cx);
        let state = self.store.read(cx).state();
        if state.locked() {
            return Self::render_locked();
        }
        if let Some(run) = state.selected_run().cloned() {
            self.store.update(cx, |s, cx| s.keep_view(cx));
            return self.render_detail(&run, cx);
        }
        self.render_list(cx)
    }
}
