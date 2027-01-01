//! What has run out is forgotten.

use fugue_platform::clock::{Clock, FakeClock};

use super::start;
use crate::state::{Shown, State};
use crate::{Target, MUTE_DURATION, OPENED_WINDOW, RATE_WINDOW};

/// More than a map holds before it is swept.
const MANY: usize = 300;

fn request(state: &mut State, clock: &FakeClock, index: usize) {
    let (session, workspace) = (format!("s{index}"), format!("w{index}"));
    state.admit(clock.now(), &session, &workspace).unwrap();
    state.mute(clock.now(), Shown::new(&session, "example.editor", Target::default()));
    state.remember(clock.now(), Shown::new(&session, "example.editor", Target::default()));
}

#[test]
fn a_map_that_grows_is_swept_of_what_has_run_out() {
    let (mut state, clock) = (State::default(), FakeClock::new(start()));
    for index in 0..MANY {
        request(&mut state, &clock, index);
    }
    // Nothing has run out yet, so nothing goes.
    assert_eq!(state.sizes(), [MANY; 4]);
    clock.advance(RATE_WINDOW.max(MUTE_DURATION).max(OPENED_WINDOW));
    request(&mut state, &clock, MANY);
    assert_eq!(state.sizes(), [1; 4]);
}
