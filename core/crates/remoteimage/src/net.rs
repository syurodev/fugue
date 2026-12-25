//! The connection itself: one request at a time over a fresh connection, redirects followed here so
//! each address is judged again, and a resolver that hands the client only addresses it may
//! connect to. The client connects to exactly those, so what is checked is what is dialled,
//! whatever a later DNS answer says.

use std::fmt;
use std::io::Read;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fugue_platform::errcode::{Code, Error};
use ureq::config::Config;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};
use ureq::{http, Agent};

use crate::{MAX_BYTES, MAX_REDIRECTS, TIMEOUT};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const USER_AGENT: &str = "Fugue-ImageProxy/1";
const ACCEPT: &str = "image/png,image/jpeg,image/gif,image/webp";

/// Whether a socket may connect to an address.
pub(crate) type Allow = fn(&SocketAddr) -> bool;

fn public_only(addr: &SocketAddr) -> bool {
    !fugue_urlpolicy::is_blocked_socket_address(addr)
}

/// What a test replaces to reach a local server. Production has one value of each.
pub(crate) struct Ports {
    /// Looks a host and port up in place of the system resolver.
    pub lookup: Option<fn(&str, u16) -> Vec<SocketAddr>>,
    pub allow: Allow,
    pub roots: RootCerts,
    pub timeout: Duration,
}

pub(crate) struct Net {
    agent: Agent,
    timeout: Duration,
}

impl Net {
    pub(crate) fn system() -> Result<Self, Error> {
        Ok(Self::new(Ports { lookup: None, allow: public_only, roots: RootCerts::PlatformVerifier, timeout: TIMEOUT }))
    }

    pub(crate) fn new(ports: Ports) -> Self {
        let tls = TlsConfig::builder()
            .provider(TlsProvider::Rustls)
            .root_certs(ports.roots)
            .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .build();
        let config = Agent::config_builder()
            // A proxy, such as one the environment names, would connect on the host's behalf,
            // past the address check.
            .proxy(None)
            .https_only(true)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .http_status_as_error(false)
            .max_idle_connections(0)
            .max_idle_connections_per_host(0)
            .timeout_global(Some(ports.timeout))
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .user_agent(USER_AGENT)
            .accept(ACCEPT)
            .tls_config(tls)
            .build();
        let resolver = Checked { system: DefaultResolver::default(), lookup: ports.lookup, allow: ports.allow };
        Self { agent: Agent::with_parts(config, DefaultConnector::default(), resolver), timeout: ports.timeout }
    }

    /// The body at `url`, which the caller has already found to be a public https address. Blocks
    /// for at most the timeout.
    pub(crate) fn download(&self, url: &str) -> Result<Vec<u8>, Error> {
        let deadline = Instant::now() + self.timeout;
        let mut url = url.to_owned();
        for hop in 0..=MAX_REDIRECTS {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(too_slow());
            }
            let mut request = self.agent.get(&url);
            // A request with its own configuration cannot fill the agent's TLS cache, so it would
            // load the roots again every time. Only a redirect hop needs one, for what is left of
            // the timeout; it reuses what the first hop cached.
            if hop > 0 {
                request = request.config().timeout_global(Some(left)).build();
            }
            let mut response = request.call().map_err(|err| failure(&err))?;
            let status = response.status().as_u16();
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                let location = response.headers().get(http::header::LOCATION).and_then(|value| value.to_str().ok());
                let Some(location) = location else { return Err(no_image()) };
                url = join(&url, location);
                if !fugue_urlpolicy::is_public_https_url(&url) {
                    return Err(blocked());
                }
                continue;
            }
            if status != 200 {
                return Err(no_image());
            }
            if response.body().content_length().is_some_and(|length| length > MAX_BYTES as u64) {
                return Err(too_large());
            }
            let mut data = Vec::new();
            let mut body = response.body_mut().as_reader().take(MAX_BYTES as u64 + 1);
            body.read_to_end(&mut data).map_err(|_| if Instant::now() >= deadline { too_slow() } else { not_fetched() })?;
            if data.len() > MAX_BYTES {
                return Err(too_large());
            }
            return Ok(data);
        }
        Err(blocked())
    }
}

/// The reference `location` read against the address it came from, without its fragment.
pub(crate) fn join(base: &str, location: &str) -> String {
    let location = location.split('#').next().unwrap_or("");
    let scheme = location.split(['/', '?']).next().unwrap_or("");
    if scheme.contains(':') {
        return location.to_owned();
    }
    if let Some(rest) = location.strip_prefix("//") {
        return format!("https://{rest}");
    }
    let base = base.split('#').next().unwrap_or("");
    let after_scheme = base.find("://").map_or(0, |at| at + 3);
    let path_at = base[after_scheme..].find(['/', '?']).map_or(base.len(), |at| after_scheme + at);
    let (origin, rest) = base.split_at(path_at);
    let path = rest.split('?').next().unwrap_or("");
    if location.is_empty() {
        return base.to_owned();
    }
    if location.starts_with('?') {
        return format!("{origin}{path}{location}");
    }
    let (reference, query) = location.find('?').map_or((location, ""), |at| location.split_at(at));
    let merged = if reference.starts_with('/') {
        reference.to_owned()
    } else {
        let directory = path.rfind('/').map_or("/", |at| &path[..=at]);
        format!("{directory}{reference}")
    };
    format!("{origin}{}{query}", without_dot_segments(&merged))
}

fn without_dot_segments(path: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    let segments: Vec<&str> = path.split('/').skip(1).collect();
    for (at, segment) in segments.iter().enumerate() {
        let last = at + 1 == segments.len();
        match *segment {
            "." | ".." => {
                if *segment == ".." {
                    kept.pop();
                }
                // A path that ends in a dot segment names a directory.
                if last {
                    kept.push("");
                }
            }
            other => kept.push(other),
        }
    }
    format!("/{}", kept.join("/"))
}

/// The resolver of the client: the addresses of a name that may be connected to, and no others.
struct Checked {
    system: DefaultResolver,
    lookup: Option<fn(&str, u16) -> Vec<SocketAddr>>,
    allow: Allow,
}

impl fmt::Debug for Checked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Checked")
    }
}

impl Resolver for Checked {
    fn resolve(&self, uri: &http::Uri, config: &Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let mut allowed = self.empty();
        let mut keep = |addr: SocketAddr| {
            if (self.allow)(&addr) && allowed.len() < 16 {
                allowed.push(addr);
            }
        };
        match self.lookup {
            Some(lookup) => {
                let host = uri.host().ok_or(ureq::Error::HostNotFound)?;
                lookup(host, uri.port_u16().unwrap_or(443)).into_iter().for_each(&mut keep);
            }
            None => self.system.resolve(uri, config, timeout)?.iter().copied().for_each(&mut keep),
        }
        if allowed.is_empty() {
            return Err(ureq::Error::Other(Box::new(BlockedAddress)));
        }
        Ok(allowed)
    }
}

#[derive(Debug)]
struct BlockedAddress;

impl fmt::Display for BlockedAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the address is refused")
    }
}

impl std::error::Error for BlockedAddress {}

/// What a transport failure becomes. Its cause is dropped: it may name the address.
fn failure(err: &ureq::Error) -> Error {
    match err {
        ureq::Error::Other(cause) if cause.is::<BlockedAddress>() => blocked(),
        ureq::Error::Timeout(_) => too_slow(),
        _ => not_fetched(),
    }
}

fn blocked() -> Error {
    Error::new(Code::ImageRemoteBlocked, "the image address or a redirect leads to a host that is not public")
}

fn too_slow() -> Error {
    Error::new(Code::ImageRemoteFailed, "the image server took too long")
}

fn not_fetched() -> Error {
    Error::new(Code::ImageRemoteFailed, "the image could not be fetched")
}

fn no_image() -> Error {
    Error::new(Code::ImageRemoteFailed, "the image server did not return the image")
}

fn too_large() -> Error {
    Error::new(Code::ImageTooLarge, "the image exceeds the 10 MiB limit")
}
