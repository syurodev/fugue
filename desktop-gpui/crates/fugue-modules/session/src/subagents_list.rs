//! The master half of the Subagents slot: every run of the session, active first. A press opens one here, or in a slot of
//! its own (FUG-712).

use std::rc::Rc;

use fugue_store::SubagentsPhase;
use gpui::prelude::*;
use gpui::{div, AnyElement, App, ElementId, FontWeight, IntoElement, SharedString, Window};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{
    button, lucide, new_slot_button, pressable_apart, px, scroll_y, waiting, ButtonKind, ControlSize, EmptyState, Tokens, COLUMN, GUTTER,
    ICON_SM, RADIUS_CARD, TEXT_CAPTION, TEXT_SM,
};

use super::SubagentsSlotView;

const LIST_ROW_MIN_H: f32 = 48.0;

impl SubagentsSlotView {
    pub(super) fn render_list(&self, window: &Window, cx: &App) -> AnyElement {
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
                let (pick, pick_apart) = (Rc::clone(&self.on_pick), Rc::clone(&self.on_pick));
                let (run_id, apart_id) = (run.id.clone(), run.id.clone());
                let group = SharedString::from(format!("subagent-group:{}", run.id));
                let apart = new_slot_button(
                    ElementId::from(SharedString::from(format!("subagent-new-slot:{}", run.id))),
                    (group.clone(), self.rows.get(&run.id).is_some_and(|row| row.contains_focused(window, cx))),
                    &run.title,
                    move |cx| pick_apart(apart_id.clone(), true, cx),
                    cx,
                )
                .debug_selector(move || format!("subagent-new-slot-{ix}"));
                let status_color = if run.danger { t.status_danger } else { t.fg_muted };
                let row = h_flex()
                    .id(ElementId::from(SharedString::from(format!("subagent-row:{}", run.id))))
                    .group(group)
                    .when_some(self.rows.get(&run.id), |el, row| el.track_focus(row))
                    .debug_selector(move || format!("subagent-row-{ix}"))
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
                    .child(apart)
                    .child(div().flex_shrink_0().text_color(t.icon_muted).child(lucide(Lucide::ChevronRight, ICON_SM, cx)));
                pressable_apart(row, t.fill_soft, move |apart, cx| pick(run_id.clone(), apart, cx), cx).into_any_element()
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
}
