//! The view menu (FUG-693).

use fugue_store::SessionStore;

use super::*;

#[test]
fn the_button_names_what_differs_from_the_defaults() {
    assert_eq!(label_of(SidebarView::default()), "Sort and filter sessions");
    let view = SidebarView { order: SessionOrder::Name, recency: Recency::Week };
    assert_eq!(label_of(view), "Sorted by name, last 7 days");
}

/// A demo window whose tree has both the keyboard and the pointer, and what counts the holds.
fn held_window(cx: &mut gpui::TestAppContext) -> (gpui::Entity<SessionStore>, gpui::Entity<AppFrame>, &mut gpui::VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        // Nothing slides: the tree is where it is at once.
        cx.set_reduce_motion(true);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        crate::grid_keys::install(cx);
        fugue_module_session::install_composer(cx);
    });
    let store = cx.new(|cx| SessionStore::demo(crate::sample_data::workspaces(), "", cx));
    let mut frame = None;
    let shown = store.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let init = crate::frame::FrameInit {
            launched: std::time::Instant::now(),
            store: shown,
            starter: None,
            window_id: fugue_store::WINDOW_IDS[0],
            demo: true,
        };
        let built = cx.new(|cx| AppFrame::new(init, window, cx));
        frame = Some(built.clone());
        gpui_component::Root::new(built, window, cx)
    });
    let frame = frame.unwrap();
    cx.update(|window, _| window.activate_window());
    draw(cx);
    cx.update(|window, cx| window.blur(cx));
    draw(cx);
    assert_eq!(held(&store, cx), 0);

    let tree_focus = frame.read_with(cx, |frame, cx| frame.tree.read(cx).focus_handle().clone());
    cx.update(|window, cx| window.focus(&tree_focus, cx));
    draw(cx);
    assert_eq!(held(&store, cx), 1);
    // A row of the sidebar, in the window's own pixels.
    cx.simulate_mouse_move(gpui::point(ui_kit::screen_px(150.0), ui_kit::screen_px(200.0)), None, gpui::Modifiers::none());
    draw(cx);
    assert_eq!(held(&store, cx), 2);
    (store, frame, cx)
}

fn draw(cx: &mut gpui::VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

fn held(store: &gpui::Entity<SessionStore>, cx: &mut gpui::VisualTestContext) -> usize {
    store.read_with(cx, |store, _| store.tree().holders())
}

/// The keyboard in the tree and the pointer over it hold the order; a sidebar put away lets the pointer go.
#[gpui::test]
fn the_tree_tells_the_store_when_the_pointer_and_the_keyboard_are_in_it(cx: &mut gpui::TestAppContext) {
    let (store, frame, cx) = held_window(cx);
    cx.update(|window, cx| window.blur(cx));
    draw(cx);
    assert_eq!(held(&store, cx), 1, "the pointer is still over it");
    frame.update(cx, |frame, cx| frame.toggle_sidebar(cx));
    draw(cx);
    assert_eq!(held(&store, cx), 0);
}

#[gpui::test]
fn a_window_that_closes_takes_its_hold_with_it(cx: &mut gpui::TestAppContext) {
    let (store, frame, cx) = held_window(cx);
    drop(frame);
    let app = cx.cx.clone();
    cx.update(|window, _| window.remove_window());
    app.run_until_parked();
    assert_eq!(app.read(|cx| store.read(cx).tree().holders()), 0);
}
