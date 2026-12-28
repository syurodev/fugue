//! Unit tests of the attachment pictures (FUG-683): what is read, what an answer may still do, and the layout rule.

use fugue_hostlink::pb::transcript::{TranscriptRowItem, TranscriptRowSpec};
use fugue_hostlink::RowsWindow;

use super::*;
use crate::attach_read::{scaled, Scale};

fn file(kind: &str, readable: bool) -> TranscriptMessageAttachment {
    TranscriptMessageAttachment { kind: kind.into(), readable, ..Default::default() }
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut data = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(width, height).write_to(&mut data, image::ImageFormat::Png).unwrap();
    data.into_inner()
}

fn answer(width: u32, height: u32) -> ImagePayload {
    ImagePayload { data: png(width, height), media_type: "image/png".into(), width: 1, height: 1 }
}

/// A session whose item `m` was sent with `files`.
fn session_with(files: Vec<TranscriptMessageAttachment>) -> RowsState {
    let mut state = RowsState::default();
    let step = state.select(Some("s".into()));
    let Some(Read::Rows { tag, .. }) = step.reads.first().cloned() else { panic!("a rows read") };
    let spec = TranscriptRowSpec { attachments: files, ..Default::default() };
    let item = TranscriptRowItem { item_id: "m".into(), revision: 1, sequence: 1, spec: Some(spec), message: None };
    let window = RowsWindow {
        rows: Vec::new(),
        items: vec![item],
        has_more: false,
        next_before_sequence: 0,
        sequence: 1,
        start_sequence: 1,
        end_sequence: 1,
        partial_turn: false,
    };
    state.on_window("s", tag, Ok(Box::new(window)));
    state
}

fn thumb_size(state: &RowsState, index: u32) -> Option<(u32, u32, i32, i32)> {
    match state.image_state_attachment("m", index) {
        ImageState::Thumb { thumb, width, height } => Some((width, height, thumb.size(0).width.0, thumb.size(0).height.0)),
        _ => None,
    }
}

fn deliver(state: &mut RowsState, index: u32, payload: &ImagePayload) {
    let wanted = state.wanted_attachment("s", "m", index);
    state.on_attachment("s", "m", index, Ok(Decoded::of(payload, wanted)));
}

#[test]
fn several_pictures_are_squares_and_one_keeps_its_aspect() {
    let (picture, pdf, lost) = (file("image", true), file("pdf", false), file("image", false));
    assert_eq!(image_shape(&[picture.clone(), pdf, lost]), ImageShape::Single);
    assert_eq!(image_shape(&[picture.clone(), picture]), ImageShape::Square);
}

#[test]
fn an_attachment_is_read_once_and_kept_as_a_small_picture() {
    let mut state = session_with(vec![file("image", true)]);
    assert_eq!(state.request_attachment("m", 0), [Read::Attachment { item_id: "m".into(), index: 0 }]);
    assert!(state.request_attachment("m", 0).is_empty());
    assert!(matches!(state.image_state_attachment("m", 0), ImageState::Loading));
    deliver(&mut state, 0, &answer(1760, 640));
    // The whole image's size for the layout, a small picture to draw.
    assert_eq!(thumb_size(&state, 0), Some((1760, 640, 440, 160)));
    assert!(state.request_attachment("m", 0).is_empty());
}

#[test]
fn one_of_several_is_its_middle_square_and_nothing_is_scaled_up() {
    let mut state = session_with(vec![file("image", true), file("image", true)]);
    state.request_attachment("m", 0);
    state.request_attachment("m", 1);
    deliver(&mut state, 0, &answer(900, 600));
    deliver(&mut state, 1, &answer(40, 30));
    assert_eq!(thumb_size(&state, 0), Some((900, 600, 240, 240)));
    assert_eq!(thumb_size(&state, 1), Some((40, 30, 30, 30)));
    let single = scaled("image/png", &png(40, 30), Scale::Row).unwrap();
    assert_eq!((single.image.size(0).width.0, single.image.size(0).height.0), (40, 30));
}

#[test]
fn bytes_that_are_no_picture_fail_and_are_not_read_again() {
    let mut state = session_with(vec![file("image", true)]);
    state.request_attachment("m", 0);
    let broken = ImagePayload { data: b"no picture".to_vec(), media_type: "image/png".into(), width: 1, height: 1 };
    deliver(&mut state, 0, &broken);
    assert!(matches!(state.image_state_attachment("m", 0), ImageState::Failed));
    assert!(state.request_attachment("m", 0).is_empty());
}

#[test]
fn the_opened_image_is_read_again_and_let_go_when_it_is_closed() {
    let mut state = session_with(vec![file("image", true)]);
    state.request_attachment("m", 0);
    deliver(&mut state, 0, &answer(900, 600));
    assert_eq!(state.open_attachment(1, "m", 0), [Read::Attachment { item_id: "m".into(), index: 0 }]);
    assert!(matches!(state.viewed_attachment("m", 0), Some(ViewState::Loading)));
    assert_eq!(state.wanted_attachment("s", "m", 0), Wanted { thumb: None, view: true });
    deliver(&mut state, 0, &answer(900, 600));
    let Some(ViewState::Loaded(whole)) = state.viewed_attachment("m", 0) else { panic!("the whole image") };
    assert_eq!((whole.size(0).width.0, whole.size(0).height.0), (900, 600));
    // Closing an earlier opening leaves this one.
    state.close_attachment(0);
    assert!(state.viewed_attachment("m", 0).is_some());
    state.close_attachment(1);
    assert!(state.viewed_attachment("m", 0).is_none());
    assert!(state.wanted_attachment("s", "m", 0).is_empty());
}

#[test]
fn a_lock_drops_the_pictures_and_a_late_answer_brings_nothing_back() {
    let mut state = session_with(vec![file("image", true), file("image", true)]);
    state.request_attachment("m", 0);
    state.request_attachment("m", 1);
    deliver(&mut state, 0, &answer(10, 10));
    state.open_attachment(2, "m", 0);
    let late = Decoded::of(&answer(10, 10), state.wanted_attachment("s", "m", 1));
    state.clear_images();
    assert!(matches!(state.image_state_attachment("m", 0), ImageState::Idle));
    assert!(state.viewed_attachment("m", 0).is_none());
    assert_eq!(state.take_retired_pictures().len(), 1);
    state.on_attachment("s", "m", 1, Ok(late));
    assert!(matches!(state.image_state_attachment("m", 1), ImageState::Idle));
}

#[test]
fn the_hosts_word_that_the_vault_is_locked_drops_them_too() {
    let mut state = session_with(vec![file("image", true), file("image", true)]);
    state.request_attachment("m", 0);
    state.request_attachment("m", 1);
    deliver(&mut state, 0, &answer(10, 10));
    state.on_attachment("s", "m", 1, Err(RpcFailure { code: CODE_VAULT_LOCKED.into() }));
    assert!(matches!(state.image_state_attachment("m", 0), ImageState::Idle));
    assert!(state.request_attachment("m", 0).is_empty());
}

#[test]
fn another_session_drops_the_pictures_and_keeps_them_to_be_released() {
    let mut state = session_with(vec![file("image", true)]);
    state.request_attachment("m", 0);
    deliver(&mut state, 0, &answer(10, 10));
    state.select(Some("other".into()));
    assert!(matches!(state.image_state_attachment("m", 0), ImageState::Idle));
    assert_eq!(state.take_retired_pictures().len(), 1);
    assert!(state.wanted_attachment("s", "m", 0).is_empty());
}
