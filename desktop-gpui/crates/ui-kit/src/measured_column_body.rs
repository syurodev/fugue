//! The part of a piece that is its text, when other rows stand above or below it in the same piece
//! (FUG-496: removed lines of the reading view). A part of a piece is a part of this.

use gpui::{AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement, LayoutId, Pixels, Window};

/// Set while a piece is laid out, by its body.
#[derive(Default)]
pub(super) struct Body(pub(super) Option<LayoutId>);

impl gpui::Global for Body {}

/// Says that `child` is the body of the piece being laid out. It is laid out as `child` alone.
pub fn column_body(child: AnyElement) -> impl IntoElement {
    ColumnBody(child)
}

struct ColumnBody(AnyElement);

impl Element for ColumnBody {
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
        let id = self.0.request_layout(window, cx);
        cx.default_global::<Body>().0 = Some(id);
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0.prepaint(window, cx);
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
        self.0.paint(window, cx);
    }
}
