//! A diagram block in a real layout (FUG-701): what it shows, and how high it is, does not depend on whether it is
//! near the window.

use std::sync::Arc;

use fugue_store::{diagrams, install_diagrams, DiagramLook, DiagramRoom, DrawDiagram, DrawError, DrawnDiagram};
use gpui::prelude::*;
use gpui::{div, Bounds, Context, Pixels, TestAppContext, VisualTestContext, Window};
use ui_kit::screen_px;

use crate::diagram_block::Block;

/// Fails a source that says so; else gives a picture as large as the room, up to 200 by 100.
pub(crate) struct Fake;

impl DrawDiagram for Fake {
    fn draw(&self, source: &str, _: DiagramLook, room: DiagramRoom) -> Result<DrawnDiagram, DrawError> {
        if source.contains("broken") {
            return Err(DrawError { reason: "Line 1 has a statement it does not know.".into(), every_size: true });
        }
        let (width, height) = (room.width.min(200), room.height.min(100));
        Ok(DrawnDiagram { width, height, own: (width as f32, height as f32), pixels: vec![255; (width * height * 4) as usize] })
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

#[gpui::test]
fn a_height_is_remembered_for_the_width_it_had(cx: &mut TestAppContext) {
    start(cx);
    cx.update(|cx| {
        let Some(store) = diagrams(cx) else { panic!("nothing draws diagrams") };
        store.update(cx, |d, _| d.keep_height("flowchart LR", 10, 100.0));
        assert_eq!(store.read(cx).height("flowchart LR", 10), Some(100.0));
        assert_eq!(store.read(cx).height("flowchart LR", 6), None);
    });
}

#[gpui::test]
fn a_block_waits_for_its_skeleton_again_after_a_lock(cx: &mut TestAppContext) {
    start(cx);
    let store = cx.update(|cx| diagrams(cx));
    let Some(store) = store else { panic!("nothing draws diagrams") };
    let block = cx.update(|cx| cx.new(|cx| Block::new(&store, cx)));
    let ask = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let look = super::look(cx);
            block.update(cx, |block, cx| {
                (block.width, block.place.near) = (Some(screen_px(400.0)), true);
                block.ask(&"flowchart LR".into(), look, 1.0, &store, cx);
            });
        });
        cx.executor().advance_clock(std::time::Duration::from_millis(200));
        cx.run_until_parked();
        cx.update(|cx| block.read(cx).waited)
    };
    assert!(ask(cx));
    store.update(cx, |d, cx| d.lock(cx));
    cx.run_until_parked();
    assert!(ask(cx), "no timer was started again");
}

/// Asks, while it is drawn, for what releases what the block `1` holds.
struct Asks(bool);

impl Render for Asks {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(store) = diagrams(cx) else { panic!("nothing draws diagrams") };
        // Read in every frame, as a block reads it: it is what makes GPUI drop a notify of it while a frame is drawn.
        let _ = store.read(cx).freed();
        if self.0 {
            let look = super::look(cx);
            let key = store.read(cx).key("broken", look, ROOM, false);
            store.update(cx, |d, cx| d.want(1, &"broken".into(), look, key, true, cx));
        }
        div()
    }
}

const ROOM: DiagramRoom = DiagramRoom { width: 64, height: 64, scale: 1.0, least: 0.0 };

#[gpui::test]
fn room_freed_while_blocks_are_drawn_is_told(cx: &mut TestAppContext) {
    start(cx);
    let store = cx.update(|cx| diagrams(cx));
    let Some(store) = store else { panic!("nothing draws diagrams") };
    // The block 1 holds a picture, and one source is known to fail.
    for (owner, source) in [(1, "flowchart LR"), (2, "broken")] {
        for _ in 0..2 {
            cx.update(|cx| {
                let look = super::look(cx);
                let key = store.read(cx).key(source, look, ROOM, false);
                store.update(cx, |d, cx| d.want(owner, &source.into(), look, key, true, cx));
            });
            cx.run_until_parked();
        }
    }
    let told = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = told.clone();
    let _watch = cx.update(|cx| cx.observe(&store, move |_, _| count.set(count.get() + 1)));
    let (asks, cx) = cx.add_window_view(|_, _| Asks(false));
    draw(cx);
    assert_eq!(told.get(), 0);
    asks.update(cx, |asks, cx| {
        asks.0 = true;
        cx.notify();
    });
    draw(cx);
    assert_eq!(told.get(), 1);
}

#[gpui::test]
fn a_picture_that_has_grown_is_laid_out_once_more(cx: &mut TestAppContext) {
    start(cx);
    let Some(store) = cx.update(|cx| diagrams(cx)) else { panic!("nothing draws diagrams") };
    let block = cx.update(|cx| cx.new(|cx| Block::new(&store, cx)));
    let ask = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let look = super::look(cx);
            block.update(cx, |block, cx| {
                (block.width, block.place.near, block.place.seen) = (Some(screen_px(400.0)), true, true);
                block.skeleton = Some(80.0);
                block.ask(&"flowchart LR".into(), look, 1.0, &store, cx);
            });
        });
        cx.run_until_parked();
    };
    ask(cx);
    ask(cx);
    assert!(cx.update(|cx| block.read(cx).growing.is_some()), "it grows out of its skeleton");
    cx.executor().advance_clock(ui_kit::HEIGHT_TIME);
    cx.run_until_parked();
    assert!(cx.update(|cx| block.read(cx).growing.is_none()));
}

#[gpui::test]
fn a_block_shown_without_motion_has_nothing_left_to_grow(cx: &mut TestAppContext) {
    start(cx);
    let Some(store) = cx.update(|cx| diagrams(cx)) else { panic!("nothing draws diagrams") };
    let block = cx.update(|cx| cx.new(|cx| Block::new(&store, cx)));
    block.update(cx, |block, _| block.growing = Some(80.0));
    assert_eq!(cx.update(|cx| super::grows_from(&block, true, cx)), Some(80.0));
    assert_eq!(cx.update(|cx| super::grows_from(&block, false, cx)), None);
    assert_eq!(cx.update(|cx| super::grows_from(&block, true, cx)), None, "it grew after it was shown at its height");
}
