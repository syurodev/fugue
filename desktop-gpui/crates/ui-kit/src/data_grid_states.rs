//! What the data grid says when there is more to say than rows: the line after the last row, and what stands in their
//! place. Each has a role and a label, so that it is heard as well as seen.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, Role, SharedString, Window};
use gpui_kit_assets::IconName as Lucide;

use crate::data_grid::DataGrid;
use crate::data_grid_source::{GridSource, GridStatus};
use crate::section::EmptyState;
use crate::theme::Tokens;
use crate::widgets::{lucide, spinner, ICON_SM};
use crate::{appear::waiting_rows, screen_px};

const LOADING: &str = "Loading rows";
const LOADING_MORE: &str = "Loading more rows";
const FAILED: &str = "Could not load rows";

impl<S: GridSource> DataGrid<S> {
    /// The line after the last row: a page is coming, or did not come.
    pub(crate) fn footer(&self, status: &GridStatus, window: &mut Window, cx: &mut App) -> AnyElement {
        let retry = matches!(status, GridStatus::Failed(_)).then(|| self.retry.as_ref().map(|slot| slot(window, cx))).flatten();
        let t = Tokens::of(cx);
        let line = div().id("footer").size_full().flex().items_center().justify_center().gap_2().text_color(t.fg_muted);
        let waiting = |words: &'static str, line: gpui::Stateful<gpui::Div>| {
            line.role(Role::Status).aria_label(words).child(spinner(ICON_SM, t.fg_muted)).child(words)
        };
        match status {
            GridStatus::Failed(message) => {
                let icon = lucide(Lucide::CircleAlert, ICON_SM, cx).text_color(t.status_danger);
                let text = div().min_w_0().truncate().child(message.clone());
                line.role(Role::Alert).aria_label(message.clone()).child(icon).child(text).children(retry)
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
            GridStatus::Failed(message) => {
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
        let place = place.absolute().left_0().right_0().bottom_0().top(screen_px(self.header_h())).overflow_hidden();
        Some(place.child(body).into_any_element())
    }
}
