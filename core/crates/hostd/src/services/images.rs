//! The pixel work of the host on attached images: the id an image goes by, the originals of the
//! running turns and a region of one for a model. It knows no vendor and no protocol: the session
//! tools call [`view`] today, and a harness of Fugue's own would call the same.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};

use fugue_imagework::{Fault, Keep, Picture, Rect};
use fugue_platform::errcode::{Code, Error};
use fugue_vendor_contract::ImageLimits;
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;

use crate::services::transcript::Transcripts;

/// One decode at a time in the host: one may take some hundred MB.
static DECODE: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(1)));

/// The images held for one session: those of a turn and of the messages steered into it.
const HELD: usize = 20;
const HELD_BYTES: usize = 50 << 20;

/// The id of an image: a digest of its bytes, so that sending it again names it the same. It says
/// something about the file: it goes into sealed content and to the model, never into a log.
pub(crate) fn image_id(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let short: String = digest.iter().take(8).map(|byte| format!("{byte:02x}")).collect();
    format!("img-{short}")
}

/// Runs `work` on a thread of its own once no other decode runs. The place is held until the work
/// ends, also when the caller stops waiting.
pub(crate) async fn decoding<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, Error> {
    let failed = || Error::new(Code::Internal, "the image work failed");
    let place = Arc::clone(&DECODE).acquire_owned().await.map_err(|_| failed())?;
    let task = tokio::task::spawn_blocking(move || {
        let _place = place;
        work()
    });
    task.await.map_err(|_| failed())
}

type Held = VecDeque<(String, Arc<Vec<u8>>)>;

/// The originals of running turns, by session: they answer until the message's row is written.
#[derive(Default)]
pub(crate) struct Originals(Mutex<HashMap<String, Held>>);

impl Originals {
    fn held(&self) -> MutexGuard<'_, HashMap<String, Held>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Holds `images` for `session`; past the bound the oldest go.
    pub(crate) fn put<'a>(&self, session: &str, images: impl Iterator<Item = (&'a str, &'a Arc<Vec<u8>>)>) {
        let mut all = self.held();
        for (id, data) in images {
            let held = all.entry(session.to_owned()).or_default();
            held.retain(|(of, _)| of != id);
            held.push_back((id.to_owned(), Arc::clone(data)));
            while held.len() > HELD || held.iter().map(|(_, data)| data.len()).sum::<usize>() > HELD_BYTES {
                held.pop_front();
            }
        }
    }

    pub(crate) fn get(&self, session: &str, id: &str) -> Option<Arc<Vec<u8>>> {
        self.held().get(session)?.iter().find(|(of, _)| of == id).map(|(_, data)| Arc::clone(data))
    }

    pub(crate) fn clear(&self, session: &str) {
        self.held().remove(session);
    }

    /// Everything goes: the vault locked.
    pub(crate) fn forget(&self) {
        self.held().clear();
    }
}

/// A region of an image, and the size of the whole original.
pub(crate) struct Viewed {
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
    let (data, epoch) = transcripts.original(session, id).await.map_err(|err| refusal(&err).to_owned())?;
    let data = data.ok_or(NOT_KEPT)?;
    let keep = Keep { long_edge: limits.long_edge, patches: limits.patches };
    let work = move || {
        let decoded = fugue_imagework::decode(&data).map_err(|_| UNREADABLE.to_owned())?;
        drop(data);
        let (width, height) = decoded.size();
        let [x, y, w, h] = area;
        match decoded.region(x, y, w, h, keep, limits.region_bytes) {
            Ok((picture, rect)) => Ok(Viewed { picture, rect, width, height }),
            Err(Fault::Outside) => Err(format!(
                "the region has no pixel of the image, which is {width}x{height}: x goes from 0 to {}, y from 0 to {}, \
                 and width and height are at least 1",
                width - 1,
                height - 1
            )),
            Err(_) => Err(UNREADABLE.to_owned()),
        }
    };
    let viewed = decoding(work).await.map_err(|err| refusal(&err).to_owned())??;
    // Looked at again before the pixels go out.
    match transcripts.unchanged(&epoch) {
        true => Ok(viewed),
        false => Err("the vault is locked".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn decodes_run_one_at_a_time_also_when_a_caller_gives_up() {
        static RUNNING: AtomicUsize = AtomicUsize::new(0);
        let (release, held) = std::sync::mpsc::channel::<()>();
        let (started, running) = tokio::sync::oneshot::channel();
        let first = tokio::spawn(decoding(move || {
            RUNNING.fetch_add(1, Ordering::SeqCst);
            let _ = started.send(());
            let _ = held.recv();
            RUNNING.fetch_sub(1, Ordering::SeqCst);
        }));
        running.await.unwrap();
        // The caller stops waiting; the work goes on and keeps its place.
        first.abort();
        assert!(first.await.is_err());
        let mut second = tokio::spawn(decoding(|| RUNNING.load(Ordering::SeqCst)));
        for _ in 0..1000 {
            tokio::task::yield_now().await;
        }
        assert!(!second.is_finished(), "a second decode ran beside the first");
        release.send(()).unwrap();
        assert_eq!((&mut second).await.unwrap().unwrap(), 0);
    }

    #[test]
    fn what_is_held_is_bounded_and_goes_with_the_turn() {
        let held = Originals::default();
        let ids: Vec<String> = (0..HELD + 1).map(|at| format!("img-{at}")).collect();
        let data = Arc::new(vec![0_u8; 8]);
        held.put("s", ids.iter().map(|id| (id.as_str(), &data)));
        assert!(held.get("s", "img-0").is_none() && held.get("s", "img-1").is_some());
        let large = Arc::new(vec![0_u8; HELD_BYTES]);
        held.put("s", [("img-large", &large)].into_iter());
        assert!(held.get("s", "img-1").is_none() && held.get("s", "img-large").is_some());
        assert!(held.get("other", "img-large").is_none());
        held.clear("s");
        assert!(held.get("s", "img-large").is_none());
    }

    #[test]
    fn an_id_is_the_content() {
        assert_eq!(image_id(b"abc"), "img-ba7816bf8f01cfea");
        assert_ne!(image_id(b"abd"), image_id(b"abc"));
    }
}
