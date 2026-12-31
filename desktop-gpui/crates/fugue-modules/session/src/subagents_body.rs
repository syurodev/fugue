//! What stands under the open run's header: its rows, or why there are none.

use fugue_store::SubagentsPhase;
use gpui::prelude::*;
use gpui::{div, AnyElement, App, SharedString};
use ui_kit::{button, px, waiting, ButtonKind, ControlSize, Tokens, TEXT_SM};

/// `rows`, unless the run has none yet and is being read or could not be.
pub(super) fn run_body(
    phase: SubagentsPhase,
    row_count: usize,
    run_id: &str,
    rows: AnyElement,
    retry: impl Fn(&mut App) + 'static,
    cx: &App,
) -> AnyElement {
    match phase {
        SubagentsPhase::Loading if row_count == 0 => {
            waiting(SharedString::from(format!("subagent-wait:{run_id}")), "Loading the transcript\u{2026}", cx).into_any_element()
        }
        SubagentsPhase::Failed if row_count == 0 => div()
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .items_center()
            .justify_center()
            .text_size(px(TEXT_SM))
            .text_color(Tokens::of(cx).fg_muted)
            .child("Could not load this subagent's transcript.")
            .child(
                button("subagent-retry", "Retry", ButtonKind::Secondary, ControlSize::Compact)
                    .debug_selector(|| "subagent-retry".into())
                    .on_click(move |_, _, cx| retry(cx)),
            )
            .into_any_element(),
        _ => rows,
    }
}
