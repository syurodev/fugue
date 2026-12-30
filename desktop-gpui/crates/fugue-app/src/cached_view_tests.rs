//! The frame draws the sidebar's tree and the slot bodies again only when they are told to (FUG-706): a change they
//! read must still show in the next frame. No full refresh here, which would draw everything whatever is cached.

use fugue_store::SessionStore;
use gpui::prelude::*;
use gpui::TestAppContext;

use crate::frame::{AppFrame, FrameInit};
use crate::sample_data;

#[gpui::test]
fn a_cached_tree_follows_the_store(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        cx.set_reduce_motion(true);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        crate::grid_keys::install(cx);
        fugue_module_session::install_composer(cx);
    });
    let store = cx.new(|cx| SessionStore::demo(sample_data::workspaces(), "", cx));
    let shown = store.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let init = FrameInit {
            launched: std::time::Instant::now(),
            store: shown,
            starter: None,
            window_id: fugue_store::WINDOW_IDS[0],
            demo: true,
        };
        let frame = cx.new(|cx| AppFrame::new(init, window, cx));
        gpui_component::Root::new(frame, window, cx)
    });
    cx.run_until_parked();
    let (workspace, under) = store.read_with(cx, |store, _| {
        let rows = store.tree().rows();
        (rows[0].key.clone(), rows[1].key.clone())
    });
    let selector: &'static str = Box::leak(format!("tree-row:{under}").into_boxed_str());
    assert!(cx.debug_bounds(selector).is_some_and(|row| row.size.height > gpui::Pixels::ZERO), "the row is not drawn");
    store.update(cx, |store, cx| store.tree_toggle(&workspace, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds(selector).is_none(), "the cached tree kept a row of a closed workspace");
}
