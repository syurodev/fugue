//! The view menu (FUG-693).

use fugue_store::SessionStore;

use super::*;

#[test]
fn the_button_names_what_differs_from_the_defaults() {
    assert_eq!(label_of(SidebarView::default()), "Sort and filter sessions");
    let view = SidebarView { order: SessionOrder::Name, recency: Recency::Week };
    assert_eq!(label_of(view), "Sorted by name, last 7 days");
}

/// A demo window whose tree holds for both a key just pressed in it and a pointer that moved over it.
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
    assert_eq!(held(&store, cx), 0, "the focus alone holds nothing");
    cx.simulate_keystrokes("down");
    draw(cx);
    assert_eq!(held(&store, cx), 1, "a key in the list does");
    move_over_the_list(cx);
    assert_eq!(held(&store, cx), 2);
    (store, frame, cx)
}

fn draw(cx: &mut gpui::VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

/// A row of the sidebar, in the window's own pixels.
fn move_over_the_list(cx: &mut gpui::VisualTestContext) {
    cx.simulate_mouse_move(gpui::point(ui_kit::screen_px(150.0), ui_kit::screen_px(200.0)), None, gpui::Modifiers::none());
    draw(cx);
}

fn wait(seconds: u64, cx: &mut gpui::VisualTestContext) {
    cx.executor().advance_clock(std::time::Duration::from_secs(seconds));
    draw(cx);
}

fn held(store: &gpui::Entity<SessionStore>, cx: &mut gpui::VisualTestContext) -> usize {
    store.read_with(cx, |store, _| store.tree().holders())
}

/// The keyboard holds the order for a few seconds after its last key, the pointer while it is over the list and has
/// moved of late, also while keys are pressed elsewhere; a sidebar put away lets it go.
#[gpui::test]
fn the_tree_tells_the_store_when_the_pointer_and_the_keyboard_are_at_work_in_it(cx: &mut gpui::TestAppContext) {
    let (store, frame, cx) = held_window(cx);
    cx.update(|window, cx| window.blur(cx));
    draw(cx);
    assert_eq!(held(&store, cx), 1, "the keyboard left, the pointer is still over it");
    // A key pressed with the focus elsewhere does not take the pointer off the list.
    cx.simulate_keystrokes("a");
    draw(cx);
    assert_eq!(held(&store, cx), 1);
    wait(61, cx);
    assert_eq!(held(&store, cx), 0, "a pointer that rests holds no more");
    move_over_the_list(cx);
    assert_eq!(held(&store, cx), 1);
    frame.update(cx, |frame, cx| frame.toggle_sidebar(cx));
    draw(cx);
    assert_eq!(held(&store, cx), 0);
}

#[gpui::test]
fn the_keyboard_lets_go_a_few_seconds_after_its_last_key(cx: &mut gpui::TestAppContext) {
    let (store, _frame, cx) = held_window(cx);
    wait(4, cx);
    assert_eq!(held(&store, cx), 2);
    wait(2, cx);
    assert_eq!(held(&store, cx), 1, "the pointer's lasts longer");
}

/// Opens the menu with its button and presses `keys` in it.
fn pick(keys: &str, cx: &mut gpui::VisualTestContext) {
    let button = gpui::point(ui_kit::screen_px(248.0), ui_kit::screen_px(56.0));
    cx.simulate_click(button, gpui::Modifiers::none());
    draw(cx);
    cx.simulate_keystrokes(keys);
    draw(cx);
}

#[gpui::test]
fn every_item_of_the_menu_and_reset_take_the_view_they_name(cx: &mut gpui::TestAppContext) {
    let (store, _frame, cx) = held_window(cx);
    let view = |cx: &mut gpui::VisualTestContext| store.read_with(cx, |store, _| store.tree().view());
    let under = |order, recency| SidebarView { order, recency };
    for (at, order) in SessionOrder::ALL.into_iter().enumerate().rev() {
        // Down to "Sort by", right into it, down to the choice.
        pick(&format!("down right{} enter", " down".repeat(at)), cx);
        assert_eq!(view(cx), under(order, Recency::All), "{order:?}");
    }
    for (at, recency) in Recency::ALL.into_iter().enumerate().rev() {
        pick(&format!("down down right{} enter", " down".repeat(at)), cx);
        assert_eq!(view(cx), under(SessionOrder::Created, recency), "{recency:?}");
    }
    pick("down right down enter", cx);
    pick("down down right down enter", cx);
    assert_eq!(view(cx), under(SessionOrder::ALL[1], Recency::ALL[1]));
    pick("down down down enter", cx);
    assert_eq!(view(cx), SidebarView::default(), "Reset");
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
