//! What a long transcript scrolls through again and again (64 images or 32 MiB, each for ten
//! minutes), the addresses that just failed (for a minute, up to 128) and how many network fetches
//! each session made in the current minute (60 at most).

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};

use crate::Image;

const MAX_BYTES: usize = 32 << 20;
const MAX_ENTRIES: usize = 64;
const TTL: Duration = Duration::from_secs(600);
const FAILURE_TTL: Duration = Duration::from_secs(60);
const MAX_FAILURES: usize = 128;
const RATE_WINDOW: Duration = Duration::from_secs(60);
pub(crate) const RATE_MAX: u32 = 60;
const RATE_TRACKED: usize = 256;

struct Entry {
    url: String,
    image: Arc<Image>,
    expires: SystemTime,
}

#[derive(Default)]
struct State {
    /// Most recently used first.
    images: VecDeque<Entry>,
    bytes: usize,
    failures: HashMap<String, (Code, String, SystemTime)>,
    windows: HashMap<String, (SystemTime, u32)>,
}

pub(crate) struct Cache {
    clock: Arc<dyn Clock>,
    state: Mutex<State>,
}

impl Cache {
    pub(crate) fn new(clock: Arc<dyn Clock>) -> Self {
        Self { clock, state: Mutex::default() }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The remembered answer for `url`, when it is still fresh.
    pub(crate) fn get(&self, url: &str) -> Option<Result<Arc<Image>, Error>> {
        let now = self.clock.now();
        let mut state = self.state();
        if let Some(at) = state.images.iter().position(|entry| entry.url == url) {
            let entry = state.images.remove(at)?;
            if now < entry.expires {
                let image = Arc::clone(&entry.image);
                state.images.push_front(entry);
                return Some(Ok(image));
            }
            state.bytes -= entry.image.data.len();
        }
        let (code, message, expires) = state.failures.get(url)?;
        if now < *expires {
            return Some(Err(Error::new(*code, message.clone())));
        }
        state.failures.remove(url);
        None
    }

    pub(crate) fn put(&self, url: &str, result: &Result<Arc<Image>, Error>) {
        let now = self.clock.now();
        let mut state = self.state();
        match result {
            Ok(image) => {
                if image.data.len() > MAX_BYTES {
                    return;
                }
                state.bytes += image.data.len();
                state.images.push_front(Entry { url: url.to_owned(), image: Arc::clone(image), expires: now + TTL });
                while state.bytes > MAX_BYTES || state.images.len() > MAX_ENTRIES {
                    let Some(oldest) = state.images.pop_back() else { break };
                    state.bytes -= oldest.image.data.len();
                }
            }
            Err(err) => {
                if state.failures.len() >= MAX_FAILURES {
                    state.failures.retain(|_, (_, _, expires)| now < *expires);
                }
                if state.failures.len() < MAX_FAILURES {
                    state.failures.insert(url.to_owned(), (err.code(), err.message().to_owned(), now + FAILURE_TTL));
                }
            }
        }
    }

    /// Counts a network fetch of `session` against its window.
    pub(crate) fn allow(&self, session: &str) -> bool {
        let now = self.clock.now();
        let open = |start: SystemTime| now.duration_since(start).is_ok_and(|age| age < RATE_WINDOW);
        let mut state = self.state();
        if state.windows.len() >= RATE_TRACKED {
            state.windows.retain(|_, (start, _)| open(*start));
        }
        let window = state.windows.entry(session.to_owned()).or_insert((now, 0));
        if !open(window.0) {
            *window = (now, 0);
        }
        if window.1 >= RATE_MAX {
            return false;
        }
        window.1 += 1;
        true
    }
}
