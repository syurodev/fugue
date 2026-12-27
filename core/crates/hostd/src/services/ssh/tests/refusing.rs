//! An address for the tests of a connection that nobody takes.

use std::net::{Ipv4Addr, SocketAddr};

use tokio::net::{TcpListener, TcpSocket, TcpStream};

/// An address of loopback that refuses connections for as long as this lives. The port of a listener
/// that is dropped is free for the next test to take. This one is the port of the near end of a
/// connection: nothing listens on it, and nobody else can bind it.
pub(in super::super) struct Refusing {
    pub(in super::super) address: SocketAddr,
    _connection: (TcpStream, TcpStream),
}

pub(in super::super) async fn refusing() -> Refusing {
    let any = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
    let listener = TcpListener::bind(any).await.unwrap();
    let near = TcpSocket::new_v4().unwrap();
    // Bound by hand, so that no `connect` is given the port either.
    near.bind(any).unwrap();
    let near = near.connect(listener.local_addr().unwrap()).await.unwrap();
    let far = listener.accept().await.unwrap().0;
    Refusing { address: near.local_addr().unwrap(), _connection: (near, far) }
}
