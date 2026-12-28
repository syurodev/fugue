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
    state.open_attachment(1, "m", 0);
    state.close_attachment(1);
    state.request_attachment("m", 0);
    state.open_attachment(2, "m", 0);
    let fail = |state: &mut RowsState, opening| {
        state.on_attachment("s", "m", 0, opening, Err(RpcFailure { code: "unavailable".into() }));
    };
    fail(&mut state, Some(1));
    // The thumbnail asked for meanwhile is not failed by it either.
    assert!(matches!(state.image_state_attachment("m", 0), ImageState::Loading));
    fail(&mut state, None);
    assert!(matches!(state.viewed_attachment("m", 0), Some(ViewState::Loading)));
    let wanted = state.wanted_attachment("s", "m", 0);
    state.on_attachment("s", "m", 0, Some(2), Ok(Decoded::of(&png(), wanted)));
    assert!(matches!(state.viewed_attachment("m", 0), Some(ViewState::Loaded(_))));
}

#[test]
fn an_opened_image_that_failed_on_the_way_is_read_again_after_a_reconnect() {
    let mut state = session();
    let again = [Read::Attachment { item_id: "m".into(), index: 0, opening: Some(1) }];
    let fail = |state: &mut RowsState, code: &str| {
        state.on_attachment("s", "m", 0, Some(1), Err(RpcFailure { code: code.into() }));
        assert!(matches!(state.viewed_attachment("m", 0), Some(ViewState::Failed)));
    };
    state.open_attachment(1, "m", 0);
    fail(&mut state, "unavailable");
    assert_eq!(state.pictures_reconnected(), again);
    assert!(matches!(state.viewed_attachment("m", 0), Some(ViewState::Loading)));
    // What the host will not give stays failed.
    fail(&mut state, "transcript.item_not_openable");
    assert!(state.pictures_reconnected().is_empty());
}
