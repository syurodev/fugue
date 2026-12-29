//! The one reader of the CLI's stdout. It reads to the end of the stream on every path, or a stop
//! would report the pipe as held open.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_process::{LineReader, OutputPipe, ReadError};
use fugue_vendor_contract::{session_closed, Observation};
use serde::Deserialize;
use tokio::sync::oneshot;

use super::events::Cursor;
use super::shared::{lock, Answer, Phase, Shared};
use super::start::STOP_INTERRUPT_ID;
use crate::TITLE_ID_PREFIX;

/// How long a title generation may take.
const TITLE_TIMEOUT: Duration = Duration::from_secs(30);

/// Tells the start that the CLI is ready, or why it is not.
pub(super) struct Handshake {
    pub(super) init_id: String,
    pub(super) ready: Option<oneshot::Sender<Result<(), Error>>>,
}

impl Handshake {
    fn tell(&mut self, result: Result<(), Error>) {
        if let Some(ready) = self.ready.take() {
            let _ = ready.send(result);
        }
    }
}

pub(super) async fn run(shared: Arc<Shared>, mut lines: LineReader<OutputPipe>, mut handshake: Handshake) {
    let done = shared.reader_done.clone().drop_guard();
    let mut cursor = Cursor::default();
    let end = loop {
        let line = match lines.read_line().await {
            Ok(line) => line,
            Err(end) => break end,
        };
        if shared.closing.is_cancelled() {
            // Of a closing session only the answer to its stop's interrupt is looked for, and what completes a block
            // that is open.
            note_stop_answer(&shared, &line);
            lock(&shared.normalizer).normalize_closing(&line);
            continue;
        }
        // A line that is no frame is dropped; the stream goes on.
        let (mut observation, started, refusal, dropped) = {
            let mut normalizer = lock(&shared.normalizer);
            let Ok(observation) = normalizer.normalize(&line) else { continue };
            let dropped = shared.dropped.load(Ordering::SeqCst);
            (observation, normalizer.take_started_stream(), normalizer.take_refusal(), dropped)
        };
        if let Some((id, line)) = refusal {
            refuse(&shared, &mut observation, &id, line);
        }
        if let Some(item_id) = started {
            cursor.forget(&item_id);
        }
        route(&shared, &observation, &mut handshake);
        if let Some(queued) = cursor.queue(observation) {
            shared.publish(queued.read_after(dropped)).await;
        }
    };

    let too_large = matches!(end, ReadError::TooLarge);
    {
        let mut state = shared.state();
        state.frame_too_large |= too_large;
        state.phase = Phase::Closed;
        state.end_turn();
        state.own_done.cancel();
        // Dropping the senders ends every wait for an answer.
        state.waiters.clear();
        state.pending.clear();
        handshake.tell(Err(if too_large {
            state.closed_error()
        } else {
            Error::new(Code::Internal, "claude session failed before the handshake")
        }));
    }
    {
        let mut normalizer = lock(&shared.normalizer);
        normalizer.close();
        let observation = normalizer.finish();
        // Beside the queue, which a closing session does not wait for: the cut-off answer must not be lost with it.
        // Kept under the normalizer's lock, so that a lock of the vault finds the text in one of the two.
        if observation != Observation::default() {
            *lock(&shared.last) = Some(observation);
        }
    }
    lock(&shared.events).take();
    // The rest of an unreadable stream means nothing: the stop order ends it, while it is read to
    // the end so that the pipe is not reported as held.
    if too_large {
        // Cut short, as every stop of this session, when a shutdown runs out of patience.
        let stopping = shared.hurry.clone();
        // The stop's interrupt is answered in what follows the frame: the reader finds the next line.
        let drain = async {
            loop {
                match lines.read_line().await {
                    Ok(line) => note_stop_answer(&shared, &line),
                    Err(ReadError::End | ReadError::Failed(_)) => break,
                    Err(_) => {}
                }
            }
        };
        tokio::join!(shared.process.stop(&stopping), drain);
    }
    drop(done);
}

fn note_stop_answer(shared: &Shared, line: &[u8]) {
    if answers_stop(line) {
        shared.stop_ask.answered.cancel();
    }
}

/// Only the envelope counts: the id in any other text of the CLI, a tool's output for one, is no
/// answer.
fn answers_stop(line: &[u8]) -> bool {
    #[derive(Deserialize)]
    struct Line {
        #[serde(rename = "type")]
        kind: String,
        response: Response,
    }
    #[derive(Deserialize)]
    struct Response {
        request_id: String,
    }
    serde_json::from_slice::<Line>(line).is_ok_and(|line| line.kind == "control_response" && line.response.request_id == STOP_INTERRUPT_ID)
}

/// Answers a request nobody will be asked about. Its own task writes, so that a CLI that reads
/// nothing cannot stop the reading; past the limit it is flooding and gets no answer.
fn refuse(shared: &Arc<Shared>, observation: &mut Observation, id: &str, line: Vec<u8>) {
    {
        let mut state = shared.state();
        // What waited under this id is answered by this line: the host ends its card.
        if state.pending.remove(id) {
            state.withdrawn.insert(id);
            id.clone_into(&mut observation.cancelled_request_id);
        }
        state.answered.insert(id);
    }
    let Ok(place) = Arc::clone(&shared.refusals).try_acquire_owned() else { return };
    let shared = Arc::clone(shared);
    tokio::spawn(async move {
        // Only a session that is gone fails here, and then nothing waits.
        let _ = shared.write_line(line).await;
        drop(place);
    });
}

/// Feeds the session state from one observation, before the host is told of it.
fn route(shared: &Arc<Shared>, observation: &Observation, handshake: &mut Handshake) {
    // Taken as soon as it is routed, with or without a waiter.
    let payload = observation.control_response.as_ref().and_then(|r| lock(&shared.normalizer).take_control_answer(&r.request_id));
    let mut state = shared.state();
    // In the order of the CLI's output, so that the newest report stands.
    if !observation.permission_mode.is_empty() {
        state.mode.clone_from(&observation.permission_mode);
        state.mode_reports += 1;
    }
    if let Some(init) = &observation.init {
        (state.send_now, state.cancel_queued) = (init.send_now, init.cancel_queued);
        if state.phase == Phase::Starting {
            state.phase = Phase::Ready;
        }
        handshake.tell(Ok(()));
    }
    if let Some(request) = &observation.server_request {
        state.pending.insert(&request.request_id);
    }
    if !observation.cancelled_request_id.is_empty() {
        if state.pending.remove(&observation.cancelled_request_id) {
            state.withdrawn.insert(&observation.cancelled_request_id);
        }
        if let Some(echo) = state.echoes.remove(&observation.cancelled_request_id) {
            echo.cancel();
        }
    }
    if let Some(response) = &observation.control_response {
        if let Some(echo) = state.echoes.remove(&response.request_id) {
            echo.cancel();
        }
        if response.request_id == handshake.init_id {
            if response.subtype != "success" {
                // The vendor's own error text stays out of the error.
                handshake.tell(Err(Error::new(Code::FailedPrecondition, "claude rejected the initialize control request")));
            } else {
                if state.phase == Phase::Starting {
                    state.phase = Phase::Ready;
                }
                handshake.tell(Ok(()));
            }
        } else if let Some(waiter) = state.waiters.remove(&response.request_id) {
            let answer = Answer { response: response.clone(), mode: observation.permission_mode.clone(), payload };
            let _ = waiter.send(answer);
        }
    }
    if let Some(end) = &observation.turn_end {
        if state.phase == Phase::Running && end.turn_id == state.turn {
            state.phase = Phase::Ready;
            state.end_turn();
        }
        // The end of a dropped message's turn leaves the CLI's own turn running.
        if lock(&shared.normalizer).own_turn().is_empty() {
            state.own_done.cancel();
        }
    }
    drop(state);
    let title = lock(&shared.titler).observe(observation);
    if let Some(request) = title {
        generate_title(shared, request);
    }
}

/// Asks the CLI for a session title on its own task; it never holds up a prompt or a turn.
pub(super) fn generate_title(shared: &Arc<Shared>, request: crate::TitleRequest) {
    let shared = Arc::clone(shared);
    tokio::spawn(async move {
        let title = ask_title(&shared, &request.description).await.ok().flatten();
        let published = lock(&shared.titler).answered(request.epoch, title.as_deref());
        if let Some(title) = published {
            let observation = Observation { title, ..Observation::default() };
            if let Some(queued) = Cursor::default().queue(observation) {
                shared.publish(queued).await;
            }
        }
    });
}

async fn ask_title(shared: &Arc<Shared>, description: &str) -> Result<Option<String>, Error> {
    let request = crate::ControlRequest::GenerateSessionTitle { description, persist: true };
    let answer = shared.request(TITLE_ID_PREFIX, &request, TITLE_TIMEOUT, "session title request").await?;
    let payload = answer.payload.ok_or_else(session_closed)?;
    crate::title_answer(payload.reveal(), shared.redactor.as_ref())
}

#[cfg(test)]
mod tests {
    use super::answers_stop;

    #[test]
    fn only_the_answer_to_the_stop_interrupt_counts() {
        let answer = br#"{"type":"control_response","response":{"subtype":"success","request_id":"req-stop-interrupt"}}"#;
        assert!(answers_stop(answer));
        for line in [
            r#"{"type":"user","message":{"role":"user","content":"req-stop-interrupt"}}"#,
            r#"{"type":"control_response","response":{"subtype":"error","request_id":"req-1","error":"req-stop-interrupt"}}"#,
            r#"{"type":"control_response","response":{"subtype":"success","request_id":"req-stop-interrupt-2"}}"#,
            r#"{"type":"system","response":{"request_id":"req-stop-interrupt"}}"#,
            r#"a tool printed req-stop-interrupt"#,
        ] {
            assert!(!answers_stop(line.as_bytes()), "{line}");
        }
    }
}
