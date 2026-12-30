//! A large image on its way to the vendor: what the adapter gets, what the transcript keeps and
//! what a refusal leaves behind.

use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use fugue_platform::errcode::Code;
use fugue_proto::generated::fugue::host::v1::ErrorDetail;
use fugue_vendor_contract::Attachment;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};

use super::*;
use crate::services::images;

fn design() -> Vec<u8> {
    let image = RgbImage::from_fn(3544, 2000, |x, y| Rgb([(x % 251) as u8, (y % 241) as u8, 7]));
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(image).write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn message(session: &str, name: &str, media_type: &str, data: Vec<u8>) -> ops::Message {
    let file = Attachment { name: name.to_owned(), media_type: media_type.to_owned(), data: Arc::new(data), note: String::new() };
    ops::Message { session_id: session.to_owned(), text: "look".to_owned(), attachments: vec![file], files: Vec::new() }
}

fn last_files(host: &Host) -> Vec<Attachment> {
    host.vendor.files.lock().unwrap().last().unwrap().clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_vendor_gets_the_overview_and_the_transcript_keeps_the_original() {
    let host = Host::start().await;
    let session = host.session().await;
    let original = design();
    host.service.send_command("send-1", message(&session, "design.png", "image/png", original.clone())).await.unwrap();
    let files = last_files(&host);
    let [shown] = files.as_slice() else { panic!("one file") };
    assert!(fugue_imagehdr::inspect(&shown.data).unwrap().width < 3544);
    assert!(shown.note.contains(&images::image_id(&original)) && shown.note.contains("fugue_view_image"), "{}", shown.note);
    let line = fugue_claude::user_message("u", "look", std::slice::from_ref(shown)).unwrap();
    assert!(line.len() < fugue_process::MAX_FRAME_SIZE);
    let records = host.transcripts.records();
    let items = records.transcript(&session, 0, 100).await.unwrap();
    let item = items.iter().find(|item| item.kind == "user_message").unwrap();
    let read = host.transcripts.message_attachment(&session, &item.id, 0).await.unwrap();
    assert_eq!((read.data, read.width), (original.clone(), 3544));
    // The same command again is answered and sends nothing.
    host.service.send_command("send-1", message(&session, "design.png", "image/png", original)).await.unwrap();
    assert_eq!(host.vendor.sent().len(), 1);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_steer_is_fitted_as_a_send_is() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    host.service.steer_command("steer-1", message(&session, "design.png", "image/png", design())).await.unwrap();
    assert!(!last_files(&host)[0].note.is_empty());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_message_leaves_no_turn_and_no_row() {
    let host = Host::start().await;
    let session = host.session().await;
    let before = host.journal(&session).await.len();
    let large = message(&session, "large.pdf", "application/pdf", vec![b'x'; 7 << 20]);
    let failed = host.service.send_command("send-1", large).await.unwrap_err();
    assert_eq!(failed.code, Code::VendorAttachmentTooLarge);
    assert!(failed.message().starts_with("\"large.pdf\" is too large to send"), "{}", failed.message());
    assert!(host.vendor.sent().is_empty());
    assert_eq!(host.journal(&session).await.len(), before, "a turn was started");
    assert!(host.transcripts.records().transcript(&session, 0, 100).await.unwrap().is_empty());
    let answer = failed.rpc();
    assert!(!answer.message().contains("large.pdf"), "{}", answer.message());
    // The sentence with the file reaches the user all the same.
    let base64 = base64::engine::general_purpose::STANDARD_NO_PAD;
    let detail = base64.decode(&answer.proto_detail().unwrap().encoded).unwrap();
    let detail = fugue_rpc::decode_message::<ErrorDetail>(&detail).unwrap();
    assert!(detail.user_message.starts_with("\"large.pdf\" is too large to send"), "{}", detail.user_message);
    // The command id is free for the message without the file.
    host.send("send-1", &session, "look").await.unwrap();
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_while_the_images_are_scaled_down_keeps_the_message_back() {
    let host = Host::start().await;
    let session = host.session().await;
    let before = host.journal(&session).await.len();
    let place = images::place().await.unwrap();
    let large = message(&session, "design.png", "image/png", design());
    let both = async {
        tokio::join!(host.service.send_command("send-1", large), async {
            while !host.service.preparing.busy(&session) {
                tokio::task::yield_now().await;
            }
            host.service.interrupt_command("stop-1", &session).await.unwrap();
        })
    };
    // The decode place stays taken: only the Stop can end the send.
    let ended = tokio::time::timeout(Duration::from_secs(5), both).await;
    let Ok((sent, ())) = ended else { panic!("the send did not end") };
    drop(place);
    assert_eq!(sent.unwrap_err().code, Code::Canceled);
    assert!(host.vendor.sent().is_empty());
    assert_eq!(host.journal(&session).await.len(), before, "a turn was started");
    assert!(host.transcripts.records().transcript(&session, 0, 100).await.unwrap().is_empty());
    // Nothing was claimed: the same command sends it.
    host.service.send_command("send-1", message(&session, "design.png", "image/png", design())).await.unwrap();
    assert_eq!(host.vendor.sent().len(), 1);
    host.stop().await;
}

/// Between the scaling and the turn the session may be starting again, with no run to stop.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_while_the_session_resumes_keeps_the_scaled_message_back() {
    let host = Host::start().await;
    let session = host.session().await;
    host.report_handle(&session).await;
    host.service.close_command("close-1", &session).await.unwrap();
    host.vendor.start_gate.hold();
    let large = message(&session, "design.png", "image/png", design());
    let (sent, ()) = tokio::join!(host.service.send_command("send-1", large), async {
        host.vendor.start_gate.entered.notified().await;
        host.service.interrupt_command("stop-1", &session).await.unwrap();
        host.vendor.start_gate.release();
    });
    assert_eq!(sent.unwrap_err().code, Code::Canceled);
    assert!(host.vendor.sent().is_empty());
    assert!(host.transcripts.records().transcript(&session, 0, 100).await.unwrap().is_empty());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_close_while_the_images_are_scaled_down_ends_the_send() {
    let host = Host::start().await;
    let session = host.session().await;
    let place = images::place().await.unwrap();
    let large = message(&session, "design.png", "image/png", design());
    let both = async {
        tokio::join!(host.service.send_command("send-1", large), async {
            while !host.service.preparing.busy(&session) {
                tokio::task::yield_now().await;
            }
            host.service.close_command("close-1", &session).await.unwrap();
        })
    };
    let ended = tokio::time::timeout(Duration::from_secs(5), both).await;
    let Ok((sent, ())) = ended else { panic!("the send did not end") };
    drop(place);
    assert!(sent.is_err());
    assert!(host.vendor.sent().is_empty());
    host.stop().await;
}
