//! What stands beside the path when the file differs from the start of the last turn (FUG-496):
//! `+9 −2` with previous and next, and why there are no marks when there are none to be had.
//!
//! The words never say who wrote: a command, the user and another session are all in it.
//! Owner: the code module (FUG-496). Callers: the path line.

use std::rc::Rc;

use fugue_store::FileMarks;
use gpui::prelude::*;
use gpui::{div, AnyElement, App, SharedString, Window};
use gpui_component::h_flex;
use gpui_component::tooltip::Tooltip;
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{icon_button, px, ButtonKind, ControlSize, Tokens, TEXT_SM};

const SINCE: &str = "Changed since the start of the last turn";
const NOT_COMPARED: &str = "Not compared";
/// The two buttons and the gaps of the bar.
const BUTTONS_W: f32 = 70.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    Previous,
    Next,
}

/// Why no marks can be shown. Nothing for a file with marks, and nothing where no baseline is kept:
/// that is not "nothing changed", and there is nothing the person can do about it.
pub(crate) fn why_no_marks(marks: &FileMarks) -> Option<&'static str> {
    match marks {
        FileMarks::TooLarge => Some("Too large to compare with the start of the last turn"),
        FileMarks::Locked => Some("Unlock the vault to see what changed since the start of the last turn"),
        FileMarks::Ready(_) | FileMarks::NoBaseline => None,
    }
}

/// The text of the bar and the width it takes beside the text's, for the path line to give up.
pub(crate) fn bar_text(marks: &FileMarks) -> Option<(String, f32)> {
    match marks {
        FileMarks::Ready(lines) => Some((lines.totals()?, BUTTONS_W)),
        _ => why_no_marks(marks).map(|_| (NOT_COMPARED.to_owned(), 8.0)),
    }
}

/// `None` when there is nothing to step through.
pub(crate) fn changes_bar(marks: &FileMarks, cx: &App, on_step: impl Fn(Step, &mut Window, &mut App) + 'static) -> Option<AnyElement> {
    if let Some(why) = why_no_marks(marks) {
        let said = div().id("code-changes").flex_shrink_0().text_size(px(TEXT_SM)).text_color(Tokens::of(cx).fg_muted);
        return Some(said.child(NOT_COMPARED).tooltip(move |window, cx| Tooltip::new(why).build(window, cx)).into_any_element());
    }
    let FileMarks::Ready(lines) = marks else { return None };
    lines.totals()?;
    let t = Tokens::of(cx);
    let on_step = Rc::new(on_step);
    let step = |id: &'static str, icon, label: &'static str, step| {
        let on_step = on_step.clone();
        icon_button(id, ButtonKind::Ghost, icon, label, ControlSize::Compact, cx, move |_, window, cx| on_step(step, window, cx))
    };
    let count = |text: String, color| div().text_color(color).child(SharedString::from(text));
    let totals = h_flex()
        .id("code-changes")
        .gap_1()
        .text_size(px(TEXT_SM))
        .child(count(format!("+{}", lines.added()), t.status_success))
        .child(count(format!("\u{2212}{}", lines.removed()), t.status_danger))
        .tooltip(|window, cx| Tooltip::new(SINCE).build(window, cx));
    let bar = h_flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(2.0))
        .child(totals)
        .child(step("code-change-previous", Lucide::ChevronUp, "Previous change", Step::Previous))
        .child(step("code-change-next", Lucide::ChevronDown, "Next change", Step::Next));
    Some(bar.into_any_element())
}
