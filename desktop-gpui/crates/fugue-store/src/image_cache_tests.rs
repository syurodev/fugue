//! Pure unit tests for `ImageCache` (FUG-554).

use super::*;
use crate::rows_model::RowsState;
use fugue_hostlink::pb::transcript::{
    TranscriptImageAnnotation, TranscriptMessageText, TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec,
    TranscriptTextAnnotations,
};
use fugue_hostlink::RowsWindow;

fn payload(media_type: &str, bytes: Vec<u8>) -> ImagePayload {
    ImagePayload { data: bytes, media_type: media_type.into(), width: 100, height: 50 }
}

fn fail(code: &str) -> RpcFailure {
    RpcFailure { code: code.into() }
}

#[test]
fn local_auto_load_deduplicates_inflight_and_loaded() {
    let mut cache = ImageCache::default();
    cache.set_scope("ws-1".into(), "main".into());

    let first = cache.request_local("item-1", "docs/a.png", false);
    assert!(first.is_some());
    assert!(matches!(cache.state(first.as_ref().unwrap()), ImageState::Loading));

    // In-flight request is deduplicated.
    assert!(cache.request_local("item-2", "docs/a.png", false).is_none());

    let key = first.unwrap();
    let (touched, locked) = cache.on_result(&key, Ok(payload("image/png", vec![1, 2, 3, 4])));
    assert!(!locked);
    assert_eq!(touched.len(), 2);
    assert!(matches!(cache.state(&key), ImageState::Loaded { width: 100, height: 50, .. }));

    // Loaded image is not requested again.
    assert!(cache.request_local("item-3", "docs/a.png", false).is_none());
}

#[test]
fn remote_image_is_never_auto_fetched_by_window_load() {
    let mut state = RowsState::default();
    let step = state.select(Some("s-1".into()));
    let Some(Read::Rows { tag, .. }) = step.reads.first().cloned() else { panic!("expected rows read") };
    let window = RowsWindow {
        rows: vec![TranscriptRowRecord { key: "m1".into(), r#type: "assistant".into(), item_id: "m1".into(), ..Default::default() }],
        items: vec![TranscriptRowItem {
            item_id: "m1".into(),
            revision: 1,
            sequence: 1,
            spec: Some(TranscriptRowSpec {
                annotations: Some(TranscriptTextAnnotations {
                    images: vec![TranscriptImageAnnotation {
                        src: "https://example.com/pic.png".into(),
                        kind: "remote".into(),
                        allowed: true,
                        load_label: "Load image from example.com".into(),
                        load_tooltip: "Contacts example.com".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            }),
            message: Some(TranscriptMessageText { text: "![pic](https://example.com/pic.png)".into(), ..Default::default() }),
        }],
        has_more: false,
        next_before_sequence: 0,
        sequence: 1,
        start_sequence: 1,
        end_sequence: 1,
        partial_turn: false,
    };
    let applied = state.on_window("s-1", tag, Ok(Box::new(window)));
    assert!(applied.reads.iter().all(|r| !matches!(r, Read::RemoteImage { .. })));
    assert!(matches!(state.image_state_remote("https://example.com/pic.png"), ImageState::Idle));

    // Only explicit click triggers a remote read.
    let click_reads = state.request_remote_image("m1", "https://example.com/pic.png");
    assert_eq!(click_reads, vec![Read::RemoteImage { src: "https://example.com/pic.png".into() }]);
}

#[test]
fn lru_evicts_oldest_when_byte_budget_exceeded() {
    let mut cache = ImageCache::default();
    cache.set_scope("ws-1".into(), "main".into());

    let k1 = cache.request_local("i1", "a.png", false).unwrap();
    cache.on_result(&k1, Ok(payload("image/png", vec![0; 24 * 1024 * 1024])));
    let k2 = cache.request_local("i2", "b.png", false).unwrap();
    cache.on_result(&k2, Ok(payload("image/png", vec![0; 24 * 1024 * 1024])));
    // Touch k1 so k2 becomes least-recently-used.
    assert!(cache.request_local("i1", "a.png", false).is_none());

    let k3 = cache.request_local("i3", "c.png", false).unwrap();
    cache.on_result(&k3, Ok(payload("image/png", vec![0; 24 * 1024 * 1024])));

    assert!(cache.total_bytes() <= MAX_IMAGE_CACHE_BYTES);
    assert!(matches!(cache.state(&k2), ImageState::Idle));
    assert!(matches!(cache.state(&k1), ImageState::Loaded { .. }));
    assert!(matches!(cache.state(&k3), ImageState::Loaded { .. }));
}

#[test]
fn lru_evicts_using_decoded_rgba_footprint_for_small_encoded_images() {
    let mut cache = ImageCache::default();
    cache.set_scope("ws-1".into(), "main".into());
    // Each image is tiny when encoded (16 bytes), but 3000x3000 RGBA = ~36 MB decoded.
    let big_dim = || ImagePayload { data: vec![0; 16], media_type: "image/png".into(), width: 3000, height: 3000 };
    let k1 = cache.request_local("i1", "wide1.png", false).unwrap();
    cache.on_result(&k1, Ok(big_dim()));
    assert!(matches!(cache.state(&k1), ImageState::Loaded { .. }));
    assert!(cache.total_bytes() > 32 * 1024 * 1024);

    let k2 = cache.request_local("i2", "wide2.png", false).unwrap();
    cache.on_result(&k2, Ok(big_dim()));
    assert!(cache.total_bytes() <= MAX_IMAGE_CACHE_BYTES);
    assert!(matches!(cache.state(&k1), ImageState::Idle));
    assert!(matches!(cache.state(&k2), ImageState::Loaded { .. }));
}

#[test]
fn unsupported_media_types_including_svg_are_refused() {
    assert_eq!(raster_format("image/png"), Some(ImageFormat::Png));
    assert_eq!(raster_format("image/JPEG; charset=utf-8"), Some(ImageFormat::Jpeg));
    assert_eq!(raster_format("image/gif"), Some(ImageFormat::Gif));
    assert_eq!(raster_format("image/webp"), Some(ImageFormat::Webp));
    assert_eq!(raster_format("image/svg+xml"), None);
    assert_eq!(raster_format("image/bmp"), None);
    assert_eq!(raster_format("application/octet-stream"), None);
    assert_eq!(raster_format(""), None);

    let mut cache = ImageCache::default();
    let k = cache.request_remote("s-1", "i-1", "https://example.com/a.svg", false).unwrap();
    cache.on_result(&k, Ok(payload("image/svg+xml", b"<svg/>".to_vec())));
    assert!(matches!(cache.state(&k), ImageState::Failed));
}

#[test]
fn errors_map_to_failed_without_raw_codes() {
    let mut cache = ImageCache::default();
    for code in [
        "image.remote_rate_limited",
        "image.remote_not_in_session",
        "image.remote_blocked",
        "image.too_large",
        "image.unsupported_type",
    ] {
        let src = format!("https://example.com/{code}.png");
        let k = cache.request_remote("s-1", "i-1", &src, false).unwrap();
        let (_, vault_locked) = cache.on_result(&k, Err(fail(code)));
        assert!(!vault_locked);
        assert!(matches!(cache.state(&k), ImageState::Failed));
    }
}

#[test]
fn vault_lock_clears_entire_cache_and_session_switch_clears_remote() {
    let mut cache = ImageCache::default();
    cache.set_scope("ws-1".into(), "main".into());
    let local = cache.request_local("i1", "local.png", false).unwrap();
    cache.on_result(&local, Ok(payload("image/png", vec![1, 2])));
    let remote = cache.request_remote("s-1", "i2", "https://example.com/r.png", false).unwrap();
    cache.on_result(&remote, Ok(payload("image/png", vec![3, 4])));
    assert_eq!(cache.len(), 2);

    cache.clear_remote();
    assert_eq!(cache.len(), 1);
    assert!(matches!(cache.state(&local), ImageState::Loaded { .. }));
    assert!(matches!(cache.state(&remote), ImageState::Idle));

    // A vendor.vault_locked response clears everything.
    let remote2 = cache.request_remote("s-1", "i3", "https://example.com/r2.png", false).unwrap();
    let (_, vault_locked) = cache.on_result(&remote2, Err(fail(CODE_VAULT_LOCKED)));
    assert!(vault_locked);
    assert!(cache.is_empty());
    assert_eq!(cache.total_bytes(), 0);
}
