//! Unit tests of the attachment pictures (FUG-683): what is read, what an answer may still do, and the layout rule.

use std::sync::Arc;

use fugue_hostlink::pb::transcript::{TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec};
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
    let row = TranscriptRowRecord { key: "m".into(), r#type: "user".into(), item_id: "m".into(), ..Default::default() };
    let window = RowsWindow {
        rows: vec![row],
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
    state.on_attachment("s", "m", index, 0, Ok(Decoded::of(payload, wanted)));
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
    assert_eq!(state.request_attachment("m", 0), [Read::Attachment { item_id: "m".into(), index: 0, read: 1 }]);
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
    assert_eq!(state.open_attachment(1, "m", 0), [Read::Attachment { item_id: "m".into(), index: 0, read: 2 }]);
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
    state.on_attachment("s", "m", 1, 0, Ok(late));
    assert!(matches!(state.image_state_attachment("m", 1), ImageState::Idle));
}

#[test]
fn the_hosts_word_that_the_vault_is_locked_drops_them_too() {
    let mut state = session_with(vec![file("image", true), file("image", true)]);
    state.request_attachment("m", 0);
    state.request_attachment("m", 1);
    deliver(&mut state, 0, &answer(10, 10));
    state.on_attachment("s", "m", 1, 0, Err(RpcFailure { code: CODE_VAULT_LOCKED.into() }));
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

/// A session of `count` messages `m0`, `m1`, ... each with `files` pictures.
fn pictures(count: usize, files: usize) -> RowsState {
    let mut state = RowsState::default();
    let step = state.select(Some("s".into()));
    let Some(Read::Rows { tag, .. }) = step.reads.first().cloned() else { panic!("a rows read") };
    let spec = TranscriptRowSpec { attachments: vec![file("image", true); files], ..Default::default() };
    let (mut rows, mut items) = (Vec::new(), Vec::new());
    for n in 0..count {
        let id = format!("m{n}");
        rows.push(TranscriptRowRecord { key: id.clone(), r#type: "user".into(), item_id: id.clone(), ..Default::default() });
        items.push(TranscriptRowItem { item_id: id, revision: 1, sequence: n as u64 + 1, spec: Some(spec.clone()), message: None });
    }
    let window = RowsWindow {
        rows,
        items,
        has_more: false,
        next_before_sequence: 0,
        sequence: count as u64,
        start_sequence: 1,
        end_sequence: count as u64,
        partial_turn: false,
    };
    state.on_window("s", tag, Ok(Box::new(window)));
    state
}

/// A thumbnail of `width` by `height`, one texture shared by every answer that takes it.
fn small(width: u32, height: u32) -> Arc<RenderImage> {
    Arc::new(RenderImage::new(vec![image::Frame::new(image::RgbaImage::new(width, height))]))
}

fn answered(state: &mut RowsState, read: &Read, image: &Arc<RenderImage>) -> Vec<Read> {
    let Read::Attachment { item_id, index, read } = read else { panic!("an attachment read") };
    let thumb = Scaled { image: image.clone(), width: 880, height: 640 };
    state.on_attachment("s", item_id, *index, *read, Ok(Decoded { thumb: Some(Some(thumb)), view: None })).reads
}

/// Draws every one of `drawn` again and again, answering what is asked, until a draw asks for nothing and nothing is
/// on its way. Returns how many reads it took.
fn settle(state: &mut RowsState, drawn: &[(String, u32)], image: &Arc<RenderImage>) -> usize {
    let (mut reads, mut asked) = (Vec::new(), 0);
    for _ in 0..10 {
        for (item, index) in drawn {
            reads.extend(state.request_attachment(item, *index));
        }
        if reads.is_empty() {
            return asked;
        }
        while let Some(read) = reads.pop() {
            asked += 1;
            assert!(asked <= 2 * drawn.len(), "a picture is read again and again");
            reads.extend(answered(state, &read, image));
        }
    }
    panic!("the draws never stop asking");
}

fn all(count: usize, files: u32) -> Vec<(String, u32)> {
    (0..count).flat_map(|n| (0..files).map(move |index| (format!("m{n}"), index))).collect()
}

fn ready(state: &RowsState, drawn: &[(String, u32)]) -> usize {
    drawn.iter().filter(|(item, index)| matches!(state.image_state_attachment(item, *index), ImageState::Thumb { .. })).count()
}

#[test]
fn two_pictures_are_on_their_way_at_once_and_each_answer_lets_the_next_one_go() {
    let (mut state, drawn) = (pictures(1, 10), all(1, 10));
    let mut reads: Vec<Read> = drawn.iter().flat_map(|(item, index)| state.request_attachment(item, *index)).collect();
    assert_eq!(reads.len(), MAX_THUMB_READS);
    // The one the reader opens does not wait its turn.
    assert_eq!(state.open_attachment(1, "m0", 9), [Read::Attachment { item_id: "m0".into(), index: 9, read: 3 }]);
    let image = small(2, 2);
    let next = answered(&mut state, &reads.remove(0), &image);
    assert_eq!(next, [Read::Attachment { item_id: "m0".into(), index: 2, read: 4 }]);
    // A failure frees its place too.
    let after = state.on_attachment("s", "m0", 1, 2, Err(RpcFailure { code: "transcript.item_not_openable".into() })).reads;
    assert_eq!(after, [Read::Attachment { item_id: "m0".into(), index: 3, read: 5 }]);
}

#[test]
fn a_lock_and_a_reconnect_empty_the_line_and_leave_no_place_taken() {
    let (mut state, drawn) = (pictures(1, 10), all(1, 10));
    let draw = |state: &mut RowsState| drawn.iter().flat_map(|(item, index)| state.request_attachment(item, *index)).count();
    assert_eq!(draw(&mut state), MAX_THUMB_READS);
    state.clear_images();
    assert_eq!(draw(&mut state), MAX_THUMB_READS);
    state.open_attachment(1, "m0", 0);
    assert!(matches!(state.pictures_reconnected()[..], [Read::Attachment { index: 0, .. }]));
    assert_eq!(draw(&mut state), MAX_THUMB_READS);
    state.select(Some("s".into()));
    assert_eq!(draw(&mut state), MAX_THUMB_READS);
}

#[test]
fn a_passing_failure_is_read_again_after_a_reconnect_or_a_scroll_away_and_not_on_a_draw() {
    let mut state = pictures(200, 1);
    state.viewport(0, 0);
    let fail = |state: &mut RowsState| {
        let [Read::Attachment { read, .. }] = state.request_attachment("m0", 0)[..] else { panic!("a read") };
        state.on_attachment("s", "m0", 0, read, Err(RpcFailure { code: "unavailable".into() }));
        assert!(matches!(state.image_state_attachment("m0", 0), ImageState::Failed));
        assert!(state.request_attachment("m0", 0).is_empty());
    };
    fail(&mut state);
    state.pictures_reconnected();
    fail(&mut state);
    state.viewport(150, 0);
    let [Read::Attachment { read, .. }] = state.request_attachment("m0", 0)[..] else { panic!("a read") };
    // What the host will not give stays a chip.
    state.on_attachment("s", "m0", 0, read, Err(RpcFailure { code: "transcript.item_not_openable".into() }));
    state.pictures_reconnected();
    state.viewport(0, 0);
    assert!(state.request_attachment("m0", 0).is_empty());
}

#[test]
fn a_line_that_the_view_left_is_forgotten() {
    let (mut state, drawn) = (pictures(200, 1), all(5, 1));
    state.viewport(0, 0);
    let reads: Vec<Read> = drawn.iter().flat_map(|(item, index)| state.request_attachment(item, *index)).collect();
    state.viewport(150, 0);
    assert!(matches!(state.image_state_attachment("m4", 0), ImageState::Idle));
    // What was already sent is still taken, and nothing of the old line follows it.
    assert!(answered(&mut state, &reads[0], &small(2, 2)).is_empty());
}

#[test]
fn seventy_thumbnails_in_view_are_read_once_each() {
    let (mut state, drawn) = (pictures(7, 10), all(7, 10));
    let image = small(440, 320);
    assert_eq!(settle(&mut state, &drawn, &image), 70);
    assert_eq!(ready(&state, &drawn), 70);
}

#[test]
fn more_thumbnails_than_there_is_room_for_are_held_back_and_not_read_in_a_circle() {
    let (mut state, drawn) = (pictures(30, 10), all(30, 10));
    state.viewport(0, 0);
    let image = small(440, 320);
    assert_eq!(settle(&mut state, &drawn, &image), 300);
    let room = MAX_THUMB_CACHE_BYTES / (440 * 320 * 4);
    assert_eq!(ready(&state, &drawn), room);
    let held = drawn.iter().filter(|(item, index)| matches!(state.image_state_attachment(item, *index), ImageState::Held)).count();
    assert_eq!(held, 300 - room);
    // A move of the view with every ready picture still around it asks for none of them.
    state.viewport(1, 0);
    assert_eq!(settle(&mut state, &drawn, &image), 0);
}

#[test]
fn a_held_thumbnail_is_asked_for_again_once_there_is_room() {
    let (mut state, drawn) = (pictures(100, 10), all(10, 10));
    state.viewport(0, 0);
    let image = small(440, 320);
    settle(&mut state, &drawn, &image);
    let (item, index) = drawn.iter().find(|(item, index)| matches!(state.image_state_attachment(item, *index), ImageState::Held)).unwrap();
    // With every ready one still around the view there is no room to make, and nothing to redraw.
    state.viewport(1, 0);
    assert!(!state.pictures_freed());
    assert!(state.request_attachment(item, *index).is_empty());
    state.viewport(90, 0);
    assert!(state.pictures_freed());
    assert!(!state.pictures_freed());
    assert_eq!(state.request_attachment(item, *index).len(), 1);
}

#[test]
fn room_is_made_from_the_rows_the_view_left() {
    let mut state = pictures(400, 1);
    let image = small(440, 320);
    let room = MAX_THUMB_CACHE_BYTES / (440 * 320 * 4);
    let first: Vec<(String, u32)> = (0..room).map(|n| (format!("m{n}"), 0)).collect();
    state.viewport(30, 0);
    settle(&mut state, &first, &image);
    state.viewport(300, 0);
    let later: Vec<(String, u32)> = (300..330).map(|n| (format!("m{n}"), 0)).collect();
    settle(&mut state, &later, &image);
    assert_eq!(ready(&state, &later), 30);
    assert_eq!(ready(&state, &first), room - 30);
    assert_eq!(state.take_retired_pictures().len(), 30);
}

#[test]
fn thumbnails_beside_a_large_picture_of_the_text_settle() {
    let (mut state, drawn) = (pictures(7, 10), all(7, 10));
    state.set_image_scope("w".into(), "r".into());
    let image = small(440, 320);
    for round in 0..3 {
        let large = state.request_local_image("m0", "big.png");
        assert_eq!(large.is_empty(), round > 0, "the large picture stays");
        if !large.is_empty() {
            // 48 MB once decoded.
            let payload = ImagePayload { data: vec![0], media_type: "image/png".into(), width: 4000, height: 3000 };
            state.on_local_image("s", "w", "r", "big.png", Ok(payload));
        }
        assert_eq!(settle(&mut state, &drawn, &image), if round == 0 { 70 } else { 0 });
    }
}

#[test]
fn a_pane_let_go_closes_the_opened_image_and_takes_no_late_answer() {
    let mut state = pictures(1, 2);
    let image = small(2, 2);
    let reads = state.request_attachment("m0", 0);
    answered(&mut state, &reads[0], &image);
    state.request_attachment("m0", 1);
    state.open_attachment(1, "m0", 0);
    state.close_pictures();
    assert!(state.viewed_attachment("m0", 0).is_none());
    assert_eq!(state.take_retired_pictures().len(), 1);
    assert!(state.wanted_attachment("s", "m0", 0).is_empty() && state.wanted_attachment("s", "m0", 1).is_empty());
}
