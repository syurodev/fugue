//! A diagram opened over the window (FUG-701): the wheel zooms, a drag moves, a double click puts it back. It is drawn
//! once more, larger, for the zoom; until then the block's picture stands in. Escape, a click outside and the close
//! button close it.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    div, img, size, App, Context, Entity, ImageSource, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, Pixels, Point, RenderImage,
    Role, ScrollEvent, SharedString, Size, Subscription, Window,
};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{diagrams, DiagramKey, DiagramRoom, Diagrams, Drawing};
use ui_kit::{icon_button, open_lightbox, px, screen_px, ButtonKind, ControlSize, Lightbox, CONTROL_H};

use crate::diagram_view::look;

const MARGIN: f32 = 40.0;
const PAD: f32 = 8.0;
const LEAST: f32 = 0.25;
const MOST: f32 = 8.0;
/// How much larger than the window the picture is drawn, for the zoom.
const DETAIL: f32 = 2.0;
/// The most pixels of a side of that drawing, and the step of its width.
const DETAIL_SIDE: f32 = 3072.0;
const WIDTH_STEP: f32 = 64.0;

struct Viewer {
    store: Entity<Diagrams>,
    owner: u64,
    source: SharedString,
    /// The block's picture, shown until the larger one is there.
    picture: Arc<RenderImage>,
    scale: f32,
    /// What was last asked for, and the larger picture when it came.
    asked: Option<DiagramKey>,
    larger: Option<(Arc<RenderImage>, f32)>,
    /// The vault's locks when it was opened: after another one it shows nothing and closes.
    generation: u64,
    zoom: f32,
    moved: Point<Pixels>,
    held: Option<Point<Pixels>>,
    lightbox: Option<Lightbox>,
    _observe: Subscription,
}

fn surface(window: &Window) -> Size<Pixels> {
    let view = window.viewport_size();
    let around = ui_kit::px(2.0 * MARGIN);
    size((view.width - around).max(screen_px(1.0)), (view.height - around).max(screen_px(1.0)))
}

pub fn open(source: SharedString, picture: Arc<RenderImage>, scale: f32, window: &mut Window, cx: &mut App) {
    let Some(store) = diagrams(cx) else { return };
    let viewer = cx.new(|cx| {
        let owner = store.update(cx, |d, _| d.owner());
        let held = store.clone();
        cx.on_release(move |this: &mut Viewer, cx| held.update(cx, |d, cx| d.release(this.owner, cx))).detach();
        let _observe = cx.observe(&store, |_, _, cx| cx.notify());
        let (zoom, moved) = (1.0, Point::default());
        let generation = store.read(cx).generation();
        let (asked, larger) = (None, None);
        Viewer {
            store: store.clone(),
            owner,
            source,
            picture,
            scale,
            asked,
            larger,
            generation,
            zoom,
            moved,
            held: None,
            lightbox: None,
            _observe,
        }
    });
    let content = viewer.clone();
    let size = |window: &mut Window, _: &mut App| surface(window);
    if let Some(lightbox) = open_lightbox(size, move |_, _| content.clone().into_any_element(), window, cx) {
        viewer.update(cx, |v, _| v.lightbox = Some(lightbox));
    }
}

impl Viewer {
    fn back(&mut self, cx: &mut Context<Self>) {
        (self.zoom, self.moved) = (1.0, Point::default());
        cx.notify();
    }

    fn zoom_by(&mut self, factor: f32, cx: &mut Context<Self>) {
        let zoom = (self.zoom * factor).clamp(LEAST, MOST);
        // What is in the middle stays there.
        let by = zoom / self.zoom;
        self.moved = Point { x: self.moved.x * by, y: self.moved.y * by };
        self.zoom = zoom;
        cx.notify();
    }

    fn zoom_button(&self, id: &'static str, icon: Lucide, name: &'static str, factor: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        icon_button(id, ButtonKind::Ghost, icon, name, ControlSize::Compact, cx, move |_, _, cx| {
            this.update(cx, |v, cx| v.zoom_by(factor, cx)).ok();
        })
    }
}

impl Viewer {
    /// Asks for the larger drawing when the window asks for another one, or while it has not come.
    fn ask(&mut self, room: f32, window_scale: f32, cx: &mut Context<Self>) {
        let width = ((room * window_scale * DETAIL / WIDTH_STEP).ceil() * WIDTH_STEP).min(DETAIL_SIDE);
        let scale = window_scale * ui_kit::scale() * DETAIL;
        let size = DiagramRoom { width: width as u32, height: DETAIL_SIDE as u32, scale };
        let look = look(cx);
        let key = self.store.read(cx).key(&self.source, look, size, true);
        if self.asked == Some(key) && self.larger.is_some() {
            return;
        }
        let (owner, source) = (self.owner, self.source.clone());
        match self.store.update(cx, |d, cx| d.want(owner, &source, look, key, true, cx)) {
            Drawing::Ready(picture) => (self.asked, self.larger) = (Some(key), Some((picture, window_scale * DETAIL))),
            _ => self.asked = Some(key),
        }
    }
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let surface = surface(window);
        let room = size(surface.width - ui_kit::px(2.0 * PAD), surface.height - ui_kit::px(CONTROL_H + 2.0 * PAD));
        if self.store.read(cx).generation() != self.generation {
            (self.source, self.larger) = (SharedString::default(), None);
            if let Some(lightbox) = self.lightbox.take() {
                window.defer(cx, move |window, cx| lightbox.close(window, cx));
            }
            return div().into_any_element();
        }
        self.ask(f32::from(room.width), window.scale_factor(), cx);
        let (picture, drawn_at) = self.larger.clone().unwrap_or_else(|| (self.picture.clone(), self.scale));
        let natural = picture.size(0);
        let (width, height) = (natural.width.0 as f32 / drawn_at, natural.height.0 as f32 / drawn_at);
        // Fitted in the room, never larger than its own size before the zoom.
        let fit = (f32::from(room.width) / width).min(f32::from(room.height) / height).min(1.0) * self.zoom;
        let image = img(ImageSource::Render(picture))
            .w(screen_px(width * fit))
            .h(screen_px(height * fit))
            .flex_none()
            .relative()
            .left(self.moved.x)
            .top(self.moved.y)
            .object_fit(ObjectFit::Contain);
        let lightbox = self.lightbox;
        let smaller = self.zoom_button("diagram-smaller", Lucide::ZoomOut, "Zoom out", 0.8, cx).into_any_element();
        let larger = self.zoom_button("diagram-larger", Lucide::ZoomIn, "Zoom in", 1.25, cx).into_any_element();
        let close = icon_button("diagram-close", ButtonKind::Ghost, Lucide::X, "Close", ControlSize::Compact, cx, move |_, window, cx| {
            if let Some(lightbox) = lightbox {
                lightbox.close(window, cx);
            }
        });
        let area = div()
            .id("diagram-area")
            .w(room.width)
            .h(room.height)
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .cursor_grab()
            .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                let turned = f32::from(event.delta.pixel_delta(window.line_height()).y);
                this.zoom_by((turned / 400.0).exp(), cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    if event.click_count == 2 {
                        this.back(cx);
                    } else {
                        this.held = Some(event.position);
                    }
                }),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.held = None))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let Some(from) = this.held.filter(|_| event.pressed_button == Some(MouseButton::Left)) else { return };
                this.moved = Point { x: this.moved.x + event.position.x - from.x, y: this.moved.y + event.position.y - from.y };
                this.held = Some(event.position);
                cx.notify();
            }))
            .child(image);
        v_flex()
            .id("diagram-viewer")
            .role(Role::Group)
            .aria_label("Diagram")
            .p(px(PAD))
            .child(h_flex().h(px(CONTROL_H)).gap_1().justify_end().items_center().child(smaller).child(larger).child(close))
            .child(area)
            .into_any_element()
    }
}
