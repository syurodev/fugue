//! Two windows with Quick Open share one search of the sessions that are not listed (FUG-692).

use std::time::Instant;

use fugue_store::{LinkState, SessionStore, WINDOW_IDS};
use gpui::{Entity, TestAppContext, VisualTestContext};
use gpui_component::Root;

use super::*;
use crate::frame::FrameInit;

fn window<'a>(store: &Entity<SessionStore>, id: &'static str, cx: &'a mut TestAppContext) -> (Entity<AppFrame>, &'a mut VisualTestContext) {
    let store = store.clone();
    let mut frame = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let init = FrameInit { launched: Instant::now(), store, starter: None, window_id: id, demo: false };
        let built = cx.new(|cx| AppFrame::new(init, window, cx));
        frame = Some(built.clone());
        Root::new(built, window, cx)
    });
    let frame = frame.unwrap();
    // No tree is ever read here, and a sidebar that waits for one spins for as long as it is drawn.
    frame.update(cx, |frame, cx| {
        frame.sidebar_open = false;
        cx.notify();
    });
    cx.run_until_parked();
    (frame, cx)
}

fn typed(frame: &Entity<AppFrame>, text: &str, cx: &mut VisualTestContext) {
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    cx.update(|window, cx| frame.update(cx, |frame, cx| frame.open_palette(Mode::QuickOpen, window, cx)));
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    cx.simulate_input(text);
    cx.run_until_parked();
}

fn searched(store: &Entity<SessionStore>, cx: &mut VisualTestContext) -> String {
    store.read_with(cx, |store, _| store.tree().search_text().to_owned())
}

#[gpui::test]
fn the_window_in_front_searches_for_its_own_text(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        crate::grid_keys::install(cx);
        fugue_module_session::install_composer(cx);
        install(cx);
    });
    let store = cx.new(SessionStore::unconnected);
    store.update(cx, |store, cx| {
        store.report_link(LinkState::Connected { host_version: "1".into() }, cx);
        store.report_vault("unlocked", cx);
    });
    let mut other = cx.clone();
    let (first, cx) = window(&store, WINDOW_IDS[0], cx);
    typed(&first, "alpha", cx);
    assert_eq!(searched(&store, cx), "alpha");
    let (second, second_cx) = window(&store, WINDOW_IDS[1], &mut other);
    typed(&second, "beta", second_cx);
    assert_eq!(searched(&store, second_cx), "beta");

    // The first window comes to the front and closes its Quick Open, which forgets the search.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert_eq!(searched(&store, cx), "alpha");
    cx.update(|window, cx| window.close_dialog(cx));
    cx.run_until_parked();
    assert_eq!(searched(&store, cx), "");
    second_cx.update(|window, _| window.activate_window());
    second_cx.run_until_parked();
    assert_eq!(searched(&store, second_cx), "beta");
}
