//! FUG-712: a run's row, of the card and of a slot's list, opens here, and in a slot of its own by Ctrl+press (Cmd on
//! macOS) or by its button, from the keyboard too.

use std::cell::RefCell;
use std::rc::Rc;

use fugue_store::{ApprovalsStore, SessionStore, SubagentsStore, Transcript};
use gpui::prelude::*;
use gpui::{point, Modifiers, TestAppContext, VisualTestContext};
use gpui_component::Root;
use ui_kit::screen_px;

use crate::{SubagentCard, SubagentsSlotView};

const SESSION: &str = "s";

/// What was asked for: the run, and whether in a new slot.
type Asked = Rc<RefCell<Vec<(Option<String>, bool)>>>;

fn setup(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        crate::install_composer(cx);
    });
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

/// A key pressed and let go: GPUI clicks on the release of Enter.
fn press(key: &'static str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(key);
    let keystroke = gpui::Keystroke::parse(key).unwrap_or_else(|_| panic!("not a key"));
    cx.update(|window, cx| {
        window.dispatch_event(gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }), cx);
    });
    draw(cx);
}

fn click(selector: &'static str, left: f32, modifiers: Modifiers, cx: &mut VisualTestContext) {
    let at = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is not drawn")).center();
    cx.simulate_click(at - point(screen_px(left), screen_px(0.0)), modifiers);
    draw(cx);
}

fn list(cx: &mut TestAppContext) -> (Asked, &mut VisualTestContext) {
    setup(cx);
    let asked = Asked::default();
    let told = asked.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let transcript = cx.new(|cx| Transcript::demo_host_rows(SESSION, cx));
        let store = cx.new(|cx| SubagentsStore::demo(SESSION.into(), cx));
        let approvals = cx.new(|_| ApprovalsStore::new(None));
        let pick = move |run: String, apart: bool, _: &mut gpui::App| told.borrow_mut().push((Some(run), apart));
        let open = std::sync::Arc::new(|_, _: &mut gpui::App| {});
        Root::new(cx.new(|cx| SubagentsSlotView::new(store, transcript, approvals, |_, _| {}, open, pick, cx)), window, cx)
    });
    cx.simulate_resize(gpui::size(screen_px(700.0), screen_px(600.0)));
    draw(cx);
    (asked, cx)
}

fn secondary(cx: &mut VisualTestContext) -> Modifiers {
    cx.update(|_, cx| Modifiers::secondary_key(cx))
}

fn run(id: &str, apart: bool) -> (Option<String>, bool) {
    (Some(id.to_owned()), apart)
}

#[gpui::test]
fn a_row_of_the_list_opens_here_or_apart(cx: &mut TestAppContext) {
    let (asked, cx) = list(cx);
    click("subagent-row-0", 0.0, Modifiers::default(), cx);
    let held = secondary(cx);
    click("subagent-row-0", 0.0, held, cx);
    // The button is a press of its own, and not the row's too.
    click("subagent-new-slot-0", 0.0, Modifiers::default(), cx);
    let first = asked.borrow()[0].0.clone().unwrap_or_default();
    assert_eq!(*asked.borrow(), [run(&first, false), run(&first, true), run(&first, true)]);
}

#[gpui::test]
fn the_new_slot_button_of_a_list_row_is_reached_by_the_keyboard(cx: &mut TestAppContext) {
    let (asked, cx) = list(cx);
    cx.update(|window, cx| window.focus_next(cx));
    draw(cx);
    press("enter", cx);
    press("tab", cx);
    press("enter", cx);
    let asked = asked.borrow();
    assert_eq!(asked.iter().map(|(_, apart)| *apart).collect::<Vec<_>>(), [false, true]);
    assert_eq!(asked[0].0, asked[1].0, "the button of the same row");
}

/// The button shows for the row the keyboard is on, and not because the slot or the card around it has the focus.
#[gpui::test]
fn a_list_row_shows_its_button_only_while_the_keyboard_is_on_it(cx: &mut TestAppContext) {
    let (_, cx) = list(cx);
    assert!(cx.debug_bounds("new-slot-lit").is_none());
    cx.update(|window, cx| window.focus_next(cx));
    draw(cx);
    let lit = cx.debug_bounds("new-slot-lit").unwrap_or_else(|| panic!("not on the row the keyboard is on"));
    let button = cx.debug_bounds("subagent-new-slot-0").unwrap_or_else(|| panic!("no button"));
    assert!(button.contains(&lit.center()));
    press("tab", cx);
    assert!(cx.debug_bounds("new-slot-lit").is_some(), "the button is part of its row");
}

/// A drawn card and what was asked of it.
fn card(cx: &mut TestAppContext) -> (Asked, gpui::Entity<SubagentCard>, &mut VisualTestContext) {
    setup(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    let asked = Asked::default();
    let (told, mut shown) = (asked.clone(), None);
    let (_, cx) = cx.add_window_view(|window, cx| {
        let store = cx.new(|cx| SubagentsStore::demo(SESSION.into(), cx));
        let sessions = cx.new(|cx| SessionStore::demo(Vec::new(), "", cx));
        let open = move |run: Option<String>, apart: bool, _: &mut gpui::App| told.borrow_mut().push((run, apart));
        let card = cx.new(|cx| SubagentCard::new(store, sessions, SESSION.into(), open, cx.focus_handle(), window, cx));
        shown = Some(card.clone());
        Root::new(card, window, cx)
    });
    cx.simulate_resize(gpui::size(screen_px(700.0), screen_px(600.0)));
    (asked, shown.unwrap_or_else(|| panic!("no card")), cx)
}

/// The card closes as a row is taken: it is opened for each press.
fn open(card: &gpui::Entity<SubagentCard>, cx: &mut VisualTestContext) {
    draw(cx);
    cx.update(|window, cx| {
        window.focus(&card.read(cx).shell.anchor_focus().clone(), cx);
    });
    draw(cx);
    press("enter", cx);
}

#[gpui::test]
fn a_row_of_the_card_opens_in_its_slot_or_apart(cx: &mut TestAppContext) {
    let (asked, card, cx) = card(cx);
    // The button is at the row's end: the row is pressed well left of it.
    let held = secondary(cx);
    for (left, modifiers) in [(100.0, Modifiers::default()), (100.0, held), (0.0, Modifiers::default())] {
        open(&card, cx);
        click("card-new-slot-0", left, modifiers, cx);
    }
    open(&card, cx);
    assert!(cx.debug_bounds("new-slot-lit").is_none(), "the card has the focus, no row has");
    press("down", cx);
    assert!(cx.debug_bounds("new-slot-lit").is_some());
    press("tab", cx);
    press("enter", cx);
    let asked = asked.borrow();
    let apart: Vec<bool> = asked.iter().map(|(_, apart)| *apart).collect();
    assert_eq!(apart, [false, true, true, true], "{asked:?}");
    assert!(asked.iter().all(|(run, _)| *run == asked[0].0 && run.is_some()), "{asked:?}");
}

/// The focus of a list row stays with its run when a new one arrives above it.
#[gpui::test]
fn the_keyboard_stays_on_its_run_when_a_new_one_arrives(cx: &mut TestAppContext) {
    setup(cx);
    let asked = Asked::default();
    let (told, mut shown) = (asked.clone(), None);
    let (_, cx) = cx.add_window_view(|window, cx| {
        let transcript = cx.new(|cx| Transcript::demo_host_rows(SESSION, cx));
        let store = cx.new(|cx| SubagentsStore::demo(SESSION.into(), cx));
        shown = Some(store.clone());
        let approvals = cx.new(|_| ApprovalsStore::new(None));
        let pick = move |run: String, apart: bool, _: &mut gpui::App| told.borrow_mut().push((Some(run), apart));
        let open = std::sync::Arc::new(|_, _: &mut gpui::App| {});
        Root::new(cx.new(|cx| SubagentsSlotView::new(store, transcript, approvals, |_, _| {}, open, pick, cx)), window, cx)
    });
    cx.simulate_resize(gpui::size(screen_px(700.0), screen_px(600.0)));
    draw(cx);
    let store = shown.unwrap_or_else(|| panic!("no store"));
    cx.update(|window, cx| window.focus_next(cx));
    draw(cx);
    press("enter", cx);
    let mut list = store.read_with(cx, |store, _| store.state().list().clone());
    let mut newer = list.runs[0].clone();
    newer.id = "newer".into();
    list.runs.insert(0, newer);
    store.update(cx, |store, cx| store.seed(SESSION, list, false, Default::default(), cx));
    draw(cx);
    press("enter", cx);
    let asked = asked.borrow();
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert_eq!(asked[0], asked[1]);
}

/// The button of a card's row is part of the row: the arrows go on from it, and the row stays lit.
#[gpui::test]
fn the_arrows_go_on_from_the_button_of_a_card_row(cx: &mut TestAppContext) {
    let (asked, card, cx) = card(cx);
    open(&card, cx);
    press("down", cx);
    press("tab", cx);
    assert!(cx.debug_bounds("new-slot-lit").is_some(), "the row is still the one");
    press("down", cx);
    press("enter", cx);
    let second = asked.borrow().last().cloned();
    open(&card, cx);
    press("down", cx);
    press("enter", cx);
    assert_ne!(second, asked.borrow().last().cloned(), "down from the first row's button is the second row");
}

/// The line that stands for the rest of the runs opens the list, and offers no slot of its own.
#[gpui::test]
fn the_more_line_of_the_card_offers_no_new_slot(cx: &mut TestAppContext) {
    let (_, card, cx) = card(cx);
    let store = card.read_with(cx, |card, _| card.store.clone());
    let mut list = store.read_with(cx, |store, _| store.state().list().clone());
    let one = list.runs[0].clone();
    let named = |n: usize| {
        let mut run = one.clone();
        run.id = format!("r{n}");
        run
    };
    list.runs = (0..60).map(named).collect();
    list.total = 60;
    store.update(cx, |store, cx| store.seed(SESSION, list, false, Default::default(), cx));
    open(&card, cx);
    press("down", cx);
    press("end", cx);
    assert!(cx.debug_bounds("card-new-slot-49").is_some(), "the last run is in view");
    assert!(cx.debug_bounds("card-new-slot-50").is_none());
    assert!(cx.debug_bounds("new-slot-lit").is_none(), "the line has no button to light");
}

#[gpui::test]
fn a_run_that_did_not_load_has_a_retry(cx: &mut TestAppContext) {
    setup(cx);
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let transcript = cx.new(|cx| Transcript::demo_host_rows(SESSION, cx));
        let store = cx.new(|cx| SubagentsStore::demo(SESSION.into(), cx));
        shown = Some(store.clone());
        let approvals = cx.new(|_| ApprovalsStore::new(None));
        let open = std::sync::Arc::new(|_, _: &mut gpui::App| {});
        let view = |cx: &mut gpui::Context<SubagentsSlotView>| {
            SubagentsSlotView::new(store, transcript, approvals, |_, _| {}, open, |_, _, _| {}, cx)
        };
        Root::new(cx.new(view), window, cx)
    });
    cx.simulate_resize(gpui::size(screen_px(700.0), screen_px(600.0)));
    let store = shown.unwrap_or_else(|| panic!("no store"));
    store.update(cx, |store, cx| {
        store.open_run("demo-sub-1".into(), cx);
        store.fail_rows(cx);
    });
    draw(cx);
    click("subagent-retry", 0.0, Modifiers::default(), cx);
    assert_eq!(store.update(cx, |store, _| store.take_sent()).len(), 1);
}
