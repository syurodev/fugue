//! The clock of one layout change (FUG-634): how far the slots are on their way from where they were drawn to where
//! the layout puts them. One clock per change; a second change starts a new one from what is drawn at that instant.
//! The owner keeps the rectangles, this only says how far along they are, and asks for frames only until they arrive.

use std::time::Duration;

use gpui::{App, Window};
use gpui_component::ActiveTheme as _;

use crate::appear::fade_time;
use crate::morph::Morph;
use crate::timing::Opening;

/// How far a layout change has come.
#[derive(Clone, Copy, Debug)]
pub struct TravelAt {
    /// The share of the way the rectangles have gone, eased with the Kit's curve for movement.
    pub place: f32,
    /// The share of the fade, which is shorter than the movement.
    pub fade: f32,
}

pub struct Travel(Morph);

impl Default for Travel {
    fn default() -> Self {
        Self(Morph::lasting(Opening::FRAME))
    }
}

impl Travel {
    /// How long a change is on its way once its first frame is drawn.
    pub const SPAN: Duration = Opening::FRAME.open;

    /// Where the change stands this frame, the first call being its start. `None` once it has arrived, and under
    /// reduced motion, where positions are final at once.
    pub fn at(&self, window: &mut Window, cx: &mut App) -> Option<TravelAt> {
        if cx.reduce_motion() {
            return None;
        }
        let u = self.0.progress(true, window, cx);
        (u < 1.0).then(|| {
            let fade = u * Opening::FRAME.open.as_secs_f32() / fade_time(cx).as_secs_f32().max(f32::EPSILON);
            TravelAt { place: cx.theme().motion_tokens().easing_move.sample(u), fade: fade.min(1.0) }
        })
    }
}
