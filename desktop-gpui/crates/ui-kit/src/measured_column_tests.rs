use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{div, point, Context, Modifiers, MouseButton, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, Window};

use super::*;

const PIECES: usize = 60;

/// Sixty boxes of 100 px, far from what their lines would have them guessed at.
struct Host {
    state: ColumnState,
    width: f32,
    frames: usize,
    /// The height of each piece that is not 100 px.
    own: Rc<Cell<(usize, f32)>>,
    /// The piece that says it is not read.
    unread: Rc<Cell<Option<usize>>>,
    height: f32,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.frames += 1;
        let (other, tall) = self.own.get();
        let unread = self.unread.get();
        let draw = Rc::new(move |at: usize, _: &mut Window, cx: &mut gpui::App| {
            if unread == Some(at) {
                mark_unread(cx);
            }
            div().w_full().h(crate::screen_px(if at == other { tall } else { 100.0 })).into_any_element()
        });
        let column = measured_column(self.state.clone(), draw, Rc::new(|_: &mut gpui::App| {}));
        div().w(crate::screen_px(self.width)).h(crate::screen_px(self.height)).child(column)
    }
}

fn open(cx: &mut TestAppContext) -> (gpui::Entity<Host>, ColumnState, &mut VisualTestContext) {
    let state = ColumnState::new(Duration::ZERO);
    state.set_items((0..PIECES).map(|n| Item { key: n.to_string().into(), lines: 1 }).collect());
    let held = state.clone();
    let (host, cx) = cx.add_window_view(|_, _| Host {
        state: held,
        width: 400.0,
        frames: 0,
        own: Rc::new(Cell::new((0, 100.0))),
        unread: Rc::default(),
        height: 300.0,
    });
    (host, state, cx)
}

/// One frame more, and whatever it asked for.
fn frame(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        window.simulate_next_frame(cx);
    });
    cx.run_until_parked();
}

fn settle(cx: &mut VisualTestContext, state: &ColumnState) {
    for _ in 0..200 {
        if state.pending() == 0 {
            break;
        }
        frame(cx);
    }
    assert_eq!(state.pending(), 0);
}

fn screen_top(state: &ColumnState, at: usize) -> Pixels {
    state.drawn().into_iter().find(|piece| piece.0 == at).map(|piece| piece.1).unwrap()
}

#[gpui::test]
fn only_what_is_near_the_screen_is_drawn_and_the_rest_is_measured_slowly(cx: &mut TestAppContext) {
    let (_, state, cx) = open(cx);
    assert!(state.drawn().len() < 8, "{}", state.drawn().len());
    assert!(state.pending() > PIECES / 2, "not all at once");
    settle(cx, &state);
    assert_eq!(state.content_size().height, crate::screen_px(100.0 * PIECES as f32));
}

#[gpui::test]
fn the_piece_read_stays_put_while_those_above_get_their_height(cx: &mut TestAppContext) {
    let (host, state, cx) = open(cx);
    state.go_to(30, 0.5);
    host.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    let at = screen_top(&state, 30);
    assert_eq!(state.place(), Some((30, 0.5)));
    settle(cx, &state);
    assert_eq!((screen_top(&state, 30), state.place()), (at, Some((30, 0.5))));
}

#[gpui::test]
fn once_measured_no_more_frames_are_asked_for(cx: &mut TestAppContext) {
    let (host, state, cx) = open(cx);
    settle(cx, &state);
    frame(cx);
    let frames = host.read_with(cx, |host, _| host.frames);
    cx.update(|window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
    assert_eq!(host.read_with(cx, |host, _| host.frames), frames);
}

#[gpui::test]
fn another_width_keeps_the_heights_until_they_are_measured_again(cx: &mut TestAppContext) {
    let (host, state, cx) = open(cx);
    settle(cx, &state);
    state.go_to(20, 0.0);
    host.update(cx, |host, cx| {
        host.width = 300.0;
        cx.notify();
    });
    cx.run_until_parked();
    // Only what is drawn is measured in the frame of the change.
    assert_eq!(state.pending(), PIECES - state.drawn().len());
    assert_eq!(state.content_size().height, crate::screen_px(100.0 * PIECES as f32));
    settle(cx, &state);
    assert_eq!(state.top().0, 20);
}

#[gpui::test]
fn the_pieces_a_selection_runs_over_stay_drawn(cx: &mut TestAppContext) {
    let (_, state, cx) = open(cx);
    let at = point(crate::screen_px(10.0), screen_top(&state, 1) + crate::screen_px(5.0));
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
    let wheel = |cx: &mut VisualTestContext, by: f32| {
        let delta = ScrollDelta::Pixels(point(Pixels::ZERO, crate::screen_px(by)));
        cx.simulate_event(ScrollEvent { position: at, delta, ..Default::default() });
    };
    wheel(cx, -2000.0);
    assert_eq!(state.top().0, 20);
    assert!(state.drawn().iter().any(|piece| piece.0 == 1), "where the press was");
    assert!(!state.drawn().iter().any(|piece| piece.0 == 10), "{:?}", state.drawn().iter().map(|piece| piece.0).collect::<Vec<_>>());
    let to = point(crate::screen_px(10.0), screen_top(&state, 22) + crate::screen_px(5.0));
    cx.simulate_mouse_down(to, MouseButton::Left, Modifiers::shift());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::shift());
    wheel(cx, -100.0);
    let drawn: Vec<usize> = state.drawn().iter().map(|piece| piece.0).collect();
    assert!((1..=22).all(|at| drawn.contains(&at)), "{drawn:?}");
    // A press outside the column drops them.
    cx.simulate_click(point(crate::screen_px(10.0), crate::screen_px(500.0)), Modifiers::default());
    wheel(cx, -100.0);
    assert!(state.drawn().len() < 8, "{}", state.drawn().len());
    cx.simulate_mouse_down(to, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_down(to, MouseButton::Left, Modifiers::shift());
    // A new press elsewhere lets them go.
    let elsewhere = point(crate::screen_px(10.0), crate::screen_px(150.0));
    cx.simulate_click(elsewhere, Modifiers::default());
    wheel(cx, -100.0);
    assert!(state.drawn().len() < 8, "{}", state.drawn().len());
}

fn set_height(host: &gpui::Entity<Host>, cx: &mut VisualTestContext, at: usize, height: f32) {
    host.update(cx, |host, cx| {
        host.own.set((at, height));
        cx.notify();
    });
    cx.run_until_parked();
}

#[gpui::test]
fn a_change_of_height_in_the_top_piece_moves_nothing_above_it(cx: &mut TestAppContext) {
    let (host, state, cx) = open(cx);
    settle(cx, &state);
    state.go_to(20, 0.5);
    set_height(&host, cx, 20, 100.0);
    set_height(&host, cx, 20, 300.0);
    assert_eq!(state.top(), (20, crate::screen_px(50.0)));
}

#[gpui::test]
fn a_piece_not_read_gives_no_height_and_takes_no_aim(cx: &mut TestAppContext) {
    let (host, state, cx) = open(cx);
    settle(cx, &state);
    let total = state.content_size().height;
    host.update(cx, |host, _| host.unread.set(Some(20)));
    state.go_to(20, 0.5);
    set_height(&host, cx, 20, 30.0);
    assert_eq!((state.place(), state.content_size().height), (None, total), "no place and no height of it");
    host.update(cx, |host, _| host.unread.set(None));
    set_height(&host, cx, 20, 900.0);
    assert_eq!(state.place(), Some((20, 0.5)));
    // Read, every height counts, a shorter one too.
    set_height(&host, cx, 20, 40.0);
    assert_eq!(state.content_size().height, total - crate::screen_px(60.0));
}

#[gpui::test]
fn a_new_text_of_the_piece_read_keeps_the_offset_in_it(cx: &mut TestAppContext) {
    let (host, state, cx) = open(cx);
    settle(cx, &state);
    state.go_to(20, 0.5);
    host.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    state.set_items((0..PIECES).map(|n| Item { key: if n == 20 { "longer".into() } else { n.to_string().into() }, lines: 1 }).collect());
    set_height(&host, cx, 20, 800.0);
    assert_eq!(state.top(), (20, crate::screen_px(50.0)));
}

#[gpui::test]
fn another_text_at_the_top_stands_at_the_old_height_though_one_like_it_was_shorter(cx: &mut TestAppContext) {
    let (host, state, cx) = open(cx);
    host.update(cx, |host, _| host.own.set((20, 400.0)));
    settle(cx, &state);
    state.go_to(20, 0.75);
    set_height(&host, cx, 20, 400.0);
    state.set_items((0..PIECES).map(|n| Item { key: if n == 20 { "1".into() } else { n.to_string().into() }, lines: 1 }).collect());
    assert_eq!(state.read().height(20), crate::screen_px(400.0));
}

#[gpui::test]
fn a_column_taken_elsewhere_has_not_stayed_where_it_went(cx: &mut TestAppContext) {
    let (host, state, cx) = open(cx);
    settle(cx, &state);
    state.go_to(20, 0.5);
    let jump = state.jumps();
    assert!(state.stayed(jump), "on its way");
    host.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(state.stayed(jump), "there");
    // Not a wheel, which forgets the place: the keys to an end, or the scrollbar.
    state.to_start();
    host.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(!state.stayed(jump));
}

#[gpui::test]
fn a_jump_to_the_end_still_stands_after_the_view_grows(cx: &mut TestAppContext) {
    let (host, state, cx) = open(cx);
    state.go_to(PIECES - 1, 0.0);
    settle(cx, &state);
    frame(cx);
    let jump = state.jumps();
    assert!(state.stayed(jump));
    let before = state.top();
    host.update(cx, |host, cx| {
        host.height = 550.0;
        cx.notify();
    });
    frame(cx);
    frame(cx);
    assert_ne!(state.top(), before, "the foot of the view was filled");
    assert!(state.stayed(jump));
}

/// The piece a jump goes to, and a move that leaves the view where the jump put it.
type Kept = (usize, fn(&ColumnState));

#[gpui::test]
fn a_move_by_key_or_bar_forgets_where_a_jump_stood_even_to_the_same_place(cx: &mut TestAppContext) {
    let (host, state, cx) = open(cx);
    let moves: [Kept; 3] =
        [(0, |state| state.to_start()), (PIECES - 1, |state| state.to_end()), (PIECES - 1, |state| state.set_offset(state.offset()))];
    for (piece, by) in moves {
        state.go_to(piece, 0.0);
        host.update(cx, |_, cx| cx.notify());
        settle(cx, &state);
        frame(cx);
        assert!(state.stayed(state.jumps()), "{piece}");
        let stood = state.top();
        by(&state);
        frame(cx);
        frame(cx);
        assert_eq!(state.top(), stood, "{piece}: in the same place");
        assert!(!state.stayed(state.jumps()), "{piece}");
    }
}

#[gpui::test]
fn a_part_that_is_no_number_is_the_start_of_the_piece(cx: &mut TestAppContext) {
    let (host, state, cx) = open(cx);
    state.go_to(3, f32::NAN);
    host.update(cx, |_, cx| cx.notify());
    settle(cx, &state);
    frame(cx);
    assert_eq!(state.top(), (3, Pixels::ZERO));
}

/// One piece: 200 px above its body of 400 px, and 600 px under it.
struct Framed(ColumnState);

impl Render for Framed {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let draw = Rc::new(|_: usize, _: &mut Window, _: &mut gpui::App| {
            let of = |height: f32| div().w_full().h(crate::screen_px(height));
            let body = of(400.0).debug_selector(|| "body".into()).into_any_element();
            div().w_full().child(of(200.0)).child(column_body(body)).child(of(600.0)).into_any_element()
        });
        let column = measured_column(self.0.clone(), draw, Rc::new(|_: &mut gpui::App| {}));
        div().w(crate::screen_px(400.0)).h(crate::screen_px(300.0)).child(column)
    }
}

#[gpui::test]
fn a_part_of_a_piece_is_a_part_of_its_body(cx: &mut TestAppContext) {
    let state = ColumnState::new(Duration::ZERO);
    state.set_items(vec![Item { key: "a".into(), lines: 1 }]);
    let held = state.clone();
    let (_, cx) = cx.add_window_view(|_, _| Framed(held));
    for (part, above_the_view) in [(0.5, 400.0), (0.25, 300.0), (0.0, 0.0)] {
        state.go_to(0, part);
        frame(cx);
        frame(cx);
        assert_eq!(state.top().1, crate::screen_px(above_the_view), "{part}");
        let Some(body) = cx.debug_bounds("body") else { panic!("no body") };
        assert_eq!(body.top(), crate::screen_px(200.0 - above_the_view), "{part}");
        assert_eq!(state.place(), Some((0, part)));
    }
}
