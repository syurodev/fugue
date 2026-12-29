//! A diagram block in a real layout (FUG-701): what it shows, and how high it is, does not depend on whether it is
//! near the window.

use std::sync::Arc;

use fugue_store::{install_diagrams, DiagramLook, DiagramRoom, DrawDiagram, DrawError, DrawnDiagram};
use gpui::prelude::*;
use gpui::{div, Bounds, Context, Pixels, TestAppContext, VisualTestContext, Window};
use ui_kit::screen_px;

/// Fails a source that says so; else gives a picture as large as the room, up to 200 by 100.
pub(crate) struct Fake;

impl DrawDiagram for Fake {
    fn draw(&self, source: &str, _: DiagramLook, room: DiagramRoom) -> Result<DrawnDiagram, DrawError> {
        if source.contains("broken") {
            return Err(DrawError { reason: "Line 1 has a statement it does not know.".into(), every_size: true });
        }
        let (width, height) = (room.width.min(200), room.height.min(100));
        Ok(DrawnDiagram { width, height, pixels: vec![255; (width * height * 4) as usize] })
    }
}

pub(crate) fn start(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        install_diagrams(Arc::new(Fake), cx);
    });
}

struct One {
    source: &'static str,
    top: f32,
}

impl Render for One {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let code = div().debug_selector(|| "code".into()).w_full().h(screen_px(900.0)).into_any_element();
        let hold = Arc::new(|_: &mut gpui::App| {});
        let block = super::block("one".into(), self.source.into(), div().into_any_element(), code, hold, window, cx);
        let card = div().absolute().top(screen_px(self.top)).w_full().debug_selector(|| "card".into()).child(block);
        div().relative().size_full().child(card)
    }
}

fn draw(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.executor().advance_clock(std::time::Duration::from_millis(200));
    }
    cx.run_until_parked();
}

fn card(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    let Some(bounds) = cx.debug_bounds("card") else { panic!("the block is not drawn") };
    bounds
}

#[gpui::test]
fn a_failed_block_that_goes_far_stays_on_the_code_side_at_the_same_height(cx: &mut TestAppContext) {
    start(cx);
    let (one, cx) = cx.add_window_view(|_, _| One { source: "broken", top: 0.0 });
    cx.simulate_resize(gpui::size(screen_px(700.0), screen_px(400.0)));
    draw(cx);
    let near = card(cx);
    assert!(cx.debug_bounds("code").is_some() && near.size.height > screen_px(900.0));
    one.update(cx, |one, cx| {
        one.top = -5000.0;
        cx.notify();
    });
    draw(cx);
    assert!(cx.debug_bounds("code").is_some(), "the code stays");
    assert_eq!(card(cx).size.height, near.size.height);
}

#[gpui::test]
fn a_far_block_keeps_its_height_and_nothing_in_it_moves(cx: &mut TestAppContext) {
    start(cx);
    let (one, cx) = cx.add_window_view(|_, _| One { source: "flowchart LR", top: 0.0 });
    cx.simulate_resize(gpui::size(screen_px(700.0), screen_px(400.0)));
    draw(cx);
    let near = card(cx);
    assert!(cx.debug_bounds("code").is_none(), "the picture shows");
    one.update(cx, |one, cx| {
        one.top = -5000.0;
        cx.notify();
    });
    draw(cx);
    assert!(cx.debug_bounds("diagram-still").is_some());
    assert!(cx.debug_bounds("diagram-skeleton").is_none(), "a moving skeleton far away draws frames for ever");
    assert_eq!(card(cx).size.height, near.size.height);
}
