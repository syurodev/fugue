//! Every write the host refuses with its own sentence sends that sentence before its answer (FUG-666). The host here
//! speaks just enough HTTP/2 to refuse each call, so `dispatch` runs as it does against a real one.

use std::fs;
use std::os::unix::fs::PermissionsExt;

use base64::engine::general_purpose::STANDARD_NO_PAD;
use base64::Engine as _;
use prost::Message as _;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};

use super::*;
use crate::pb::host::ErrorDetail;
use crate::transport::Link;

const SENTENCE: &str = "The session was busy, so nothing was sent. Try again.";

const DATA: u8 = 0;
const HEADERS: u8 = 1;
const SETTINGS: u8 = 4;
const END_STREAM: u8 = 1;
const ACK: u8 = 1;
const END_HEADERS: u8 = 4;
/// HPACK's static entry `:status: 400`.
const STATUS_400: u8 = 0x8c;

async fn put(stream: &mut UnixStream, kind: u8, flags: u8, id: u32, payload: &[u8]) -> std::io::Result<()> {
    let length = u32::try_from(payload.len()).unwrap().to_be_bytes();
    let mut frame = vec![length[1], length[2], length[3], kind, flags];
    frame.extend(id.to_be_bytes());
    frame.extend(payload);
    stream.write_all(&frame).await
}

/// Answers every request on `stream` with `body` and the status 400, until the client is gone.
async fn refuse_all(mut stream: UnixStream, body: String) -> std::io::Result<()> {
    let mut preface = [0; 24];
    stream.read_exact(&mut preface).await?;
    put(&mut stream, SETTINGS, 0, 0, &[]).await?;
    loop {
        let mut head = [0; 9];
        stream.read_exact(&mut head).await?;
        let [a, b, c, kind, flags, id @ ..] = head;
        let mut payload = vec![0; u32::from_be_bytes([0, a, b, c]) as usize];
        stream.read_exact(&mut payload).await?;
        let id = u32::from_be_bytes(id);
        if kind == SETTINGS && flags & ACK == 0 {
            put(&mut stream, SETTINGS, ACK, 0, &[]).await?;
        }
        if matches!(kind, DATA | HEADERS) && flags & END_STREAM != 0 {
            put(&mut stream, HEADERS, END_HEADERS, id, &[STATUS_400]).await?;
            put(&mut stream, DATA, END_STREAM, id, body.as_bytes()).await?;
        }
    }
}

/// A client of a host that refuses everything, on a socket of the test's own.
pub(crate) async fn refusing_host() -> (tempfile::TempDir, HostClient) {
    let dir = tempfile::tempdir().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let socket = dir.path().join("host.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
    let detail = ErrorDetail { code: "vendor.session_state".into(), user_message: SENTENCE.into(), ..Default::default() };
    let value = STANDARD_NO_PAD.encode(detail.encode_to_vec());
    let body = format!(r#"{{"code":"failed_precondition","details":[{{"type":"fugue.host.v1.ErrorDetail","value":"{value}"}}]}}"#);
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        // It ends with the client's connection.
        let _ = refuse_all(stream, body).await;
    });
    let link = Link::connect(&socket).await.unwrap();
    (dir, HostClient::over(link))
}

#[tokio::test]
async fn every_refused_write_sends_the_hosts_sentence_before_its_answer() {
    let (_dir, client) = refusing_host().await;
    let (c, s) = (|| "c".to_owned(), || "s".to_owned());
    let t = || "text".to_owned();
    let writes = [
        (Write::Send, ComposerCommand::Send { command_id: c(), session_id: s(), text: t(), files: vec![] }),
        (Write::Steer, ComposerCommand::Steer { command_id: c(), session_id: s(), text: t(), files: vec![] }),
        (Write::QueuePrompt, ComposerCommand::QueuePrompt { command_id: c(), session_id: s(), text: t(), files: vec![] }),
        (Write::Resume, ComposerCommand::Resume { command_id: c(), session_id: s() }),
        (Write::Close, ComposerCommand::Close { command_id: c(), session_id: s() }),
        (Write::SetMode, ComposerCommand::SetMode { command_id: c(), session_id: s(), mode: "plan".into() }),
        (Write::SetModel, ComposerCommand::SetModel { command_id: c(), session_id: s(), model: "m".into() }),
        (Write::SetEffort, ComposerCommand::SetEffort { command_id: c(), session_id: s(), effort: "high".into() }),
    ];
    for (op, command) in writes {
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        dispatch(&client, &Updates::new(tx), command);
        let first = rx.recv().await;
        let Some(Update::Composer(ComposerUpdate::Line { session_id, text })) = first else { panic!("{op:?}: no line before the answer") };
        assert_eq!((session_id.as_str(), text.as_str()), ("s", SENTENCE), "{op:?}");
        let Some(Update::Composer(ComposerUpdate::Written { op: written, result, .. })) = rx.recv().await else {
            panic!("{op:?}: no answer")
        };
        assert_eq!((written, result.map_err(|failure| failure.code)), (op, Err("vendor.session_state".to_owned())));
    }
}

/// A new session has no composer for a `Line` yet: the sentence goes with the start's answer.
#[tokio::test]
async fn a_refused_first_send_carries_the_hosts_sentence() {
    let (_dir, client) = refusing_host().await;
    let started = first_send(&client, "s".into(), "c".into(), "text".into(), vec![]).await;
    assert_eq!(
        (started.said.as_deref(), started.sent.map_err(|failure| failure.code)),
        (Some(SENTENCE), Err("vendor.session_state".into()))
    );
}
