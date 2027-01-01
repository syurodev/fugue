//! One line of a checklist that fills in while something runs (FUG-530): a mark, the step and what to say about
//! it. The mark has its own shape for each state and the state is spoken, so nothing rests on the colour.
//!
//! Owner: the Kit layer. Callers: `fugue-module-database`.

use gpui::prelude::*;
use gpui::{div, App, ElementId, SharedString, Window};
use gpui_component::h_flex;
use gpui_kit_assets::IconName as Lucide;

use crate::px;
use crate::theme::{Tokens, TEXT_SM};
use crate::widgets::{lucide, spinner, ICON_SM};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckState {
    Waiting,
    Running,
    Done,
    Failed,
    /// Not run: an earlier step ended the run.
    Skipped,
}

impl CheckState {
    pub fn word(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Skipped => "not run",
        }
    }
}

#[derive(IntoElement)]
pub struct CheckRow {
    id: ElementId,
    label: SharedString,
    state: CheckState,
    note: Option<SharedString>,
}

impl CheckRow {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, state: CheckState) -> Self {
        Self { id: id.into(), label: label.into(), state, note: None }
    }

    /// A sentence under the label, as for what to do about a failed step.
    pub fn note(mut self, note: Option<impl Into<SharedString>>) -> Self {
        self.note = note.map(Into::into);
        self
    }
}

impl RenderOnce for CheckRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::of(cx);
        let (fg, muted, done, failed) = (t.fg, t.fg_muted, t.tone_success.fg, t.tone_danger.fg);
        let mark = match self.state {
            CheckState::Running => spinner(ICON_SM, t.status_info).into_any_element(),
            CheckState::Done => lucide(Lucide::CircleCheck, ICON_SM, cx).text_color(done).into_any_element(),
            CheckState::Failed => lucide(Lucide::CircleX, ICON_SM, cx).text_color(failed).into_any_element(),
            CheckState::Waiting => lucide(Lucide::CircleDashed, ICON_SM, cx).into_any_element(),
            CheckState::Skipped => lucide(Lucide::CircleMinus, ICON_SM, cx).into_any_element(),
        };
        let spoken = format!("{}: {}", self.label, self.state.word());
        let ink = if matches!(self.state, CheckState::Waiting | CheckState::Skipped) { muted } else { fg };
        h_flex()
            .id(self.id)
            .role(gpui::accesskit::Role::ListItem)
            .aria_label(spoken)
            .w_full()
            .min_w_0()
            .items_start()
            .gap_2()
            .child(div().h(px(18.0)).flex_shrink_0().flex().items_center().child(mark))
            .child(div().flex_1().min_w_0().text_size(px(TEXT_SM)).child(div().text_color(ink).child(self.label)).children(
                self.note.map(|note| div().text_color(if self.state == CheckState::Failed { failed } else { muted }).child(note)),
            ))
    }
}
