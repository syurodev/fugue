//! Sample transcript image states for offscreen screenshots (FUG-554).
//! Compiled only with `--features shots`.

use fugue_hostlink::pb::transcript::{
    TranscriptImageAnnotation, TranscriptMessageText, TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec,
    TranscriptTextAnnotations,
};
use fugue_hostlink::{Handle, ImagePayload, RowsUpdate, RowsWindow};
use gpui::{App, AppContext as _, Entity};

use crate::Transcript;

const SESSION_ID: &str = "shot-images";
const WORKSPACE_ID: &str = "ws-shot";
const ROOT_NAME: &str = "main";
const LOCAL_PATH: &str = "assets/preview.png";
const REMOTE_SRC: &str = "https://cdn.example.com/diagram.png";
const BLOCKED_SRC: &str = "http://internal.local/secret.png";
const FAILED_SRC: &str = "https://cdn.example.com/missing.png";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImagesScene {
    Local,
    RemoteClickToLoad,
    BlockedFailed,
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xffff_ffff;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg() & 0xedb8_8320;
            crc = (crc >> 1) ^ mask;
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b): (u32, u32) = (1, 0);
    for &byte in data {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + data.len());
    let len = u32::try_from(data.len()).unwrap_or(0);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(kind);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
    out
}

/// Generates a valid uncompressed RGB PNG (blue-teal gradient with crisp accent bars) in pure Rust.
fn sample_png(width: u32, height: u32) -> Vec<u8> {
    let mut raw = Vec::with_capacity((width as usize * 3 + 1) * height as usize);
    for y in 0..height {
        raw.push(0); // Filter: None
        for x in 0..width {
            let r = (36 + (x * 110) / width).min(255) as u8;
            let g = (92 + (y * 120) / height).min(255) as u8;
            let b = (168 + ((x + y) * 60) / (width + height)).min(255) as u8;
            let bar = (24..56).contains(&x) && y > height / 2
                || (72..104).contains(&x) && y > height / 3
                || (120..152).contains(&x) && y > height / 4
                || (168..200).contains(&x) && y > height / 6;
            if bar {
                raw.extend_from_slice(&[240, 246, 255]);
            } else {
                raw.extend_from_slice(&[r, g, b]);
            }
        }
    }
    let mut zlib = Vec::with_capacity(raw.len() + 16);
    zlib.extend_from_slice(&[0x78, 0x01]);
    let mut offset = 0;
    while offset < raw.len() {
        let end = (offset + 65_535).min(raw.len());
        let len = (end - offset) as u16;
        let is_last = end == raw.len();
        zlib.push(u8::from(is_last));
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(&raw[offset..end]);
        offset = end;
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB

    let mut png = Vec::with_capacity(zlib.len() + 64);
    png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
    png.extend_from_slice(&png_chunk(b"IHDR", &ihdr));
    png.extend_from_slice(&png_chunk(b"IDAT", &zlib));
    png.extend_from_slice(&png_chunk(b"IEND", &[]));
    png
}

fn scene_item(scene: ImagesScene) -> (String, TranscriptRowSpec) {
    match scene {
        ImagesScene::Local => (
            format!("Here is the rendered chart from the workspace:\n\n![chart]({LOCAL_PATH})"),
            TranscriptRowSpec {
                annotations: Some(TranscriptTextAnnotations {
                    images: vec![TranscriptImageAnnotation {
                        src: LOCAL_PATH.into(),
                        kind: "local".into(),
                        allowed: false,
                        local_path: LOCAL_PATH.into(),
                        fallback_label: "[image: chart · …/assets/preview.png]".into(),
                        fallback_tooltip: "This image could not be shown".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            },
        ),
        ImagesScene::RemoteClickToLoad => (
            format!("Remote architecture diagram (not fetched until clicked):\n\n![diagram]({REMOTE_SRC})"),
            TranscriptRowSpec {
                annotations: Some(TranscriptTextAnnotations {
                    images: vec![TranscriptImageAnnotation {
                        src: REMOTE_SRC.into(),
                        kind: "remote".into(),
                        allowed: true,
                        load_label: "Load image from cdn.example.com".into(),
                        load_tooltip: "Loading requests this image from cdn.example.com via the host.".into(),
                        fallback_label: "[image: diagram]".into(),
                        fallback_tooltip: "This image could not be loaded".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            },
        ),
        ImagesScene::BlockedFailed => (
            format!(
                "Blocked internal image:\n\n![internal]({BLOCKED_SRC})\n\nFailed remote image:\n\n![missing]({FAILED_SRC})"
            ),
            TranscriptRowSpec {
                annotations: Some(TranscriptTextAnnotations {
                    images: vec![
                        TranscriptImageAnnotation {
                            src: BLOCKED_SRC.into(),
                            kind: "blocked".into(),
                            allowed: false,
                            fallback_label: "[image: internal]".into(),
                            fallback_tooltip: "Remote images from this address are blocked.".into(),
                            ..Default::default()
                        },
                        TranscriptImageAnnotation {
                            src: FAILED_SRC.into(),
                            kind: "remote".into(),
                            allowed: true,
                            load_label: "Load image from cdn.example.com".into(),
                            load_tooltip: "Loading requests this image from cdn.example.com via the host.".into(),
                            fallback_label: "[image: missing]".into(),
                            fallback_tooltip: "This image could not be loaded.".into(),
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                }),
                ..Default::default()
            },
        ),
    }
}

/// Builds a live `Transcript` showing one FUG-554 image scene.
pub fn images_transcript(scene: ImagesScene, cx: &mut App) -> Entity<Transcript> {
    let item_id = "img-item-1";
    let (body, spec) = scene_item(scene);
    let window = RowsWindow {
        rows: vec![TranscriptRowRecord { key: item_id.into(), r#type: "assistant".into(), item_id: item_id.into(), ..Default::default() }],
        items: vec![TranscriptRowItem {
            item_id: item_id.into(),
            revision: 1,
            sequence: 1,
            spec: Some(spec),
            message: Some(TranscriptMessageText { text: body, ..Default::default() }),
        }],
        has_more: false,
        next_before_sequence: 0,
        sequence: 1,
        start_sequence: 1,
        end_sequence: 1,
        partial_turn: false,
    };
    let entity = cx.new(|cx| Transcript::live(Handle::closed(), cx));
    entity.update(cx, |t, cx| {
        t.seed(SESSION_ID, window, cx);
        t.set_image_scope(WORKSPACE_ID.into(), ROOT_NAME.into());
        match scene {
            ImagesScene::Local => {
                let png = sample_png(280, 140);
                t.request_local_image(item_id, LOCAL_PATH);
                t.apply_rows(
                    RowsUpdate::LocalImage {
                        session_id: SESSION_ID.into(),
                        workspace_id: WORKSPACE_ID.into(),
                        root_name: ROOT_NAME.into(),
                        path: LOCAL_PATH.into(),
                        result: Ok(ImagePayload { data: png, media_type: "image/png".into(), width: 280, height: 140 }),
                    },
                    cx,
                );
            }
            ImagesScene::RemoteClickToLoad => {
                // Intentionally left Idle: never auto-fetch remote images!
            }
            ImagesScene::BlockedFailed => {
                t.request_remote_image(item_id, FAILED_SRC, cx);
                t.apply_rows(
                    RowsUpdate::RemoteImage {
                        session_id: SESSION_ID.into(),
                        src: FAILED_SRC.into(),
                        result: Err(fugue_hostlink::RpcFailure { code: "image.remote_rate_limited".into() }),
                    },
                    cx,
                );
            }
        }
    });
    entity
}
