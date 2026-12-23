//! The first send of a new session (FUG-578): the session's composer starts where the draft's stood, in the middle of the
//! slot, and glides down to its docked place, while the words that stood over it fade. Only the drawing moves: the field has
//! the keyboard and takes text from the first frame. Under reduced motion it is simply there.

use gpui::prelude::*;
use gpui::{div, relative, AnyElement, Context, Div, Pixels, SharedString, Window};

use ui_kit::{glide, px, ramp, Morph, Tokens, TEXT_BODY};

use crate::composer::Composer;

/// How long the glide takes.
const GLIDE_MS: u64 = 420;

/// Where a composer that leaves the middle of a new session starts from.
#[derive(Clone, Debug)]
pub struct Arrival {
    /// The bottom edge of the draft's composer, in the window.
    pub from_bottom: Pixels,
    /// The folder the draft named, which fades with the title.
    pub workspace: SharedString,
}

pub(crate) struct Gliding {
    arrival: Arrival,
    title: SharedString,
    morph: Morph,
}

impl Composer {
    /// Starts the way down from where `arrival` says the draft's composer stood.
    pub fn arrive(&mut self, arrival: Arrival, title: impl Into<SharedString>, cx: &mut Context<Self>) {
        if !cx.reduce_motion() {
            self.gliding = Some(Gliding { arrival, title: title.into(), morph: Morph::lasting(GLIDE_MS, GLIDE_MS) });
            cx.notify();
        }
    }

    /// `root` on its way, or where it is.
    pub(crate) fn arriving(&mut self, root: Div, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(gliding) = &self.gliding else { return root.into_any_element() };
        let u = gliding.morph.progress(true, window, cx);
        // Reduced motion may have been turned on since the glide began.
        if u >= 1.0 || cx.reduce_motion() {
            self.gliding = None;
            return root.into_any_element();
        }
        let t = Tokens::of(cx);
        let gone = 1.0 - ramp(u, 0.0, 0.4);
        let words = div()
            .absolute()
            .left_0()
            .w_full()
            .bottom(relative(1.0))
            .pb_4()
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .opacity(gone)
            .child(div().text_size(px(TEXT_BODY * 1.6)).text_color(t.fg).child(gliding.title.clone()))
            .child(div().text_size(px(TEXT_BODY)).text_color(t.fg_muted).child(gliding.arrival.workspace.clone()));
        let from = gliding.arrival.from_bottom;
        glide(div().relative().w_full().child(root).child(words), from, u).into_any_element()
    }
}
