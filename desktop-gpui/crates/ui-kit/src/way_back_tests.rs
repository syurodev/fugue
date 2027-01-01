use super::*;

const FRAME: f32 = 1.0 / 60.0;
const VIEW: f32 = 800.0;

/// The steps of a way of `far` pixels, the end seen from `sight` pixels away.
fn way(far: f32, sight: f32) -> Vec<f32> {
    let (mut way_back, mut left, mut steps) = (WayBack::default(), far, Vec::new());
    while left > 0.5 && steps.len() < 600 {
        let go = way_back.step((left <= sight).then_some(left), VIEW, FRAME);
        assert!(go > 0.0 && go <= left.max(STRIDE), "a step of {go} with {left} left");
        left -= go;
        steps.push(go);
    }
    assert!(left <= 0.5, "{left} is still left after {} steps", steps.len());
    steps
}

#[test]
fn it_leaves_slowly_and_lands_slowly() {
    let steps = way(3_000.0, 1_200.0);
    let top = steps.iter().copied().fold(0.0, f32::max);
    assert!(steps[0] < top / 3.0 && steps[1] > steps[0], "it starts at once: {steps:?}");
    assert!(*steps.last().unwrap() < top / 3.0, "it stops at full speed: {steps:?}");
}

#[test]
fn a_screen_or_a_hundred_takes_well_under_a_second_or_a_few() {
    assert!(way(600.0, 600.0).len() <= 36, "a screen: {}", way(600.0, 600.0).len());
    assert!(way(3_000.0, 1_200.0).len() <= 48);
    assert!(way(80_000.0, 1_200.0).len() <= 600);
}

#[test]
fn an_end_not_yet_seen_is_never_stepped_over() {
    let mut way_back = WayBack::default();
    for _ in 0..120 {
        assert!(way_back.step(None, VIEW, FRAME) <= STRIDE);
    }
}
