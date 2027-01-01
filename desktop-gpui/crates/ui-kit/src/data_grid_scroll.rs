//! Where the data grid is scrolled to, on both axes, kept where the Kit's scrollbar can move it. Down is kept in
//! `f64`: a few million rows are more screen pixels than an `f32` can step through one by one. The scrollbar alone
//! sees it rounded.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{point, Bounds, Pixels, Point, Size};
use gpui_component::scroll::ScrollbarHandle;

#[derive(Default)]
struct State {
    /// How far the view is from the start, in screen pixels: right, then down.
    x: f32,
    y: f64,
    viewport: Bounds<Pixels>,
    width: f32,
    height: f64,
}

impl State {
    fn clamp(&mut self) {
        self.x = self.x.clamp(0.0, (self.width - self.viewport.size.width.as_f32()).max(0.0));
        self.y = self.y.clamp(0.0, (self.height - f64::from(self.viewport.size.height.as_f32())).max(0.0));
    }

    /// As gpui has it: how far the content is moved, zero or below.
    fn offset(&self) -> Point<Pixels> {
        point(gpui::px(-self.x), gpui::px(-(self.y as f32)))
    }
}

#[derive(Clone, Default)]
pub(crate) struct GridScroll(Rc<RefCell<State>>);

impl GridScroll {
    pub fn at(&self) -> (f32, f64) {
        let state = self.0.borrow();
        (state.x, state.y)
    }

    /// Goes to `(x, y)`, kept inside the content. Returns whether it moved.
    pub fn to(&self, x: f32, y: f64) -> bool {
        let mut state = self.0.borrow_mut();
        let before = (state.x, state.y);
        (state.x, state.y) = (x, y);
        state.clamp();
        (state.x, state.y) != before
    }

    pub fn by(&self, x: f32, y: f32) -> bool {
        let at = self.at();
        self.to(at.0 + x, at.1 + f64::from(y))
    }

    /// Moves sideways by what was added before the view. The next `lay_out` keeps it inside the new content.
    pub fn shift(&self, x: f32) {
        self.0.borrow_mut().x += x;
    }

    /// Every pixel grew or shrank by `ratio` (the interface's text size), so what is in view stays in view. The next
    /// `lay_out` keeps it inside the new content.
    pub fn rescale(&self, ratio: f32) {
        let mut state = self.0.borrow_mut();
        state.x *= ratio;
        state.y *= f64::from(ratio);
    }

    /// Takes the cells' viewport and the size of all of them as this frame has them.
    pub fn lay_out(&self, viewport: Bounds<Pixels>, width: f32, height: f64) {
        let mut state = self.0.borrow_mut();
        (state.viewport, state.width, state.height) = (viewport, width, height);
        state.clamp();
    }
}

impl ScrollbarHandle for GridScroll {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.0.borrow().viewport
    }

    fn offset(&self) -> Point<Pixels> {
        self.0.borrow().offset()
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let mut state = self.0.borrow_mut();
        let now = state.offset();
        // An axis handed back as it was read is not moved: rounding it would lose the place.
        if offset.x != now.x {
            state.x = -offset.x.as_f32();
        }
        if offset.y != now.y {
            // The bar works out its far end in `f32`, which can stop a few pixels short of it: that is the end.
            let view = state.viewport.size.height.as_f32();
            let far = state.height as f32 - view;
            let slack = far.abs() * f32::EPSILON * 4.0;
            let end = state.height - f64::from(view);
            state.y = if -offset.y.as_f32() >= far - slack { end } else { f64::from(-offset.y.as_f32()) };
        }
        state.clamp();
    }

    fn content_size(&self) -> Size<Pixels> {
        let state = self.0.borrow();
        gpui::size(gpui::px(state.width), gpui::px(state.height as f32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_far_end_of_a_very_long_grid_is_reached_by_the_bar() {
        let scroll = GridScroll::default();
        let viewport = Bounds::new(Point::default(), gpui::size(gpui::px(400.0), gpui::px(363.0)));
        // Rounded down twice on the way through `f32`: the bar's own end is 3 pixels short.
        let height = 56_000_002.0_f64;
        scroll.lay_out(viewport, 400.0, height);
        // As the Kit's bar has it at the end of its track.
        let far = scroll.content_size().height - viewport.size.height;
        scroll.set_offset(point(gpui::px(0.0), -far));
        assert_eq!(scroll.at().1, height - 363.0);
        // Anywhere else the place is the bar's.
        scroll.set_offset(point(gpui::px(0.0), -gpui::px(1_000.0)));
        assert_eq!(scroll.at().1, 1_000.0);
    }
}
