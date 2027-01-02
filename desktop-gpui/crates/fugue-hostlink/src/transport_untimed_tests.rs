//! Tests that `unary_untimed` has no 30s deadline wrapper and fails promptly on a lost connection (FUG-531).

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};

use super::methods::BROWSE_TABLE_RPC;
use super::pb::database::BrowseTableRequest;
use super::transport::Link;
use super::{HostClient, LinkError};

const SETTINGS: u8 = 4;
const ACK: u8 = 1;

async fn read_preface_and_drop(mut stream: UnixStream) -> std::io::Result<()> {
    let mut preface = [0; 24];
    stream.read_exact(&mut preface).await?;
    let settings = [0, 0, 0, SETTINGS, 0, 0, 0, 0, 0];
    stream.write_all(&settings).await?;
    let mut head = [0; 9];
    loop {
        stream.read_exact(&mut head).await?;
        let [a, b, c, kind, flags, ..] = head;
        let mut payload = vec![0; u32::from_be_bytes([0, a, b, c]) as usize];
        stream.read_exact(&mut payload).await?;
        if kind == SETTINGS && flags & ACK == 0 {
            let ack = [0, 0, 0, SETTINGS, ACK, 0, 0, 0, 0];
            stream.write_all(&ack).await?;
        }
        // Close immediately once the request body arrives without replying.
        if kind == 0 && flags & 1 != 0 {
            return Ok(());
        }
    }
}

#[tokio::test]
async fn unary_untimed_fails_unavailable_when_host_drops_socket() {
    let dir = tempfile::tempdir().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let socket = dir.path().join("host.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let _ = read_preface_and_drop(stream).await;
    });
    let link = Link::connect(&socket).await.unwrap();
    let client = HostClient::over(link);
    let Ok(result) = tokio::time::timeout(
        Duration::from_secs(5),
        client.unary_untimed(&BROWSE_TABLE_RPC, &BrowseTableRequest { session_id: "s1".to_owned(), ..Default::default() }),
    )
    .await
    else {
        panic!("call must finish promptly when socket drops");
    };
    assert!(matches!(result, Err(LinkError::Unavailable)));
    let _ = server.await;
}
