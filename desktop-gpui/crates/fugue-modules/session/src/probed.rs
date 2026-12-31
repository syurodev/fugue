//! A row of a list that says where it was laid out, before what is in it is put there, and can be put higher or lower
//! than that. The list gives no row bounds, and a second layout of a long row costs as much as the first.

use gpui::{
    point, AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement, LayoutId, Pixels, Window,
};
use ui_kit::screen_px;

/// Told the row's bounds; answers how far up to put what is in it.
type Tell = Box<dyn FnOnce(Bounds<Pixels>, &mut Window, &mut App) -> Pixels>;

pub(crate) struct Probed {
    child: AnyElement,
    tell: Option<Tell>,
}

pub(crate) fn probed(child: impl IntoElement, tell: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) -> Pixels + 'static) -> Probed {
    Probed { child: child.into_any_element(), tell: Some(Box::new(tell)) }
}

impl Element for Probed {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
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
        let up = self.tell.take().map_or(screen_px(0.0), |tell| tell(bounds, window, cx));
        window.with_element_offset(point(screen_px(0.0), -up), |window| self.child.prepaint(window, cx));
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
