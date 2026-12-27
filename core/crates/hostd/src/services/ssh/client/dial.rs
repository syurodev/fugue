//! The bytes a handshake runs over: a TCP connection, or a channel through a jump. Each is made
//! within [`DIAL_TIMEOUT`].

use std::net::SocketAddr;

use fugue_platform::errcode::Code;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;

use super::guard::Offer;
use super::report::{Failure, Hop, Report, Status, Step};
use super::{Client, DIAL_TIMEOUT};

/// The most addresses of a name that are tried.
const MAX_ADDRESSES: usize = 4;

pub(super) trait Duplex: AsyncRead + AsyncWrite + Offer + Unpin + Send {}

impl<T: AsyncRead + AsyncWrite + Offer + Unpin + Send> Duplex for T {}

pub(super) type Transport = Box<dyn Duplex>;

/// The first of a name's addresses that takes a connection, among its first [`MAX_ADDRESSES`].
async fn first_of(addresses: Vec<SocketAddr>) -> Option<TcpStream> {
    for address in addresses.into_iter().take(MAX_ADDRESSES) {
        if let Ok(stream) = TcpStream::connect(address).await {
            return Some(stream);
        }
    }
    None
}

/// Resolves the host and connects to it, within the deadline in all.
pub(super) async fn tcp(host: &str, port: u16, hop: Hop, report: &Report) -> Result<Transport, Failure> {
    report.step(Step::Dns, hop, Status::Running);
    let mut at = Step::Dns;
    let connect = async {
        let addresses = tokio::net::lookup_host((host, port)).await.ok()?.collect::<Vec<_>>();
        if addresses.is_empty() {
            return None;
        }
        report.step(Step::Dns, hop, Status::Ok);
        report.step(Step::Tcp, hop, Status::Running);
        at = Step::Tcp;
        let stream = first_of(addresses).await?;
        report.step(Step::Tcp, hop, Status::Ok);
        Some(stream)
    };
    let timed_out = match tokio::time::timeout(DIAL_TIMEOUT, connect).await {
        Ok(Some(stream)) => {
            // Without it a small message waits for the answer to the one before.
            let _ = stream.set_nodelay(true);
            return Ok(Box::new(stream));
        }
        Ok(None) => false,
        Err(_) => true,
    };
    Err(report.fail(Failure::plain(at, hop, Code::SSHConnectFailed, timed_out)))
}

/// Opens the target through the jump's `direct-tcpip` channel.
pub(super) async fn through(jump: &Client, host: &str, port: u16, report: &Report) -> Result<Transport, Failure> {
    report.step(Step::Jump, Hop::Target, Status::Running);
    let timed_out = match tokio::time::timeout(DIAL_TIMEOUT, jump.open_direct(host, port)).await {
        Ok(Ok(channel)) => {
            report.step(Step::Jump, Hop::Target, Status::Ok);
            return Ok(Box::new(channel.into_stream()));
        }
        Ok(Err(())) => false,
        Err(_) => true,
    };
    Err(report.fail(Failure::plain(Step::Jump, Hop::Target, Code::SSHConnectFailed, timed_out)))
}

#[cfg(test)]
mod tests {
    use tokio::net::TcpListener;

    use super::{first_of, MAX_ADDRESSES};

    #[tokio::test]
    async fn only_the_first_addresses_of_a_name_are_tried() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let listening = listener.local_addr().unwrap();
        // A port that was just given back: nothing listens on it.
        let closed = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap();
        let after = |n: usize| {
            let mut addresses = vec![closed; n];
            addresses.push(listening);
            addresses
        };
        assert!(first_of(after(MAX_ADDRESSES - 1)).await.is_some());
        assert!(first_of(after(MAX_ADDRESSES)).await.is_none());
    }
}
