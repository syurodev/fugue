//! Where the data grid is scrolled to, on both axes, kept where the Kit's scrollbar can move it.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{point, Bounds, Pixels, Point, Size};
use gpui_component::scroll::ScrollbarHandle;

#[derive(Default)]
struct State {
    /// As gpui has it: how far the content is moved, zero or below.
    offset: Point<Pixels>,
    viewport: Bounds<Pixels>,
    content: Size<Pixels>,
}

impl State {
    fn clamp(&mut self) {
        let max_x = (self.content.width - self.viewport.size.width).max(Pixels::ZERO);
        let max_y = (self.content.height - self.viewport.size.height).max(Pixels::ZERO);
        self.offset = point(self.offset.x.clamp(-max_x, Pixels::ZERO), self.offset.y.clamp(-max_y, Pixels::ZERO));
    }
}

#[derive(Clone, Default)]
pub(crate) struct GridScroll(Rc<RefCell<State>>);

impl GridScroll {
    /// How far the view is from the start, in screen pixels: right, then down.
    pub fn at(&self) -> (f32, f32) {
        let offset = self.0.borrow().offset;
        (-offset.x.as_f32(), -offset.y.as_f32())
    }

    /// Goes to `(x, y)`, kept inside the content. Returns whether it moved.
    pub fn to(&self, x: f32, y: f32) -> bool {
        let mut state = self.0.borrow_mut();
        let before = state.offset;
        state.offset = point(gpui::px(-x), gpui::px(-y));
        state.clamp();
        state.offset != before
    }

    pub fn by(&self, x: f32, y: f32) -> bool {
        let at = self.at();
        self.to(at.0 + x, at.1 + y)
    }

    /// Takes the cells' viewport and the size of all of them as this frame has them.
    pub fn lay_out(&self, viewport: Bounds<Pixels>, content: Size<Pixels>) {
        let mut state = self.0.borrow_mut();
        state.viewport = viewport;
        state.content = content;
        state.clamp();
    }
}

impl ScrollbarHandle for GridScroll {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.0.borrow().viewport
    }

    fn offset(&self) -> Point<Pixels> {
        self.0.borrow().offset
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let mut state = self.0.borrow_mut();
        state.offset = offset;
        state.clamp();
    }

    fn content_size(&self) -> Size<Pixels> {
        self.0.borrow().content
    }
}
