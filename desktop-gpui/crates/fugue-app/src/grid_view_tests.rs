//! The width a slot's header is told it has.

use std::time::Instant;

use fugue_store::{SessionStore, Split};
use gpui::{size, TestAppContext, Tiling};
use gpui_component::Root;

use super::*;
use crate::frame::FrameInit;
use crate::{grid_keys, sample_data};

#[test]
fn client_decorations_take_the_shadow_and_a_border_on_each_untiled_side() {
    let shadow = Edges { left: ui_kit::screen_px(20.0), right: ui_kit::screen_px(20.0), ..Edges::default() };
    assert_eq!(frame_width(Decorations::Client { tiling: Tiling::default() }, shadow), 42.0);
    let left = Tiling { left: true, ..Tiling::default() };
    let one_side = Edges { right: ui_kit::screen_px(20.0), ..Edges::default() };
    assert_eq!(frame_width(Decorations::Client { tiling: left }, one_side), 21.0);
    assert_eq!(frame_width(Decorations::Server, Edges::default()), 0.0);
}

#[gpui::test]
fn the_width_at_rest_is_the_one_the_movement_of_the_grid_ends_at(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        grid_keys::install(cx);
        fugue_module_session::install_composer(cx);
    });
    let mut frame = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let store = cx.new(|cx| SessionStore::demo(sample_data::workspaces(), sample_data::ACTIVE_SESSION_ID, cx));
        let init = FrameInit { launched: Instant::now(), store, starter: None, window_id: "main", demo: true };
        let built = cx.new(|cx| AppFrame::new(init, window, cx));
        frame = Some(built.clone());
        Root::new(built, window, cx)
    });
    let frame = frame.unwrap();
    frame.update(cx, |frame, cx| {
        frame.split_slot(frame.grid.active(), Split::Right, cx);
        frame.split_slot(frame.grid.active(), Split::Right, cx);
    });
    for (width, sidebar) in [(960.0, true), (960.0, false), (1600.0, true)] {
        cx.simulate_resize(size(ui_kit::screen_px(width), ui_kit::screen_px(600.0)));
        frame.update(cx, |frame, cx| {
            frame.sidebar_open = sidebar;
            cx.notify();
        });
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        frame.update_in(cx, |frame, window, _| {
            let stand = frame.stand(window);
            assert_eq!(stand.rects.len(), 3);
            for (id, rect) in stand.rects {
                let rest = frame.resting_width(id, window);
                // The movement's rectangles stand on whole device pixels.
                assert!((rest - rect.w).abs() <= 1.0, "{width} {sidebar}: {rest} at rest, {} moving", rect.w);
            }
        });
    }
}
