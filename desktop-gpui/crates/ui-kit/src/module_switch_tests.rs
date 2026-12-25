use super::*;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn at(swap: &Swap, millis: u64) -> (f32, f32, f32) {
    let sample = swap.sample(ms(millis), false, |u| u);
    (sample.leaving, sample.arriving, sample.way)
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-5
}

#[test]
fn what_leaves_is_gone_by_90_and_what_arrives_starts_at_60() {
    let swap = Swap::new(Instant::now(), true);
    assert_eq!(at(&swap, 0), (1.0, 0.0, 1.0));
    assert!(at(&swap, 45).0 == 0.5 && at(&swap, 45).1 == 0.0);
    assert_eq!(at(&swap, 60).1, 0.0);
    assert_eq!(at(&swap, 90).0, 0.0);
    assert_eq!(at(&swap, 150), (0.0, 0.5, 0.5));
    assert_eq!(at(&swap, 240), (0.0, 1.0, 0.0));
    assert_eq!(swap.length(false), ms(240));
    for millis in 0..=240 {
        let (leaving, arriving, _) = at(&swap, millis);
        assert!(leaving + arriving <= 1.0 + 1e-5, "both at strength at {millis}: {leaving} {arriving}");
    }
}

#[test]
fn reduced_motion_fades_and_does_not_travel() {
    let swap = Swap::new(Instant::now(), false);
    let sample = swap.sample(ms(100), true, |u| u);
    assert!(sample.way == 0.0 && sample.arriving > 0.0);
    assert_eq!(swap.length(true), ms(180));
}

#[test]
fn a_second_switch_goes_on_from_what_is_on_screen() {
    let start = Instant::now();
    let swap = Swap::new(start, true);
    // A, B, A before B shows: A comes up again from where it stands and nothing else is drawn.
    let (back, leaves) = swap.onto(start + ms(45), true, false, false);
    assert_eq!((leaves, at(&back, 0).1), (Leaves::Nothing, 0.5));
    assert_eq!(at(&back, 0).2, 0.0, "it does not jump off its place");
    // Once B shows, B is what leaves.
    let (back, leaves) = swap.onto(start + ms(75), true, false, false);
    assert_eq!(leaves, Leaves::Newer);
    assert!(near(at(&back, 0).0, 15.0 / 180.0) && near(at(&back, 0).1, 1.0 / 6.0));
    // A, B, C before B shows: A goes on leaving and C waits its turn.
    let (third, leaves) = swap.onto(start + ms(45), false, true, false);
    assert_eq!((leaves, at(&third, 0).0, at(&third, 0).1), (Leaves::Earlier, 0.5, 0.0));
    // Later B is the stronger, and it leaves.
    let (third, leaves) = swap.onto(start + ms(150), false, true, false);
    assert_eq!((leaves, at(&third, 0).0, at(&third, 0).1), (Leaves::Newer, 0.5, 0.0));
    for millis in 0..=240 {
        let (leaving, arriving, _) = at(&third, millis);
        assert!(leaving + arriving <= 1.0 + 1e-5, "both at strength at {millis}");
    }
}

#[test]
fn the_wash_slides_from_what_is_drawn_and_fades_with_no_place() {
    let start = Instant::now();
    let mut wash = Wash::default();
    assert_eq!(wash.step(Some(30.0), false, start), ((30.0, 1.0), false), "the first one is just there");
    assert_eq!(wash.step(Some(90.0), true, start), ((30.0, 1.0), true));
    assert_eq!(wash.step(Some(90.0), false, start + ms(90)), ((60.0, 1.0), true), "a redraw does not cut it short");
    assert_eq!(wash.step(Some(30.0), true, start + ms(90)), ((60.0, 1.0), true));
    assert_eq!(wash.step(Some(30.0), true, start + ms(270)), ((30.0, 1.0), false));
    let ((y, alpha), moving) = wash.step(None, true, start + ms(270));
    assert!(moving && y == 30.0 && alpha == 1.0);
    assert_eq!(wash.step(None, true, start + ms(450)), ((30.0, 0.0), false));
    assert_eq!(wash.step(Some(120.0), true, start + ms(500)), ((120.0, 0.0), true), "it does not slide in from nowhere");
    assert_eq!(wash.step(Some(60.0), false, start + ms(500)), ((60.0, 1.0), false), "the keyboard");
}
