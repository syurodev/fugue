//! What the data grid says when there is more to say than rows: the line after the last row, and what stands in their
//! place. Each has a role and a label, so that it is heard as well as seen.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, Role, SharedString, Window};
use gpui_kit_assets::IconName as Lucide;

use crate::data_grid::DataGrid;
use crate::data_grid_api::bar_room;
use crate::data_grid_source::{CellTone, GridSource, GridStatus};
use crate::data_grid_text::shown;
use crate::section::EmptyState;
use crate::theme::Tokens;
use crate::widgets::{lucide, spinner, ICON_SM};
use crate::{appear::waiting_rows, screen_px};

const LOADING: &str = "Loading rows";
const LOADING_MORE: &str = "Loading more rows";
const FAILED: &str = "Could not load rows";

/// A module's message, written as a cell's text is: on one line, nothing unseen, no longer.
fn said(message: &str) -> SharedString {
    let (written, cut) = shown(message, CellTone::Normal);
    if cut {
        format!("{written}\u{2026}").into()
    } else {
        written.into_owned().into()
    }
}

impl<S: GridSource> DataGrid<S> {
    /// The line after the last row, or the one that stays in view (`pinned`): rows are coming, or did not come.
    pub(crate) fn footer(&self, status: &GridStatus, pinned: bool, window: &mut Window, cx: &mut App) -> AnyElement {
        let failed = matches!(status, GridStatus::Failed(_) | GridStatus::FailedMore(_));
        let retry = failed.then(|| self.retry.as_ref().map(|slot| slot(window, cx))).flatten();
        let t = Tokens::of(cx);
        let line = div().id("footer").size_full().flex().items_center().justify_center().gap_2().text_color(t.fg_muted);
        let line = line.when(pinned, |el| el.border_t_1().border_color(t.border_subtle));
        let waiting = |words: &'static str, line: gpui::Stateful<gpui::Div>| {
            line.role(Role::Status).aria_label(words).child(spinner(ICON_SM, t.fg_muted)).child(words)
        };
        match status {
            GridStatus::Failed(message) | GridStatus::FailedMore(message) => {
                let message = said(message);
                let icon = lucide(Lucide::CircleAlert, ICON_SM, cx).text_color(t.status_danger);
                let text = div().min_w_0().truncate().child(message.clone());
                line.role(Role::Alert).aria_label(message).child(icon).child(text).children(retry)
            }
            GridStatus::Loading => waiting(LOADING, line),
            _ => waiting(LOADING_MORE, line),
        }
        .into_any_element()
    }

    /// What stands in the place of the rows when there are none.
    pub(crate) fn without_rows(&self, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
        let status = self.source.read(cx).status();
        if self.model.rows() > 0 {
            return None;
        }
        let (role, label, body) = match status {
            GridStatus::Loading | GridStatus::LoadingMore => {
                (Role::Status, SharedString::from(LOADING), waiting_rows("grid-loading", LOADING, cx).into_any_element())
            }
            GridStatus::Failed(message) | GridStatus::FailedMore(message) => {
                let message = said(&message);
                let retry = self.retry.as_ref().map(|slot| slot(window, cx));
                let label = format!("{FAILED}: {message}").into();
                let failed = EmptyState::new(Lucide::CircleAlert, FAILED).description(message);
                (Role::Alert, label, crate::centered_scroll("grid-failed", retry.into_iter().fold(failed, EmptyState::action)))
            }
            GridStatus::Ready => {
                let empty = EmptyState::new(Lucide::Table2, self.empty_text.clone());
                (Role::Status, self.empty_text.clone(), crate::centered_scroll("grid-empty", empty))
            }
        };
        let place = div().id("state").role(role).aria_label(label);
        // Clear of the strip where the sideways bar lies.
        let strip = if self.model.cols() > 0 { bar_room() } else { 0.0 };
        let place = place.absolute().left_0().right_0().bottom(screen_px(strip)).top(screen_px(self.header_h())).overflow_hidden();
        Some(place.child(body).into_any_element())
    }
}
