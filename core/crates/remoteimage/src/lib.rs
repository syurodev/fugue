//! Purpose: the remote image proxy, the host's only outgoing connection for a transcript. It is an
//! SSRF boundary: only a public https address is asked for, every address a name resolves to is
//! checked before it is connected to, on the first request and on every redirect, no proxy of the
//! environment is used, no cookie or `Referer` is sent, and the time, the redirects, the body and
//! the image's dimensions are bounded. No error, `Debug` output or log carries an address.
//! The port of `internal/remoteimage`; it speaks HTTP/1.1 only.
//! Owner: Fugue core maintainers (FUG-620).
//! Callers: the transcript service of `fugue-hostd`.

mod cache;
mod flight;
mod net;
#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use tokio::sync::Semaphore;

pub use fugue_imagehdr::Media;

/// The longest one fetch takes: connect, redirects and the body together.
pub const TIMEOUT: Duration = Duration::from_secs(10);
/// The largest body read (10 MiB), the same cap as a local image.
pub const MAX_BYTES: usize = 10 << 20;
/// How many redirects one fetch follows.
pub const MAX_REDIRECTS: usize = 3;
/// How many fetches run at once in the host.
pub const MAX_CONCURRENT: usize = 4;
/// How long a fetch waits for one of the slots before it is turned away.
const SLOT_WAIT: Duration = Duration::from_secs(2);

/// A fetched image: its bytes, the type read from them and the size read from the header.
pub struct Image {
    pub data: Vec<u8>,
    pub media: Media,
    pub width: u32,
    pub height: u32,
}

/// The proxy. Cheap to clone; clones share the cache, the limits and the slots.
#[derive(Clone)]
pub struct Fetcher {
    inner: Arc<Inner>,
}

struct Inner {
    net: net::Net,
    cache: cache::Cache,
    flights: flight::Flights,
    slots: Arc<Semaphore>,
    slot_wait: Duration,
}

impl Fetcher {
    /// The production proxy: the system resolver and trust roots, public addresses only.
    pub fn new(clock: Arc<dyn Clock>) -> Result<Self, Error> {
        Ok(Self::with_net(clock, net::Net::system()?, SLOT_WAIT))
    }

    fn with_net(clock: Arc<dyn Clock>, net: net::Net, slot_wait: Duration) -> Self {
        let inner = Inner {
            net,
            cache: cache::Cache::new(clock),
            flights: flight::Flights::default(),
            slots: Arc::new(Semaphore::new(MAX_CONCURRENT)),
            slot_wait,
        };
        Self { inner: Arc::new(inner) }
    }

    /// The image at `url` for `session`. The caller has already decided that a message of the
    /// session shows this address; this decides on the address again and on everything the network
    /// returns. A caller that stops waiting leaves a started download to finish into the cache.
    pub async fn fetch(&self, session: &str, url: &str) -> Result<Arc<Image>, Error> {
        if !fugue_urlpolicy::is_public_https_url(url) {
            return Err(Error::new(Code::ImageRemoteBlocked, "only a public https image address is fetched"));
        }
        if let Some(known) = self.inner.cache.get(url) {
            return known;
        }
        // Callers of one address take turns, and all but the first find its answer in the cache.
        let turn = self.inner.flights.lock(url).await;
        if let Some(known) = self.inner.cache.get(url) {
            return known;
        }
        if !self.inner.cache.allow(session) {
            return Err(Error::new(Code::ImageRemoteRateLimited, "too many remote images were fetched; try again shortly"));
        }
        let Ok(Ok(slot)) = tokio::time::timeout(self.inner.slot_wait, Arc::clone(&self.inner.slots).acquire_owned()).await else {
            return Err(Error::new(Code::ImageRemoteRateLimited, "the host is busy fetching images; try again shortly"));
        };
        let inner = Arc::clone(&self.inner);
        let url = url.to_owned();
        let work = tokio::task::spawn_blocking(move || {
            let _held = (slot, turn);
            let result = inner.net.download(&url).and_then(judge).map(Arc::new);
            inner.cache.put(&url, &result);
            result
        });
        work.await.map_err(|err| Error::wrap(Code::Internal, "fetch a remote image", err))?
    }
}

/// Judges the bytes: the type from the bytes, the size from the header, both capped.
fn judge(mut data: Vec<u8>) -> Result<Image, Error> {
    let info = fugue_imagehdr::inspect(&data).map_err(|refusal| match refusal {
        fugue_imagehdr::Refusal::TooLarge => Error::new(Code::ImageTooLarge, "the image dimensions exceed the limit"),
        fugue_imagehdr::Refusal::Unsupported => Error::new(Code::ImageUnsupportedType, "the file is not a PNG, JPEG, GIF or WebP image"),
    })?;
    // The cache keeps the image a while; the read buffer may be much larger.
    data.shrink_to_fit();
    Ok(Image { data, media: info.media, width: info.width, height: info.height })
}
