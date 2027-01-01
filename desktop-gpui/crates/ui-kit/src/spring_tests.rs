use std::time::{Duration, Instant};

use super::*;

const STIFF: f32 = 28.0;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// A spring that rests at `from`.
fn at(from: f32) -> Spring {
    let mut spring = Spring::new();
    spring.set(from);
    spring
}

#[test]
fn it_goes_to_its_target_without_passing_it_and_is_there_soon() {
    let (mut spring, start) = (at(0.0), Instant::now());
    let mut last = 0.0;
    for frame in 0..40 {
        let now = spring.step(100.0, start + ms(frame * 8), STIFF);
        assert!(now >= last && now <= 100.0, "{now} after {last}");
        last = now;
    }
    assert_eq!(last, 100.0, "it is not there after 312 ms");
}

#[test]
fn a_target_that_moves_behind_it_is_not_passed_either() {
    let (mut spring, start) = (at(0.0), Instant::now());
    for frame in 0..8 {
        spring.step(100.0, start + ms(frame * 8), STIFF);
    }
    let turn = spring.step(100.0, start + ms(64), STIFF);
    for frame in 9..80 {
        let now = spring.step(turn - 5.0, start + ms(frame * 8), STIFF);
        assert!(now >= turn - 5.0, "{now} passed {}", turn - 5.0);
    }
}

#[test]
fn a_new_target_after_a_long_rest_is_not_reached_at_once() {
    let (mut spring, start) = (at(50.0), Instant::now());
    spring.step(50.0, start, STIFF);
    assert_eq!(spring.step(200.0, start + ms(5_000), STIFF), 50.0, "the time it rested counts as none of the way");
    let next = spring.step(200.0, start + ms(5_016), STIFF);
    assert!(next > 50.0 && next < 100.0, "{next}");
}
