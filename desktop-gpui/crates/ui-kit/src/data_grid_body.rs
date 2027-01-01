//! The virtual body of the data grid: it learns its size when it is laid out, then builds, places and paints the
//! header and the rows in view. While it is on screen it follows a drag wherever the pointer goes.

use gpui::{
    relative, size, AnyElement, App, AvailableSpace, Bounds, ContentMask, DispatchPhase, Element, ElementId, Entity, GlobalElementId,
    InspectorElementId, LayoutId, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point, Size, Style, Window,
};

use crate::data_grid::DataGrid;
use crate::data_grid_source::GridSource;

/// One element of the body: where it stands and what it is clipped to.
pub(crate) struct Part {
    pub element: AnyElement,
    pub origin: Point<Pixels>,
    pub size: Size<Pixels>,
    pub clip: Bounds<Pixels>,
}

pub(crate) struct GridBody<S: GridSource>(pub Entity<DataGrid<S>>);

impl<S: GridSource> Element for GridBody<S> {
    type RequestLayoutState = ();
    type PrepaintState = Vec<Part>;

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
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = relative(1.0).into();
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<Part> {
        let mut parts = self.0.update(cx, |grid, cx| grid.lay_out(bounds, window, cx));
        for part in &mut parts {
            let space = size(AvailableSpace::Definite(part.size.width), AvailableSpace::Definite(part.size.height));
            window.with_content_mask(Some(ContentMask { bounds: part.clip }), |window| {
                part.element.layout_as_root(space, window, cx);
                part.element.prepaint_at(part.origin, window, cx);
            });
        }
        parts
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        parts: &mut Vec<Part>,
        window: &mut Window,
        cx: &mut App,
    ) {
        for part in parts {
            window.with_content_mask(Some(ContentMask { bounds: part.clip }), |window| part.element.paint(window, cx));
        }
        let grid = self.0.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                grid.update(cx, |grid, cx| grid.pointer_moved(event, window, cx));
            }
        });
        let grid = self.0.clone();
        // On the way down: what is under the release may keep it to itself.
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                grid.update(cx, |grid, cx| grid.end_drag(cx));
            }
        });
        // Counted for the drag that scrolls on its own, which ends once the grid is no longer painted.
        let painted = &self.0.read(cx).painted;
        painted.set(painted.get().wrapping_add(1));
    }
}
