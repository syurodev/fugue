//! How a surface that opens and closes uses the linear progress of its `Morph` (FUG-578), so that every opening has the
//! matching closing: the surface reaches its size early and the content comes in after it; on the way back the content
//! leaves first, then the surface shrinks into what it came from, and only at the very end does the surface fade. Under
//! reduced motion nothing travels: the shape is held at its open size and both fade.
//!
//! Also the other small motions of the composer: a value that follows its target, a row that folds in and out, and the
//! list that keeps a departed row until it has folded away.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{canvas, div, AnyElement, App, Pixels, Window};
use gpui_base::motion::{Transition, TransitionState};

use crate::morph::{ease_in_out, ease_out, ramp, Morph};

/// The share of the progress by which a surface has its full size.
const GROWN_AT: f32 = 0.75;
/// Fold durations, open and close.
const FOLD_MS: (u64, u64) = (240, 200);

/// The linear progress the geometry runs on: full from `GROWN_AT` on, so closing shrinks only after the content has gone.
pub fn shape_at(u: f32, cx: &App) -> f32 {
    if cx.reduce_motion() {
        return if u > 0.0 { 1.0 } else { 0.0 };
    }
    (u / GROWN_AT).clamp(0.0, 1.0)
}

/// The content's opacity: it comes in last and leaves first.
pub fn content_alpha(u: f32, cx: &App) -> f32 {
    if cx.reduce_motion() {
        u
    } else {
        ramp(u, 0.6, 0.95)
    }
}

/// The share of the progress over which a surface and what it covers cross-fade. Long enough that what it grew out of
/// (a chip and its label) is seen coming back, not popping.
const CROSSFADE: f32 = 0.45;

/// The surface's own opacity: it comes in early and, on the way back, gives way to what is under it as it arrives.
pub fn surface_alpha(u: f32, cx: &App) -> f32 {
    if cx.reduce_motion() {
        u
    } else {
        ramp(u, 0.0, CROSSFADE)
    }
}

/// A number that follows its target over a fixed time, from wherever it is. Jumps under reduced motion. The first call
/// takes the target as it is.
pub struct Tween {
    state: TransitionState<f32>,
    length: Duration,
    ease: fn(f32) -> f32,
}

impl Tween {
    pub fn new(ms: u64) -> Self {
        Self { state: TransitionState::default(), length: Duration::from_millis(ms), ease: ease_in_out }
    }

    /// One that starts fast and lands gently: for what follows the user's own keystroke.
    pub fn out(ms: u64) -> Self {
        Self { ease: ease_out, ..Self::new(ms) }
    }

    pub fn value(&self, target: f32, window: &mut Window, cx: &mut App) -> f32 {
        self.state.sample(target, Transition::new(self.length).ease(self.ease), window, cx).value
    }

    /// Forgets where it was, so the next value is taken as it is.
    pub fn reset(&mut self) {
        self.state = TransitionState::default();
    }
}

/// `content` at fold progress `u`. `natural` keeps its height as last laid out; `settled` lets it size itself.
pub fn fold(content: impl IntoElement, u: f32, natural: &Rc<Cell<Pixels>>, cx: &App) -> AnyElement {
    let shape = ease_in_out(shape_at(u, cx));
    let measured = Rc::clone(natural);
    let measure = canvas(
        move |bounds, window, _| {
            if measured.replace(bounds.size.height) != bounds.size.height {
                window.request_animation_frame();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    let inner = div().relative().w_full().flex_shrink_0().child(content).child(measure);
    let outer = div().w_full().flex().flex_col().overflow_hidden().opacity(content_alpha(u, cx)).child(inner);
    if shape >= 1.0 {
        outer.into_any_element()
    } else {
        outer.h(natural.get() * shape).into_any_element()
    }
}

/// One row of a `Retained` list.
pub struct Held<K, V> {
    pub key: K,
    pub value: V,
    /// False while it folds away.
    pub present: bool,
    pub natural: Rc<Cell<Pixels>>,
    morph: Morph,
}

/// A list whose rows fold in when they appear and out when they go. A departed row keeps the last value it had until it
/// has folded away.
pub struct Retained<K, V> {
    rows: Vec<Held<K, V>>,
}

impl<K, V> Default for Retained<K, V> {
    fn default() -> Self {
        Self { rows: Vec::new() }
    }
}

impl<K: PartialEq, V> Retained<K, V> {
    /// Takes the rows there are now, in their order. A row that is gone stays behind the row it followed.
    pub fn update(&mut self, current: Vec<(K, V)>) {
        let mut old: Vec<Option<Held<K, V>>> = std::mem::take(&mut self.rows).into_iter().map(Some).collect();
        let mut rows: Vec<Held<K, V>> = Vec::with_capacity(current.len().max(old.len()));
        // Where each old row went, by its old place.
        let mut placed: Vec<Option<usize>> = vec![None; old.len()];
        for (key, value) in current {
            let at = old.iter().position(|row| row.as_ref().is_some_and(|row| row.key == key));
            let held = at.and_then(|at| {
                placed[at] = Some(rows.len());
                old[at].take()
            });
            rows.push(match held {
                Some(row) => Held { value, present: true, ..row },
                None => Held { key, value, present: true, natural: Rc::default(), morph: Morph::lasting(FOLD_MS.0, FOLD_MS.1) },
            });
        }
        // What is left in `old` is gone: each goes back right after the row that stood before it.
        let mut after = 0;
        let mut added = 0;
        for (was, row) in old.into_iter().enumerate() {
            match row {
                Some(mut row) => {
                    row.present = false;
                    rows.insert(after.min(rows.len()), row);
                    after += 1;
                    added += 1;
                }
                None => after = placed[was].map_or(after, |at| at + added + 1),
            }
        }
        self.rows = rows;
    }

    /// Takes the rows as already open: nothing folds in or out.
    pub(crate) fn seed(&mut self, current: Vec<(K, V)>) {
        self.rows = current
            .into_iter()
            .map(|(key, value)| Held { key, value, present: true, natural: Rc::default(), morph: Morph::settled(FOLD_MS.0, FOLD_MS.1) })
            .collect();
    }

    /// Each row with its fold progress this frame. Rows that have folded away are dropped.
    pub fn sample(&mut self, window: &mut Window, cx: &mut App) -> Vec<(&Held<K, V>, f32)> {
        let us: Vec<f32> = self.rows.iter().map(|row| row.morph.progress(row.present, window, cx)).collect();
        let mut kept = Vec::with_capacity(us.len());
        let mut at = 0;
        self.rows.retain(|row| {
            let u = us[at];
            at += 1;
            let keep = row.present || u > 0.0;
            if keep {
                kept.push(u);
            }
            keep
        });
        self.rows.iter().zip(kept).collect()
    }

    pub fn clear(&mut self) {
        self.rows.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(list: &Retained<u8, ()>) -> Vec<(u8, bool)> {
        list.rows.iter().map(|row| (row.key, row.present)).collect()
    }

    #[test]
    fn a_row_that_goes_is_kept_in_place_to_fold_away_and_can_come_back() {
        let mut list = Retained::default();
        list.update(vec![(1, ()), (2, ()), (3, ())]);
        list.update(vec![(2, ()), (3, ())]);
        assert_eq!(keys(&list), [(1, false), (2, true), (3, true)]);
        list.update(vec![(1, ()), (2, ()), (3, ())]);
        assert_eq!(keys(&list), [(1, true), (2, true), (3, true)]);
        list.update(vec![(1, ()), (3, ())]);
        assert_eq!(keys(&list), [(1, true), (2, false), (3, true)]);
        list.update(vec![(1, ())]);
        assert_eq!(keys(&list), [(1, true), (2, false), (3, false)]);
        list.update(Vec::new());
        assert_eq!(keys(&list), [(1, false), (2, false), (3, false)]);
    }
}
