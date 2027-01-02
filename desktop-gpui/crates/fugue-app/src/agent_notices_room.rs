//! How much of a slot the frames of `agent_notices.rs` take, and how a question's buttons are reached where that is
//! less than the frames need: the frames then scroll as a whole, by the wheel, and a button that gets the keyboard is
//! brought into sight.
//!
//! Purpose: size and reach. Owner: the app crate (FUG-515). Callers: `agent_notices.rs`, `agent_frames.rs`.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{point, AnyElement, App, FocusHandle, Pixels, ScrollHandle, Window};
use ui_kit::{bring_into_view, px, screen_px, SCROLL_MAX_LIST};

use crate::slot::HEADER_H;

/// What a question takes beside its table, and what of the form stays in sight beside it, by which the table's height
/// is set.
const QUESTION_H: f32 = 176.0;
/// What the line about a newer draft adds to it.
const NEWER_H: f32 = 22.0;
const FORM_H: f32 = 96.0;
const TABLE_MIN_H: f32 = 64.0;
/// The most of a slot's body that the frames take, where that is enough for a question.
const SHARE: f32 = 0.75;
/// What of the form stays in a slot that has room for it and for the frames.
const FORM_KEPT_H: f32 = 48.0;
/// What the frames take of a lower slot, as far as it has it: a line of words and the buttons can be read through it.
const FRAMES_MIN_H: f32 = 64.0;
/// The space above the frames. It scrolls with them, so a low slot does not lose it for good.
pub(crate) const TOP_PAD: f32 = 12.0;
/// What the border of a slot and the rule under its header take of the height it is given.
const EDGE_H: f32 = 3.0;

/// The most the frames take in a slot that is `height` screen pixels high: never more than the slot has, so that all of
/// them can be scrolled into sight. `height` is 0 in the frame before the grid has been laid out.
pub(crate) fn frames_max(height: f32) -> Pixels {
    let wanted = f32::from(px(TOP_PAD + QUESTION_H));
    if height <= 0.0 {
        return screen_px(wanted);
    }
    let body = (height - f32::from(px(HEADER_H + EDGE_H))).max(0.0);
    let most = (body * SHARE).max(wanted).min(body - f32::from(px(FORM_KEPT_H)));
    screen_px(most.max(f32::from(px(FRAMES_MIN_H))).min(body))
}

/// The most a change table takes there: it gives way first, down to a few rows. `newer` where the block also says
/// that a newer draft came.
pub(crate) fn table_max(height: f32, newer: bool) -> Pixels {
    let said = if newer { NEWER_H } else { 0.0 };
    let left = height - f32::from(px(HEADER_H + QUESTION_H + FORM_H + said));
    screen_px(left.clamp(f32::from(px(TABLE_MIN_H)), f32::from(px(SCROLL_MAX_LIST))))
}

/// What one slot keeps to reach the buttons of its question. Made anew with each question, so that the keyboard does
/// not pass from one question's button to the next one's.
#[derive(Default)]
pub(crate) struct Reach {
    /// The scroll of the frames.
    pub(crate) scroll: ScrollHandle,
    reveal: Rc<Cell<bool>>,
    /// The focus of the yes and of the keep button.
    answers: Option<[FocusHandle; 2]>,
    focused: Option<usize>,
}

/// What the buttons of a question are drawn with.
pub(crate) struct Answers {
    pub(crate) handles: [FocusHandle; 2],
    focused: Option<usize>,
    scroll: ScrollHandle,
    reveal: Rc<Cell<bool>>,
}

impl Reach {
    /// For a question that takes the place of another: from the top, with buttons of its own.
    pub(crate) fn renew(&mut self) {
        self.scroll.set_offset(point(screen_px(0.0), screen_px(0.0)));
        (self.answers, self.focused) = (None, None);
    }

    /// The buttons for this frame. One that has just been given the keyboard is to be scrolled to; a press of the
    /// pointer moves nothing.
    pub(crate) fn answers(&mut self, window: &mut Window, cx: &mut App) -> Answers {
        let handles = self.answers.get_or_insert_with(|| [cx.focus_handle(), cx.focus_handle()]).clone();
        let focused = handles.iter().position(|handle| handle.is_focused(window));
        if focused != self.focused {
            self.focused = focused;
            self.reveal.set(focused.is_some() && window.last_input_was_keyboard());
        }
        Answers { handles, focused, scroll: self.scroll.clone(), reveal: self.reveal.clone() }
    }
}

impl Answers {
    /// To be laid over the button at `at`: it brings that one into sight when it has just been given the keyboard.
    pub(crate) fn seek(&self, at: usize) -> Option<AnyElement> {
        (self.focused == Some(at)).then(|| bring_into_view(self.scroll.clone(), self.reveal.clone()).into_any_element())
    }
}
