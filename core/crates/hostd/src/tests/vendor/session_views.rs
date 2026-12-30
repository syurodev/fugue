//! `fugue_view_image` over the runtime: who is shown which image, before and after its row is
//! written, after a restart, and what is refused.

use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_platform::redact::Secret;
use fugue_proto::generated::fugue::sessiontools::v1 as pb;
use fugue_rpc::CallContext;
use fugue_vendor_contract::Attachment;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};

use super::session_tools::{started, Served, PID};
use super::*;
use crate::services::images;
use crate::services::sessiontools::{VIEWS, VIEW_IMAGE};

/// Each pixel says where it is.
fn design() -> Vec<u8> {
    png_of(3000, 200)
}

fn png_of(width: u32, height: u32) -> Vec<u8> {
    let image = RgbImage::from_fn(width, height, |x, y| Rgb([(x % 251) as u8, y as u8, 7]));
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(image).write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn id() -> String {
    images::image_id(&design())
}

async fn send_design(host: &Host, session: &str) {
    let file =
        Attachment { name: "design.png".to_owned(), media_type: "image/png".to_owned(), data: Arc::new(design()), note: String::new() };
    let message = ops::Message { session_id: session.to_owned(), text: "look".to_owned(), attachments: vec![file], files: Vec::new() };
    host.service.send_command("send-image", message).await.unwrap();
}

async fn call(served: &Served, ctx: CallContext, arguments: &str) -> pb::CallToolResponse {
    let request = pb::CallToolRequest { name: VIEW_IMAGE.to_owned(), arguments: arguments.into(), ..Default::default() };
    served.tools.call_tool(ctx, request).await.unwrap()
}

fn region(id: &str, x: i64, y: i64, width: i64, height: i64) -> String {
    format!(r#"{{"id":"{id}","x":{x},"y":{y},"width":{width},"height":{height}}}"#)
}

/// Attached as the bridge of the running `session` would be.
async fn attached(host: &Host, token: &Secret<String>, conn: u64) -> (Served, CallContext) {
    let served = Served::over(host);
    served.attach(conn, token, Some(PID)).await.unwrap();
    let ctx = served.connection(conn, Some(PID));
    (served, ctx)
}

/// The pixels 2000..2100 x 50..90 of the original.
async fn assert_shows_the_region(served: &Served, ctx: CallContext) {
    let answer = call(served, ctx, &region(&id(), 2000, 50, 100, 40)).await;
    assert!(!answer.is_error, "{}", answer.text);
    let told = format!("File: design.png\nImage {}, 3000x200 pixels. The region x=2000 y=50 width=100 height=40, shown at 100x40.", id());
    assert_eq!(answer.text, told);
    let [shown] = answer.images.as_slice() else { panic!("one image") };
    assert_eq!(shown.mime_type, "image/png");
    let shown = image::load_from_memory_with_format(&shown.data, ImageFormat::Png).unwrap().into_rgb8();
    assert_eq!(shown.dimensions(), (100, 40));
    assert_eq!(shown[(3, 4)].0, [(2003 % 251) as u8, 54, 7]);
}

async fn end_turn(host: &Host, session: &str) {
    host.vendor.emit(completed("turn-1"));
    host.until(session, of("VendorTurnEnded")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_region_is_shown_in_the_turn_and_after_it_from_the_kept_row() {
    let host = Host::start().await;
    let (session, token) = started(&host, "start-1", PID).await;
    let (served, ctx) = attached(&host, &token, 1).await;
    assert!(served.tools.list_tools(ctx).unwrap().tools.iter().any(|tool| tool.name == VIEW_IMAGE));
    send_design(&host, &session).await;
    assert!(host.transcripts.originals().get(&session, &id()).is_some(), "held while the turn runs");
    assert_shows_the_region(&served, ctx).await;
    end_turn(&host, &session).await;
    assert!(host.transcripts.originals().get(&session, &id()).is_none(), "the held one goes with the turn");
    assert_shows_the_region(&served, ctx).await;
    assert!(!host.log().contains(&id()), "an id is in the log");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_held_original_answers_before_any_row_names_it() {
    let host = Host::start().await;
    let (session, token) = started(&host, "start-1", PID).await;
    let (served, ctx) = attached(&host, &token, 1).await;
    let data = Arc::new(design());
    host.transcripts.originals().put(&session, [(id().as_str(), "design.png", &data)].into_iter());
    assert_shows_the_region(&served, ctx).await;
    host.transcripts.originals().clear(&session);
    let answer = call(&served, ctx, &region(&id(), 0, 0, 10, 10)).await;
    assert_eq!((answer.is_error, answer.text.as_str()), (true, "there is no image with that id in this session"));
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_session_sees_its_image_after_a_restart() {
    let host = Host::start().await;
    let (session, _) = started(&host, "start-1", PID).await;
    host.report_handle(&session).await;
    send_design(&host, &session).await;
    end_turn(&host, &session).await;
    host.service.close_command("close-1", &session).await.unwrap();
    let host = host.restart().await;
    let target = ops::Target { workspace_id: String::new(), root_name: String::new(), profile: start::Profile::default() };
    host.service.resume_command("resume-1", &session, target).await.unwrap();
    let token = host.vendor.specs.lock().unwrap().last().unwrap().session_token.clone();
    let (served, ctx) = attached(&host, &token, 1).await;
    assert_shows_the_region(&served, ctx).await;
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_image_of_another_session_is_not_there() {
    let host = Host::start().await;
    let (session, _) = started(&host, "start-1", PID).await;
    send_design(&host, &session).await;
    end_turn(&host, &session).await;
    host.service.close_command("close-1", &session).await.unwrap();
    let (_, token) = started(&host, "start-2", PID).await;
    let (served, ctx) = attached(&host, &token, 1).await;
    let answer = call(&served, ctx, &region(&id(), 0, 0, 10, 10)).await;
    assert!(answer.is_error && answer.images.is_empty(), "{}", answer.text);
    assert_eq!(answer.text, "there is no image with that id in this session");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_locked_vault_shows_nothing_and_holds_nothing() {
    let host = Host::start().await;
    let (session, _) = started(&host, "start-1", PID).await;
    send_design(&host, &session).await;
    host.data.vault.lock();
    assert!(host.transcripts.originals().get(&session, &id()).is_none(), "held over a lock");
    let limits = host.service.image_limits().unwrap();
    let refused = images::view(&host.transcripts, &session, &id(), [0, 0, 10, 10], limits).await;
    assert_eq!(refused.err().as_deref(), Some("the vault is locked"));
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_original_over_the_budget_of_the_session_is_said_to_be_gone() {
    let host = Host::start().await;
    let (session, token) = started(&host, "start-1", PID).await;
    let full = format!("UPDATE vendor_sessions SET payload_bytes={} WHERE session_id='{session}'", 512_u64 << 20);
    host.data.store.call(move |conn| conn.execute_batch(&full).map_err(|err| db_error("fill", err))).await.unwrap();
    send_design(&host, &session).await;
    end_turn(&host, &session).await;
    let (served, ctx) = attached(&host, &token, 1).await;
    let answer = call(&served, ctx, &region(&id(), 0, 0, 10, 10)).await;
    assert_eq!(answer.text, "the original of that image is no longer kept; work from the overview");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_shown_is_answered_in_words_the_model_can_act_on() {
    let host = Host::start().await;
    let (session, token) = started(&host, "start-1", PID).await;
    send_design(&host, &session).await;
    let (served, ctx) = attached(&host, &token, 1).await;
    let outside = call(&served, ctx, &region(&id(), 3000, 0, 10, 10)).await;
    assert!(outside.is_error && outside.text.contains("3000x200") && outside.text.contains("0 to 2999"), "{}", outside.text);
    for arguments in [r#"{"id":"x"}"#, r#"{"id":1,"x":0,"y":0,"width":1,"height":1}"#, r#"{"id":"x","x":0.5,"y":0,"width":1,"height":1}"#] {
        let answer = call(&served, ctx, arguments).await;
        assert!(answer.is_error && answer.text.contains("integers"), "{arguments}: {}", answer.text);
    }
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_looks_of_a_turn_are_bounded_and_the_next_turn_starts_anew() {
    let host = Host::start().await;
    let (session, token) = started(&host, "start-1", PID).await;
    send_design(&host, &session).await;
    let (served, ctx) = attached(&host, &token, 1).await;
    let binding = served.tools.tool_caller(ctx).unwrap();
    let run = host.service.tokens().limits(&binding).unwrap();
    let turn = host.service.current_turn(&session);
    assert!(!turn.is_empty());
    for _ in 0..VIEWS {
        assert!(run.view(&turn));
    }
    let answer = call(&served, ctx, &region(&id(), 0, 0, 10, 10)).await;
    assert_eq!(answer.text, "too many image views in this turn; answer from what you have seen");
    end_turn(&host, &session).await;
    assert_shows_the_region(&served, ctx).await;
    host.stop().await;
}

/// Holds the one decode place, so that a look waits in it, and runs `act` while it does.
async fn during_a_look(served: &Served, ctx: CallContext, act: impl FnOnce()) -> pb::CallToolResponse {
    let place = images::place().await.unwrap();
    let arguments = region(&id(), 0, 0, 10, 10);
    let looked =
        tokio::time::timeout(Duration::from_secs(5), async { tokio::join!(call(served, ctx, &arguments), async { act() }).0 }).await;
    drop(place);
    let Ok(answer) = looked else { panic!("the look did not end") };
    answer
}

#[tokio::test(flavor = "multi_thread")]
async fn a_look_ends_when_the_turn_is_stopped() {
    let host = Host::start().await;
    let (session, token) = started(&host, "start-1", PID).await;
    send_design(&host, &session).await;
    let (served, ctx) = attached(&host, &token, 1).await;
    let live = host.service.clone();
    let of = session.clone();
    let stop = move || {
        tokio::spawn(async move { live.interrupt_command("stop-1", &of).await.unwrap() });
    };
    let answer = during_a_look(&served, ctx, stop).await;
    assert_eq!((answer.is_error, answer.text.as_str()), (true, "the turn was stopped"));
    assert!(answer.images.is_empty());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_look_ends_when_the_vault_locks() {
    let host = Host::start().await;
    let (session, token) = started(&host, "start-1", PID).await;
    send_design(&host, &session).await;
    let (served, ctx) = attached(&host, &token, 1).await;
    let vault = host.data.vault.clone();
    let answer = during_a_look(&served, ctx, move || vault.lock()).await;
    assert_eq!((answer.is_error, answer.text.as_str()), (true, "the vault is locked"));
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_vault_locked_during_the_decode_shows_nothing() {
    let host = Host::start().await;
    let (session, _) = started(&host, "start-1", PID).await;
    send_design(&host, &session).await;
    let limits = host.service.image_limits().unwrap();
    let vault = host.data.vault.clone();
    host.transcripts.before_attachment_answer(move || vault.lock());
    let refused = images::view(&host.transcripts, &session, &id(), [0, 0, 10, 10], limits).await;
    assert_eq!(refused.err().as_deref(), Some("the vault is locked"));
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    host.stop().await;
}

/// The original is read once the place is free: a look that waits holds no copy of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_look_that_waits_has_read_nothing() {
    let host = Host::start().await;
    let (session, _) = started(&host, "start-1", PID).await;
    let data = Arc::new(design());
    host.transcripts.originals().put(&session, [(id().as_str(), "design.png", &data)].into_iter());
    let limits = host.service.image_limits().unwrap();
    let place = images::place().await.unwrap();
    let wanted = id();
    let (refused, ()) = tokio::join!(images::view(&host.transcripts, &session, &wanted, [0, 0, 10, 10], limits), async {
        host.transcripts.originals().clear(&session);
        drop(place);
    });
    assert_eq!(refused.err().as_deref(), Some("there is no image with that id in this session"));
    host.stop().await;
}

/// An image the running turn did not have leaves again with the steer the vendor refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_steer_drops_its_originals() {
    let host = Host::start().await;
    let (session, _) = started(&host, "start-1", PID).await;
    send_design(&host, &session).await;
    let other = Arc::new(png_of(64, 64));
    let file = |data: &Arc<Vec<u8>>| Attachment {
        name: "other.png".to_owned(),
        media_type: "image/png".to_owned(),
        data: Arc::clone(data),
        note: String::new(),
    };
    let message = ops::Message { session_id: session.clone(), text: "and".to_owned(), attachments: vec![file(&other)], files: Vec::new() };
    *host.vendor.steer_refused.lock().unwrap() = Some(fugue_vendor_contract::turn_not_running);
    host.service.steer_command("steer-1", message).await.unwrap_err();
    assert!(host.transcripts.originals().get(&session, &images::image_id(&other)).is_none(), "held after the refusal");
    assert!(host.transcripts.originals().get(&session, &id()).is_some(), "the running turn's image went");
    host.stop().await;
}

/// Deeper than the app draws, and not too large to scale down: the note offers the tool, so the
/// original is kept for it.
#[tokio::test(flavor = "multi_thread")]
async fn an_overviewed_image_the_app_cannot_draw_can_still_be_looked_at() {
    let host = Host::start().await;
    let (session, token) = started(&host, "start-1", PID).await;
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageLuma16(image::ImageBuffer::new(6000, 4300)).write_to(&mut out, ImageFormat::Png).unwrap();
    let deep = out.into_inner();
    let file =
        Attachment { name: "deep.png".to_owned(), media_type: "image/png".to_owned(), data: Arc::new(deep.clone()), note: String::new() };
    let message = ops::Message { session_id: session.clone(), text: "look".to_owned(), attachments: vec![file], files: Vec::new() };
    host.service.send_command("send-1", message).await.unwrap();
    assert!(host.vendor.files.lock().unwrap().last().unwrap()[0].note.contains(VIEW_IMAGE));
    end_turn(&host, &session).await;
    let (served, ctx) = attached(&host, &token, 1).await;
    let answer = call(&served, ctx, &region(&images::image_id(&deep), 0, 0, 100, 100)).await;
    assert!(!answer.is_error, "{}", answer.text);
    let items = host.transcripts.records().transcript(&session, 0, 100).await.unwrap();
    let item = items.iter().find(|item| item.kind == "user_message").unwrap();
    let read = host.transcripts.message_attachment(&session, &item.id, 0).await;
    assert_eq!(read.map(drop).map_err(|err| err.code()), Err(Code::TranscriptItemNotOpenable));
    host.stop().await;
}
