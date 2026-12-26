//! Every server here is a listener on loopback. The names are public ones that only the test's
//! lookup answers, and the address rule of a test lets loopback through except where a test is
//! about refusing.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::UNIX_EPOCH;

use fugue_platform::clock::FakeClock;
use rustls::pki_types::PrivateKeyDer;
use ureq::tls::{Certificate, RootCerts};

use super::*;
use crate::net::{join, Net, Ports};

const HOST: &str = "images.example.com";

type Answer = fn(&str, u16) -> Vec<u8>;

fn png() -> Vec<u8> {
    // Signature and an IHDR of 3 by 2 gray pixels with its checksum.
    let mut data = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x03\0\0\0\x02\x08\0\0\0\0".to_vec();
    let crc = !data[12..]
        .iter()
        .fold(u32::MAX, |crc, &byte| (0..8).fold(crc ^ u32::from(byte), |crc, _| (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg())));
    data.extend_from_slice(&crc.to_be_bytes());
    data
}

fn reply(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
    let mut out = format!("HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend_from_slice(body);
    out
}

/// A TLS server on loopback that answers each request with what `answer` says for its head.
struct Server {
    port: u16,
    root: Vec<u8>,
    requests: mpsc::Receiver<String>,
}

impl Server {
    fn start(answer: impl Fn(&str, u16) -> Vec<u8> + Send + 'static) -> Self {
        let cert = rcgen::generate_simple_self_signed(vec![HOST.to_owned()]).unwrap();
        let root = cert.cert.der().to_vec();
        let key = PrivateKeyDer::try_from(cert.signing_key.serialize_der()).unwrap();
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert.cert.der().clone()], key)
            .unwrap();
        let config = Arc::new(config);
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (seen, requests) = mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                let session = rustls::ServerConnection::new(Arc::clone(&config)).unwrap();
                let mut tls = rustls::StreamOwned::new(session, stream);
                let mut head = Vec::new();
                let mut byte = [0];
                while !head.ends_with(b"\r\n\r\n") && tls.read(&mut byte).is_ok_and(|n| n == 1) {
                    head.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                let answer = answer(&head, port);
                if seen.send(head).is_err() {
                    return;
                }
                let _ = tls.write_all(&answer);
                tls.conn.send_close_notify();
                let _ = tls.flush();
            }
        });
        Self { port, root, requests }
    }

    fn url(&self, path: &str) -> String {
        format!("https://{HOST}:{}{path}", self.port)
    }

    fn ports(&self) -> Ports {
        Ports {
            lookup: Some(|_, port| vec![SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port)]),
            allow: |_| true,
            roots: RootCerts::new_with_certs(&[Certificate::from_der(&self.root).to_owned()]),
            timeout: Duration::from_secs(20),
        }
    }

    fn fetcher(&self) -> Fetcher {
        fetcher(Net::new(self.ports()))
    }
}

fn fetcher(net: Net) -> Fetcher {
    Fetcher::with_net(Arc::new(FakeClock::new(UNIX_EPOCH + Duration::from_secs(1_000_000))), net, SLOT_WAIT)
}

async fn refused(fetcher: &Fetcher, url: &str) -> Code {
    match fetcher.fetch("s", url).await {
        Ok(_) => unreachable!("fetched"),
        Err(err) => {
            assert!(!format!("{err:?}").contains("example.com"), "an error names the address: {err:?}");
            err.code()
        }
    }
}

#[tokio::test]
async fn fetches_an_image_once_and_sends_no_cookie_or_referer() {
    let server = Server::start(|_, _| reply("200 OK", "Set-Cookie: a=b\r\nContent-Type: text/html\r\n", &png()));
    let fetcher = server.fetcher();
    for _ in 0..2 {
        let image = fetcher.fetch("s", &server.url("/a.png?q=1")).await.unwrap();
        assert_eq!((image.media, image.width, image.height), (Media::Png, 3, 2));
    }
    let head = server.requests.try_recv().unwrap().to_ascii_lowercase();
    assert!(head.starts_with("get /a.png?q=1 http/1.1"));
    assert!(head.contains("user-agent: fugue-imageproxy/1") && head.contains("accept: image/png"));
    assert!(!head.contains("cookie") && !head.contains("referer") && !head.contains("authorization"));
    assert!(server.requests.try_recv().is_err(), "the second call asked again");
    assert_eq!(fetcher.inner.flights.len(), 0);
}

#[tokio::test]
async fn callers_of_one_address_share_one_request() {
    let server = Server::start(|_, _| reply("200 OK", "", &png()));
    let fetcher = server.fetcher();
    let url = server.url("/a");
    let calls: Vec<_> = (0..16)
        .map(|_| (fetcher.clone(), url.clone()))
        .map(|(f, u)| tokio::spawn(async move { f.fetch("s", &u).await.map(|i| i.width) }))
        .collect();
    for call in calls {
        assert_eq!(call.await.unwrap().unwrap(), 3);
    }
    assert_eq!(server.requests.try_iter().count(), 1);
}

#[tokio::test]
async fn follows_three_redirects_and_no_fourth() {
    let hops = |head: &str, _| {
        let path = head.split(' ').nth(1).unwrap_or("");
        match path.trim_start_matches("/r/").parse::<u32>() {
            Ok(0) => reply("200 OK", "", &png()),
            Ok(n) => reply("302 Found", &format!("Location: {}\r\n", n - 1), b""),
            Err(_) => reply("404 Not Found", "", b""),
        }
    };
    let server = Server::start(hops);
    let fetcher = server.fetcher();
    assert!(fetcher.fetch("s", &server.url("/r/3")).await.is_ok());
    assert_eq!(server.requests.try_iter().count(), 4);
    assert_eq!(refused(&fetcher, &server.url("/r/4")).await, Code::ImageRemoteBlocked);
    assert_eq!(server.requests.try_iter().count(), 4);
}

#[tokio::test]
async fn a_redirect_off_the_public_web_is_never_requested() {
    for target in [
        "http://images.example.com/a",
        "https://127.0.0.1/a",
        "https://[::1]/a",
        "https://localhost/a",
        "https://user@images.example.com/a",
        "file:///etc/passwd",
        "//10.0.0.1/a",
    ] {
        let location = format!("Location: {target}\r\n");
        let server = Server::start(move |_, _| reply("302 Found", &location, b""));
        assert_eq!(refused(&server.fetcher(), &server.url("/a")).await, Code::ImageRemoteBlocked, "{target}");
        assert_eq!(server.requests.try_iter().count(), 1, "{target}");
    }
}

/// The production address rule, with a listener that counts: a name that resolves to loopback is
/// refused before anything connects.
#[tokio::test]
async fn a_public_name_with_a_private_address_is_not_connected_to() {
    static CONNECTED: AtomicUsize = AtomicUsize::new(0);
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        listener.incoming().for_each(|_| {
            CONNECTED.fetch_add(1, Ordering::SeqCst);
        })
    });
    let lookups: [fn(&str, u16) -> Vec<SocketAddr>; 3] = [
        |_, port| vec![SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port)],
        |_, port| vec![SocketAddr::new("::ffff:127.0.0.1".parse().unwrap(), port)],
        |_, port| vec![SocketAddr::new("169.254.169.254".parse().unwrap(), port)],
    ];
    for lookup in lookups {
        let ports = Ports {
            lookup: Some(lookup),
            allow: |addr| !fugue_urlpolicy::is_blocked_socket_address(addr),
            roots: RootCerts::PlatformVerifier,
            timeout: Duration::from_secs(20),
        };
        let code = refused(&fetcher(Net::new(ports)), &format!("https://{HOST}:{port}/a")).await;
        assert_eq!(code, Code::ImageRemoteBlocked);
    }
    assert_eq!(CONNECTED.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn an_address_the_policy_refuses_is_not_resolved() {
    static LOOKUPS: AtomicUsize = AtomicUsize::new(0);
    let ports = Ports {
        lookup: Some(|_, _| {
            LOOKUPS.fetch_add(1, Ordering::SeqCst);
            Vec::new()
        }),
        allow: |_| true,
        roots: RootCerts::PlatformVerifier,
        timeout: Duration::from_secs(20),
    };
    let fetcher = fetcher(Net::new(ports));
    for url in ["http://images.example.com/a", "https://127.0.0.1/a", "https://a.local/a", "https://u:p@images.example.com/a"] {
        assert_eq!(refused(&fetcher, url).await, Code::ImageRemoteBlocked);
    }
    assert_eq!(LOOKUPS.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn refuses_what_is_not_a_bounded_image_and_remembers_it() {
    let cases: [(Answer, Code); 4] = [
        (|_, _| reply("200 OK", "Content-Type: image/png\r\n", b"<svg/>"), Code::ImageUnsupportedType),
        (|_, _| reply("404 Not Found", "", &png()), Code::ImageRemoteFailed),
        (|_, _| b"HTTP/1.1 200 OK\r\nContent-Length: 10485761\r\n\r\n".to_vec(), Code::ImageTooLarge),
        // No length is announced: the body is read to the cap and no further.
        (|_, _| [b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_vec(), vec![0; MAX_BYTES + 1]].concat(), Code::ImageTooLarge),
    ];
    for (answer, code) in cases {
        let server = Server::start(answer);
        let fetcher = server.fetcher();
        for _ in 0..2 {
            assert_eq!(refused(&fetcher, &server.url("/a")).await, code);
        }
        assert_eq!(server.requests.try_iter().count(), 1, "{code}");
    }
}

#[tokio::test]
async fn a_server_that_never_answers_is_given_up() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let ports = Ports {
        lookup: Some(|_, port| vec![SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port)]),
        allow: |_| true,
        roots: RootCerts::PlatformVerifier,
        timeout: Duration::from_millis(200),
    };
    assert_eq!(refused(&fetcher(Net::new(ports)), &format!("https://{HOST}:{port}/a")).await, Code::ImageRemoteFailed);
    drop(listener);
}

#[tokio::test]
async fn a_session_is_limited_and_another_is_not() {
    let server = Server::start(|_, _| reply("200 OK", "", &png()));
    let fetcher = server.fetcher();
    for n in 0..cache::RATE_MAX {
        fetcher.fetch("s", &server.url(&format!("/{n}"))).await.unwrap();
    }
    assert_eq!(refused(&fetcher, &server.url("/more")).await, Code::ImageRemoteRateLimited);
    assert!(fetcher.fetch("s", &server.url("/0")).await.is_ok(), "a cached image costs nothing");
    assert!(fetcher.fetch("other", &server.url("/more")).await.is_ok());
}

#[test]
fn a_location_is_read_against_its_address() {
    let base = "https://h.example/a/b/c?q=1";
    for (location, want) in [
        ("d", "https://h.example/a/b/d"),
        ("../d?x=2", "https://h.example/a/d?x=2"),
        ("../../../d", "https://h.example/d"),
        ("/d/./e/..", "https://h.example/d/"),
        ("?z", "https://h.example/a/b/c?z"),
        ("#f", "https://h.example/a/b/c?q=1"),
        ("//other.example/p", "https://other.example/p"),
        ("https://other.example/p#f", "https://other.example/p"),
    ] {
        assert_eq!(join(base, location), want, "{location}");
    }
    assert_eq!(join("https://h.example", "d"), "https://h.example/d");
}
