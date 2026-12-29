//! The zoom view's larger drawing follows the window (FUG-701).

use fugue_store::{diagrams, DiagramRoom, Drawing};
use gpui::prelude::*;
use gpui::TestAppContext;

use super::{shown_fit, Viewer};
use crate::diagram_view::look;
use crate::diagram_view::tests::start;

#[gpui::test]
fn another_room_takes_another_drawing(cx: &mut TestAppContext) {
    start(cx);
    let store = cx.update(|cx| diagrams(cx));
    let Some(store) = store else { panic!("nothing draws diagrams") };
    let ask = |cx: &mut gpui::App| {
        let look = look(cx);
        let room = DiagramRoom { width: 64, height: 64, scale: 1.0, least: 0.0 };
        store.update(cx, |d, cx| d.want(1, &"flowchart LR".into(), look, d.key("flowchart LR", look, room, false), true, cx))
    };
    cx.update(ask);
    cx.run_until_parked();
    let Drawing::Ready(block) = cx.update(ask) else { panic!("the block's picture was not drawn") };
    let viewer = cx.update(|cx| cx.new(|cx| Viewer::new(store.clone(), "flowchart LR".into(), block, cx)));
    let mut widths = Vec::new();
    for room in [40.0, 90.0] {
        viewer.update(cx, |v, cx| v.ask(room, 1.0, cx));
        cx.run_until_parked();
        viewer.update(cx, |v, cx| v.ask(room, 1.0, cx));
        widths.push(viewer.read_with(cx, |v, _| v.larger.as_ref().map(|(_, picture)| picture.image.size(0).width.0)));
    }
    assert_eq!(widths, [Some(128), Some(192)]);
}

#[test]
fn a_small_diagram_opens_at_twice_its_size_and_a_large_one_whole() {
    assert_eq!(shown_fit(100.0, 50.0, 1000.0, 800.0), 2.0);
    // Also a wide one, whose sharp picture has fewer pixels than that: by its own size, not by the picture's.
    assert_eq!(shown_fit(4000.0, 100.0, 2000.0, 800.0), 0.5);
    assert_eq!(shown_fit(900.0, 100.0, 2000.0, 800.0), 2.0);
}
