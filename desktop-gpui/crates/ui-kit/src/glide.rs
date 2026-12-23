//! A child drawn on its way from where it used to stand to where it is laid out now (FUG-578): the composer of a new
//! session gliding from the middle of the slot to its docked place. Only the drawing and the pointer move: layout,
//! focus and typing are those of the final place from the first frame.

use gpui::{
    point, px, AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement, LayoutId, Pixels, Window,
};

use crate::morph::ease_in_out;

pub struct Glide {
    child: AnyElement,
    from_bottom: Pixels,
    u: f32,
}

/// `child`, with its bottom edge `ease_in_out(u)` of the way from `from_bottom` (in the window) to where it is laid out.
pub fn glide(child: impl IntoElement, from_bottom: Pixels, u: f32) -> Glide {
    Glide { child: child.into_any_element(), from_bottom, u }
}

impl Element for Glide {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let left = (self.from_bottom - bounds.bottom()) * (1.0 - ease_in_out(self.u));
        let offset = point(px(0.0), px(left.as_f32().round()));
        window.with_element_offset(offset, |window| self.child.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}
