use std::time::Duration;

use gpui::{div, px, Context, KeyDownEvent, KeyUpEvent, Keystroke, TestAppContext, VisualTestContext, Window};
use gpui_component::Root;

use super::*;

/// A block of `height` in a column of `width`, with a marker right under it.
struct Host {
    height: f32,
    width: f32,
    arriving: bool,
    /// The block is not drawn yet.
    held: bool,
    /// How far down what is in the block was last let paint.
    painted: Rc<Cell<f32>>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        // Opens the block, as a row that a press opens does.
        let open = move |cx: &mut App| {
            this.update(cx, |host, cx| {
                host.height = 200.0;
                cx.notify();
            })
            .ok();
        };
        let press = crate::rows::pressable(div().id("open").h(px(10.0)), open, cx);
        let painted = self.painted.clone();
        let mask = canvas(|_, _, _| (), move |_, _, window, _| painted.set(f32::from(window.content_mask().bounds.bottom())));
        let content = div().w_full().h(px(self.height)).child(mask.size_full());
        div()
            .w(px(self.width))
            .flex()
            .flex_col()
            .when(!self.held, |column| column.child(grow("block", content).arriving(self.arriving)))
            .child(div().debug_selector(|| "below".into()).h(px(10.0)))
            .child(press)
    }
}

fn open(arriving: bool, reduced: bool, cx: &mut TestAppContext) -> (gpui::Entity<Host>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        crate::apply(gpui_component::ThemeMode::Dark, cx);
        cx.set_reduce_motion(reduced);
    });
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let host = cx.new(|_| Host { height: 100.0, width: 300.0, arriving, held: true, painted: Rc::default() });
        shown = Some(host.clone());
        Root::new(host, window, cx)
    });
    let host = shown.unwrap();
    // The test platform opens a window behind, where nothing moves: the block is first drawn once it is in front.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    host.update(cx, |host, cx| {
        host.held = false;
        cx.notify();
    });
    cx.run_until_parked();
    (host, cx)
}

/// Lets `millis` pass and draws the frame that was asked for.
fn frame(millis: u64, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_millis(millis));
    cx.update(|window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
}

fn below(cx: &mut VisualTestContext) -> f32 {
    f32::from(cx.debug_bounds("below").unwrap().top())
}

/// Frames until nothing asks for one.
fn rest(cx: &mut VisualTestContext) {
    for _ in 0..40 {
        frame(20, cx);
    }
}

fn set(host: &gpui::Entity<Host>, height: f32, cx: &mut VisualTestContext) {
    host.update(cx, |host, cx| {
        host.height = height;
        cx.notify();
    });
    cx.run_until_parked();
}

/// What changes in a block is not painted over what is under it, not even on the first draw, before the slide starts.
#[gpui::test]
fn what_is_in_a_block_is_not_painted_over_what_is_below(cx: &mut TestAppContext) {
    let (host, cx) = open(false, false, cx);
    rest(cx);
    let painted = host.read_with(cx, |host, _| host.painted.clone());
    set(&host, 200.0, cx);
    assert!(painted.get() <= below(cx), "painted down to {}, and what is below starts at {}", painted.get(), below(cx));
}

/// A height taken at once is where the next slide starts: what was seen must not be hidden and slid to again.
#[gpui::test]
fn what_was_taken_at_once_is_not_slid_to_again(cx: &mut TestAppContext) {
    // Just drawn, so what changes in it is taken at once.
    let (host, cx) = open(false, false, cx);
    set(&host, 200.0, cx);
    assert_eq!(below(cx), 200.0);
    for _ in 0..3 {
        frame(400, cx);
        assert_eq!(below(cx), 200.0, "it went back to where it was");
    }
}

#[gpui::test]
fn a_settled_block_slides_to_a_greater_height(cx: &mut TestAppContext) {
    let (host, cx) = open(false, false, cx);
    rest(cx);
    set(&host, 200.0, cx);
    frame(0, cx);
    assert_eq!(below(cx), 100.0, "it jumped");
    frame(60, cx);
    let part = below(cx);
    assert!(part > 100.0 && part < 200.0, "{part} is not on the way");
    rest(cx);
    assert_eq!(below(cx), 200.0);
}

#[gpui::test]
fn a_settled_block_slides_to_a_smaller_height(cx: &mut TestAppContext) {
    let (host, cx) = open(false, false, cx);
    rest(cx);
    set(&host, 40.0, cx);
    frame(0, cx);
    frame(60, cx);
    let part = below(cx);
    assert!(part > 40.0 && part < 100.0, "{part} is not on the way");
    rest(cx);
    assert_eq!(below(cx), 40.0);
}

#[gpui::test]
fn a_block_that_was_just_drawn_takes_its_height_at_once(cx: &mut TestAppContext) {
    let (host, cx) = open(false, false, cx);
    set(&host, 200.0, cx);
    assert_eq!(below(cx), 200.0);
}

#[gpui::test]
fn a_block_that_arrives_grows_from_nothing(cx: &mut TestAppContext) {
    let (_, cx) = open(true, false, cx);
    assert!(below(cx) < 100.0, "it arrived whole");
    rest(cx);
    assert_eq!(below(cx), 100.0);
}

#[gpui::test]
fn reduced_motion_takes_every_height_at_once(cx: &mut TestAppContext) {
    let (host, cx) = open(true, true, cx);
    assert_eq!(below(cx), 100.0);
    rest(cx);
    set(&host, 200.0, cx);
    assert_eq!(below(cx), 200.0);
}

#[gpui::test]
fn a_change_of_width_is_not_slid(cx: &mut TestAppContext) {
    let (host, cx) = open(false, false, cx);
    rest(cx);
    host.update(cx, |host, cx| {
        (host.width, host.height) = (200.0, 200.0);
        cx.notify();
    });
    cx.run_until_parked();
    frame(0, cx);
    assert_eq!(below(cx), 200.0);
}

/// What the agent writes slides also when the reader's own last input was a key, such as the Enter that sent the message.
#[gpui::test]
fn a_key_typed_before_does_not_stop_what_arrives_from_sliding(cx: &mut TestAppContext) {
    let (host, cx) = open(false, false, cx);
    rest(cx);
    cx.simulate_keystrokes("a");
    set(&host, 200.0, cx);
    frame(0, cx);
    frame(60, cx);
    let part = below(cx);
    assert!(part > 100.0 && part < 200.0, "{part} is not on the way");
}

#[gpui::test]
fn what_the_keyboard_opens_is_open_at_once(cx: &mut TestAppContext) {
    let (_, cx) = open(false, false, cx);
    rest(cx);
    cx.update(|window, cx| window.focus_next(cx));
    // A button is pressed by the keyboard when the key comes up again.
    let keystroke = Keystroke::parse("enter").unwrap();
    cx.simulate_event(KeyDownEvent { keystroke: keystroke.clone(), is_held: false, prefer_character_input: false });
    cx.simulate_event(KeyUpEvent { keystroke });
    cx.run_until_parked();
    frame(0, cx);
    assert_eq!(below(cx), 200.0);
}

/// A reply that is being written gets a new line before the last one is all in: the speed on the screen must not jump
/// each time, which is seen as the text being tugged up.
#[gpui::test]
fn a_height_that_keeps_growing_does_not_change_its_speed_at_once(cx: &mut TestAppContext) {
    let (host, cx) = open(false, false, cx);
    rest(cx);
    let mut places = Vec::new();
    for n in 0..96 {
        // A display of 120 frames a second, and a line every sixteenth frame.
        cx.executor().advance_clock(Duration::from_millis(8));
        if n % 16 == 0 {
            host.update(cx, |host, cx| {
                host.height += 30.0;
                cx.notify();
            });
        } else {
            cx.update(|window, cx| window.simulate_next_frame(cx));
        }
        cx.run_until_parked();
        places.push(below(cx));
    }
    let steps: Vec<f32> = places.windows(2).map(|two| two[1] - two[0]).collect();
    let tug = steps[16..].windows(2).map(|two| (two[1] - two[0]).abs()).fold(0.0, f32::max);
    assert!(tug <= 2.0, "the step changes by {tug} from one frame to the next: {steps:?}");
}

/// Nobody watches a window that is not in front, so nothing in it travels.
#[gpui::test]
fn a_block_in_a_window_behind_takes_its_new_height_at_once(cx: &mut TestAppContext) {
    let (host, cx) = open(false, false, cx);
    rest(cx);
    cx.deactivate_window();
    set(&host, 200.0, cx);
    frame(0, cx);
    assert_eq!(below(cx), 200.0);
}
