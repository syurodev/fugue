//! The answers to the reads of a message's pictures (FUG-683): a decode that waits its turn is given up, with its
//! bytes, when what it is for is let go, and a failure reaches only the read it answers.

use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use super::*;
use crate::image_cache::ImageState;
use crate::rows_model::{Read, RowsState};

const THUMB: Wanted = Wanted { thumb: Some(crate::image_cache::ImageShape::Single), view: false };
const VIEW: Wanted = Wanted { thumb: None, view: true };

fn session() -> RowsState {
    let mut state = RowsState::default();
    state.select(Some("s".into()));
    state
}

fn png() -> ImagePayload {
    let mut data = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(10, 10).write_to(&mut data, image::ImageFormat::Png).unwrap();
    ImagePayload { data: data.into_inner(), media_type: "image/png".into(), width: 10, height: 10 }
}

fn number(reads: &[Read]) -> u64 {
    let [Read::Attachment { read, .. }] = reads else { panic!("one attachment read, not {reads:?}") };
    *read
}

/// The answer of a read lost on the way, for the first file of the item `m`.
fn fail(state: &mut RowsState, read: u64) {
    state.on_attachment("s", "m", 0, read, Err(RpcFailure { code: "unavailable".into() }));
}

/// The picture answering `read` of that file; what is read next.
fn succeed(state: &mut RowsState, read: u64) -> Vec<Read> {
    let wanted = state.wanted_attachment("s", "m", 0);
    state.on_attachment("s", "m", 0, read, Ok(Decoded::of(&png(), wanted))).reads
}

fn opened() -> RowsState {
    let mut state = session();
    state.open_attachment(1, "m", 0);
    state
}

/// Whether a decode that waits behind another is given up once `let_go` has run.
fn given_up(wanted: Wanted, let_go: impl FnOnce(&mut RowsState)) -> bool {
    let turn = Mutex::const_new(());
    let _taken = turn.try_lock().unwrap();
    let mut state = opened();
    let payload = ImagePayload { data: Vec::new(), media_type: "image/png".into(), width: 1, height: 1 };
    let mut decode = pin!(decode_in_turn(&turn, payload, wanted, state.picture_let_go(wanted)));
    let mut task = Context::from_waker(Waker::noop());
    assert!(decode.as_mut().poll(&mut task).is_pending());
    let_go(&mut state);
    matches!(decode.as_mut().poll(&mut task), Poll::Ready(None))
}

#[test]
fn a_waiting_decode_is_given_up_with_its_vault_session_or_pane() {
    for wanted in [THUMB, VIEW] {
        assert!(given_up(wanted, |state| state.clear_images()), "vault, {wanted:?}");
        assert!(given_up(wanted, |state| drop(state.select(Some("other".into())))), "session, {wanted:?}");
        assert!(given_up(wanted, |state| state.close_pictures()), "pane, {wanted:?}");
    }
}

#[test]
fn closing_the_viewer_gives_up_only_the_decode_that_was_for_it_alone() {
    assert!(given_up(VIEW, |state| state.close_attachment(1)));
    assert!(!given_up(THUMB, |state| state.close_attachment(1)));
}

#[test]
fn a_failure_of_an_earlier_opening_or_of_a_thumbnail_read_leaves_the_opened_image_waiting() {
    let mut state = session();
    let earlier = number(&state.open_attachment(1, "m", 0));
    state.close_attachment(1);
    let thumb = number(&state.request_attachment("m", 0));
    let own = number(&state.open_attachment(2, "m", 0));
    fail(&mut state, earlier);
    // The thumbnail asked for meanwhile is not failed by it either.
    assert!(matches!(state.image_state_attachment("m", 0), ImageState::Loading));
    fail(&mut state, thumb);
    assert!(matches!(state.viewed_attachment("m", 0), Some(ViewState::Loading)));
    let wanted = state.wanted_attachment("s", "m", 0);
    state.on_attachment("s", "m", 0, own, Ok(Decoded::of(&png(), wanted)));
    assert!(matches!(state.viewed_attachment("m", 0), Some(ViewState::Loaded(_))));
}

#[test]
fn an_opened_image_that_failed_on_the_way_is_read_again_after_a_reconnect() {
    let mut state = session();
    let fail = |state: &mut RowsState, read, code: &str| {
        state.on_attachment("s", "m", 0, read, Err(RpcFailure { code: code.into() }));
        assert!(matches!(state.viewed_attachment("m", 0), Some(ViewState::Failed)));
    };
    let first = number(&state.open_attachment(1, "m", 0));
    fail(&mut state, first, "unavailable");
    let again = number(&state.pictures_reconnected());
    assert!(matches!(state.viewed_attachment("m", 0), Some(ViewState::Loading)));
    // What the host will not give stays failed.
    fail(&mut state, again, "transcript.item_not_openable");
    assert!(state.pictures_reconnected().is_empty());
}

#[test]
fn a_failure_from_before_a_reconnect_does_not_fail_the_opened_image_asked_again() {
    let mut state = session();
    let old = number(&state.open_attachment(1, "m", 0));
    let new = number(&state.pictures_reconnected());
    fail(&mut state, old);
    assert!(matches!(state.viewed_attachment("m", 0), Some(ViewState::Loading)));
    succeed(&mut state, new);
    assert!(matches!(state.viewed_attachment("m", 0), Some(ViewState::Loaded(_))));
}

#[test]
fn a_failure_from_before_a_reconnect_leaves_the_thumbnail_asked_again_its_place() {
    let mut state = session();
    let old = number(&state.request_attachment("m", 0));
    state.pictures_reconnected();
    let new = number(&state.request_attachment("m", 0));
    let other = number(&state.request_attachment("n", 0));
    assert!(state.request_attachment("o", 0).is_empty());
    fail(&mut state, old);
    // Both places are still taken, so nothing more is asked.
    assert!(matches!(state.image_state_attachment("m", 0), ImageState::Loading));
    assert!(state.request_attachment("o", 0).is_empty());
    assert_ne!(new, other);
    let next = succeed(&mut state, new);
    assert!(matches!(state.image_state_attachment("m", 0), ImageState::Thumb { .. }));
    assert_eq!(next.len(), 1, "one place came free");
}
