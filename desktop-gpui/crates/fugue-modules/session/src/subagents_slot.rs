//! Master-detail Subagents slot view (FUG-555): lists all subagent runs for a session (active
//! first, then newest) and drills into a run's paged transcript with Stop button, tail
//! following, and Jump to latest. All fixed text comes from `TranscriptSubagentWording`.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use fugue_store::{ApprovalsStore, Lit, Shimmer, SubagentRun, SubagentsStore, Transcript};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, Entity, FocusHandle, IntoElement, Render, WeakEntity, Window};
use gpui_component::message_scroller::MessageScroller;
use gpui_component::v_flex;
use gpui_kit_assets::IconName as Lucide;

use ui_kit::{
    button, labeled_icon_button, lucide, running_dot, while_selecting, ButtonKind, ControlSize, EmptyState, SweepClock, Tokens, GUTTER,
    ICON_SM,
};

use crate::trow::{Ctx, HoldFn, OpenInboxFn};
use crate::trow_subagent;
use ui_kit::px;

use body::run_body;

/// A run pressed in a slot's list, and whether it was asked for in a new slot.
type PickFn = Rc<dyn Fn(String, bool, &mut App)>;

#[path = "subagents_body.rs"]
mod body;
#[path = "subagents_run_header.rs"]
mod header;
#[path = "subagents_light.rs"]
mod light;
#[path = "subagents_list.rs"]
mod list;

pub struct SubagentsSlotView {
    store: Entity<SubagentsStore>,
    transcript: Entity<Transcript>,
    /// A pending request of the session keeps what a run shimmers still (FUG-706).
    approvals: Entity<ApprovalsStore>,
    /// When the open run's shimmering place sweeps, and what of it sweeps in this frame.
    sweep: SweepClock<Shimmer>,
    lit: Lit,
    on_open_inbox: OpenInboxFn,
    /// A run pressed in the list: the frame opens it, here or in a slot of its own (FUG-712).
    on_pick: PickFn,
    on_open_file: fugue_docview::OpenFile,
    /// One for each row of the list, to know which the keyboard is on.
    rows: HashMap<String, FocusHandle>,
    keep: crate::keep_place::KeepPlace,
    /// How wide the header over an open run was last laid out, in design pixels; 0 before that.
    header_w: f32,
}

impl SubagentsSlotView {
    pub fn new(
        store: Entity<SubagentsStore>,
        transcript: Entity<Transcript>,
        approvals: Entity<ApprovalsStore>,
        on_open_inbox: impl Fn(String, &mut App) + 'static,
        on_open_file: fugue_docview::OpenFile,
        on_pick: impl Fn(String, bool, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        cx.observe(&transcript, |_, _, cx| cx.notify()).detach();
        cx.observe(&approvals, |_, _, cx| cx.notify()).detach();
        Self {
            store,
            transcript,
            approvals,
            sweep: SweepClock::default(),
            lit: Lit::default(),
            rows: HashMap::new(),
            on_open_inbox: Rc::new(on_open_inbox),
            on_open_file,
            on_pick: Rc::new(on_pick),
            keep: Default::default(),
            header_w: 0.0,
        }
    }

    /// What a file pressed in a run's rows is handed to.
    pub fn opener(&self) -> fugue_docview::OpenFile {
        self.on_open_file.clone()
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

    fn render_detail(&self, run: &SubagentRun, view: WeakEntity<Self>, window: &Window, cx: &App) -> AnyElement {
        let t = Tokens::of(cx);
        let store = self.store.read(cx);
        let state = store.state();
        let wording = state.wording().clone();
        let scroll_state = store.scroller().clone();
        let scrolled_up = scroll_state.read(cx).is_scrolled_up();
        let row_count = state.detail_rows().rows().len();
        let has_more = state.detail_has_more();

        let header = self.header(run, view, window, cx);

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
        let open_file = self.opener();
        let row_wording = wording.clone();
        let held = self.store.downgrade();
        let hold: HoldFn = Arc::new(move |cx| {
            held.update(cx, |s, cx| s.hold_view(cx)).ok();
        });
        let row_hold = hold.clone();
        let (keep, list) = (self.keep.clone(), scroll_state.clone());
        let ended = self.store.downgrade();
        let told = move |step, cx: &mut gpui::App| {
            ended.update(cx, |s, cx| s.app_moves(step, cx)).ok();
        };
        let kept = scroll_state.clone();
        let lit = self.lit.clone();
        let scroller = MessageScroller::new("subagent-transcript", scroll_state, move |ix, window, cx| {
            let still = ui_kit::motion_off(window, cx);
            let Ok(tr) = tr_weak.upgrade().ok_or(()) else { return div().into_any_element() };
            let drawn = sub_weak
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
                        open_file: open_file.clone(),
                        run: Some(&sub_weak),
                        hold: row_hold.clone(),
                        shimmer: &lit,
                        still,
                    };
                    Some(trow_subagent::render(row, &row_wording, &ctx, cx))
                })
                .ok()
                .flatten()
                .unwrap_or_else(|| div().into_any_element());
            keep.row(ix, drawn, list.clone())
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
            .children(load_more)
            .child({
                let column = while_selecting(div().relative().flex_1().min_h_0(), move |cx| hold(cx));
                let (again, run_id) = (self.store.clone(), run.id.clone());
                let retry = move |cx: &mut App| again.update(cx, |s, cx| s.open_run(run_id.clone(), cx));
                let body = run_body(state.detail_phase(), row_count, &run.id, scroller.into_any_element(), retry, cx);
                self.keep.around(column, &kept, false, told, body)
            })
            .children(jump)
            .into_any_element()
    }
}

impl Render for SubagentsSlotView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.light(window, cx);
        let state = self.store.read(cx).state();
        if state.locked() {
            return Self::render_locked();
        }
        if let Some(run) = state.selected_run().cloned() {
            self.store.update(cx, |s, cx| s.keep_view(cx));
            return self.render_detail(&run, cx.entity().downgrade(), window, cx);
        }
        // The focus stays with its run: a new one arrives above the others.
        let runs: Vec<String> = self.store.read(cx).state().list().runs.iter().map(|run| run.id.clone()).collect();
        self.rows.retain(|id, _| runs.contains(id));
        for id in runs {
            self.rows.entry(id).or_insert_with(|| cx.focus_handle().tab_stop(true).tab_index(0));
        }
        self.render_list(window, cx)
    }
}
