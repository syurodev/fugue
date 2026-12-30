//! The pixel work of the host on attached images: the id an image goes by, and a region of one
//! for a model. It knows no vendor and no protocol: the session
//! tools call [`view`] today, and a harness of Fugue's own would call the same.

mod fit;
#[cfg(test)]
mod tests;

use std::sync::{Arc, LazyLock};

use fugue_imagework::{Fault, Keep, Picture, Rect};
use fugue_platform::errcode::{Code, Error};
use fugue_vendor_contract::{Attachment, ImageLimits};
use sha2::{Digest, Sha256};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

use crate::services::transcript::Transcripts;

/// One decode at a time in the host: one may take some hundred MB.
static DECODE: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(1)));

/// The id of an image: a digest of its bytes, so that sending it again names it the same. It says
/// something about the file: it goes into sealed content and to the model, never into a log.
pub(crate) fn image_id(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let short: String = digest.iter().take(8).map(|byte| format!("{byte:02x}")).collect();
    format!("img-{short}")
}

/// The one place to decode in. A caller that stops waiting for it takes nothing.
pub(crate) async fn place() -> Result<OwnedSemaphorePermit, Error> {
    Arc::clone(&DECODE).acquire_owned().await.map_err(|_| failed())
}

fn failed() -> Error {
    Error::new(Code::Internal, "the image work failed")
}

/// Runs `work` on a thread of its own in `place`, which is held until the work ends. The work is
/// told through its token that the caller stopped waiting, and looks at it between its steps.
async fn run<T, W>(place: OwnedSemaphorePermit, work: W) -> Result<T, Error>
where
    T: Send + 'static,
    W: FnOnce(CancellationToken) -> T + Send + 'static,
{
    // Cancelled when this future is dropped: by a Stop, a close, a lock or a time limit.
    let gone = CancellationToken::new();
    let _guard = gone.clone().drop_guard();
    let task = tokio::task::spawn_blocking(move || {
        let _place = place;
        // Work still queued for a thread when its caller left does not start.
        (!gone.is_cancelled()).then(|| work(gone))
    });
    task.await.map_err(|_| failed())?.ok_or_else(failed)
}

/// Runs `work` once no other decode runs.
pub(crate) async fn decoding<T, W>(work: W) -> Result<T, Error>
where
    T: Send + 'static,
    W: FnOnce(CancellationToken) -> T + Send + 'static,
{
    run(place().await?, work).await
}

pub(crate) use fit::all_as_they_are;

/// `files` as they go to a model with `text`: an image over `limits` as an overview with a note
/// that names it, the rest as they are. An `Err` of the inner result is the sentence for the user
/// about what cannot go; `tool` is the name a model looks at regions with, when the session has it.
pub(crate) async fn fit_message(
    text: String,
    files: Vec<Attachment>,
    limits: ImageLimits,
    tool: Option<&'static str>,
) -> Result<Result<Vec<Attachment>, String>, Error> {
    decoding(move |gone| fit::fit(&text, files, limits, tool, &gone)).await
}

/// A region of an image, and the size of the whole original.
pub(crate) struct Viewed {
    /// The name of the file the image was.
    pub(crate) name: String,
    pub(crate) picture: Picture,
    pub(crate) rect: Rect,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

/// Why there is no region, each in words a model can act on.
pub(crate) fn refusal(error: &Error) -> &'static str {
    match error.code() {
        Code::TranscriptItemNotOpenable => "there is no image with that id in this session",
        Code::VendorVaultLocked => "the vault is locked",
        _ => "the image could not be read",
    }
}

const NOT_KEPT: &str = "the original of that image is no longer kept; work from the overview";
const UNREADABLE: &str = "the image could not be decoded";

/// The region `area` (x, y, width, height in pixels of the original) of the image `id` of
/// `session`. The words of a failure hold nothing of the file.
pub(crate) async fn view(
    transcripts: &Transcripts,
    session: &str,
    id: &str,
    area: [i64; 4],
    limits: ImageLimits,
) -> Result<Viewed, String> {
    // The place first: a call that waits holds no copy of an original.
    let place = place().await.map_err(|err| refusal(&err).to_owned())?;
    let (data, epoch) = transcripts.original(session, id).await.map_err(|err| refusal(&err).to_owned())?;
    let (name, data) = data.ok_or(NOT_KEPT)?;
    let keep = Keep { long_edge: limits.long_edge, patches: limits.patches };
    let work = move |gone: CancellationToken| {
        let mut decoded = fugue_imagework::decode(&data).map_err(|_| UNREADABLE.to_owned())?;
        drop(data);
        let (width, height) = decoded.size();
        let [x, y, w, h] = area;
        decoded.stop_when(move || gone.is_cancelled());
        match decoded.region(x, y, w, h, keep, limits.region_bytes) {
            Ok((picture, rect)) => Ok(Viewed { name, picture, rect, width, height }),
            Err(Fault::Outside) => Err(format!(
                "the region has no pixel of the image, which is {width}x{height}: x goes from 0 to {}, y from 0 to {}, \
                 and width and height are at least 1",
                width - 1,
                height - 1
            )),
            Err(_) => Err(UNREADABLE.to_owned()),
        }
    };
    let viewed = run(place, work).await.map_err(|err| refusal(&err).to_owned())??;
    #[cfg(test)]
    transcripts.answering();
    // Looked at again before the pixels go out.
    match transcripts.unchanged(&epoch) {
        true => Ok(viewed),
        false => Err("the vault is locked".to_owned()),
    }
}

#[cfg(test)]
mod unit {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn decodes_run_one_at_a_time_also_when_a_caller_gives_up() {
        static RUNNING: AtomicUsize = AtomicUsize::new(0);
        let (release, held) = std::sync::mpsc::channel::<()>();
        let (started, running) = tokio::sync::oneshot::channel();
        let (told, gone) = std::sync::mpsc::channel();
        let first = tokio::spawn(decoding(move |token: CancellationToken| {
            RUNNING.fetch_add(1, Ordering::SeqCst);
            let _ = started.send(());
            let _ = held.recv();
            let _ = told.send(token.is_cancelled());
            RUNNING.fetch_sub(1, Ordering::SeqCst);
        }));
        running.await.unwrap();
        // The caller stops waiting; the work goes on and keeps its place.
        first.abort();
        assert!(first.await.is_err());
        assert_eq!(DECODE.available_permits(), 0, "the place was given back under the running work");
        let second = tokio::spawn(decoding(|_| RUNNING.load(Ordering::SeqCst)));
        release.send(()).unwrap();
        assert_eq!(second.await.unwrap().unwrap(), 0);
        assert_eq!(gone.recv(), Ok(true), "the running work was not told that nobody waits");
    }

    /// The one blocking thread is busy, so the work holds the place and is not yet started.
    #[test]
    fn a_job_whose_caller_left_the_queue_does_not_start() {
        static STARTED: AtomicUsize = AtomicUsize::new(0);
        let runtime = tokio::runtime::Builder::new_current_thread().max_blocking_threads(1).build().unwrap();
        runtime.block_on(async {
            // A place of its own: other tests hold the host's one.
            let slot = Arc::new(Semaphore::new(1));
            let place = Arc::clone(&slot).acquire_owned().await.unwrap();
            let (release, held) = std::sync::mpsc::channel::<()>();
            let busy = tokio::task::spawn_blocking(move || held.recv());
            let mut queued = Box::pin(run(place, |_| STARTED.fetch_add(1, Ordering::SeqCst)));
            // One poll hands the work to the pool, whose only thread is busy.
            assert!(futures::poll!(&mut queued).is_pending());
            drop(queued);
            assert_eq!(slot.available_permits(), 0, "the work was not queued with its place");
            release.send(()).unwrap();
            busy.await.unwrap().unwrap();
            // Given back once the queued work was reached.
            drop(slot.acquire().await.unwrap());
        });
        assert_eq!(STARTED.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn an_id_is_the_content() {
        assert_eq!(image_id(b"abc"), "img-ba7816bf8f01cfea");
        assert_ne!(image_id(b"abd"), image_id(b"abc"));
    }
}
