//! Client side of the Unix socket RPC boundary: one trusted connection, unary calls, no reconnect.
//!
//! The trust rules are those of the Go client (`pkg/client`: `validateSocket`, `validatePeer`) and run
//! before a single byte is sent: the socket's directory and the socket itself belong to the current user
//! and carry no group or other bits, and the peer runs as the same user.

use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use buffa::view::{HasMessageView, MessageView};
use connectrpc::client::{call_unary, CallOptions, ClientConfig, Http2Connection, SharedHttp2Connection};
use connectrpc::error::ConnectError;
use connectrpc::spec::{Spec, StreamType};
use hyper_util::rt::TokioIo;
use tokio::net::UnixStream;

use crate::codec::RpcMessage;
use crate::error::{ErrorCode, RpcError, RpcResult};
use crate::fs_trust::current_euid;

const GROUP_OTHER: u32 = 0o077;
/// Requests waiting to be handed to the connection; callers bound their own concurrency below this.
const SEND_QUEUE: usize = 128;
const BASE_URI: &str = "http://fugue";
/// What connectrpc itself puts on an error reply it could not read: those carry the reply's headers too.
const LOCAL_MESSAGES: [&str; 3] = ["HTTP error ", "response body ", "client-side "];

/// A failed call. `host_message` is set only when the host itself answered with an error: that text is
/// vetted by the host. A local or transport failure carries none, so no local detail can leak onwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallError {
    /// Connect code name, safe to log.
    pub code: &'static str,
    pub host_message: Option<String>,
}

/// One connection to a trusted host socket. It dials exactly once: a lost connection stays lost, so a
/// later call never reaches a connection the host has not been attached on.
pub struct UnixChannel {
    conn: SharedHttp2Connection,
    config: ClientConfig,
}

impl UnixChannel {
    /// Checks trust, dials and completes the HTTP/2 handshake. `max_message_bytes` bounds every answer.
    pub async fn connect(socket: &Path, max_message_bytes: usize) -> RpcResult<Self> {
        let uri = http::Uri::from_static(BASE_URI);
        let target = socket.to_path_buf();
        let dialled = Arc::new(AtomicBool::new(false));
        let connector = tower::service_fn(move |_: http::Uri| {
            let target: PathBuf = target.clone();
            let dialled = Arc::clone(&dialled);
            async move {
                if dialled.swap(true, Ordering::SeqCst) {
                    return Err(RpcError::new(ErrorCode::Unavailable, "the host connection was lost"));
                }
                dial_trusted(&target).await.map(TokioIo::new)
            }
        });
        let conn = Http2Connection::connect_with_connector(connector, uri.clone())
            .await
            .map_err(|_| RpcError::new(ErrorCode::Unavailable, "the host socket could not be used"))?;
        let config = ClientConfig::new(uri).with_default_max_message_size(max_message_bytes);
        Ok(Self { conn: conn.shared(SEND_QUEUE), config })
    }

    /// One unary call of `procedure` (`/package.Service/Method`). Dropping the future cancels the call on
    /// the wire. `timeout` is `None` only for calls that wait on a person.
    pub async fn unary<Req, Res>(&self, procedure: &'static str, request: Req, timeout: Option<Duration>) -> Result<Res, CallError>
    where
        Req: RpcMessage,
        Res: RpcMessage + HasMessageView,
        Res::View<'static>: MessageView<'static, Owned = Res> + Send,
    {
        let mut options = CallOptions::default();
        if let Some(limit) = timeout {
            options = options.with_timeout(limit);
        }
        let spec = Spec::client(procedure, StreamType::Unary);
        call_unary::<_, Req, Res::View<'static>>(&self.conn, &self.config, spec, request, options)
            .await
            .map(|response| response.into_owned())
            .map_err(|err| call_error(&err))
    }
}

fn call_error(err: &ConnectError) -> CallError {
    CallError { code: err.code.as_str(), host_message: host_message(err) }
}

/// The public text of an error the host sent. A Connect error reply is `application/json` with no local
/// cause; everything connectrpc builds itself has a cause, another content type or an "HTTP error" text.
fn host_message(err: &ConnectError) -> Option<String> {
    if err.source_arc().is_some() {
        return None;
    }
    let content_type = err.response_headers().get(http::header::CONTENT_TYPE)?.to_str().ok()?;
    if !content_type.starts_with("application/json") {
        return None;
    }
    err.message.as_deref().filter(|m| !m.is_empty() && !LOCAL_MESSAGES.iter().any(|local| m.starts_with(local))).map(str::to_owned)
}

/// `validateSocket`: a private directory of ours holding a private socket of ours (not a symlink).
fn validate_socket(path: &Path, uid: u32) -> RpcResult<()> {
    let untrusted = || RpcError::new(ErrorCode::PermissionDenied, "the host socket is not trusted");
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let dir = std::fs::metadata(parent).map_err(|_| RpcError::new(ErrorCode::Unavailable, "cannot stat the socket directory"))?;
    if !dir.is_dir() || dir.uid() != uid || dir.mode() & GROUP_OTHER != 0 {
        return Err(untrusted());
    }
    let socket = std::fs::symlink_metadata(path).map_err(|_| RpcError::new(ErrorCode::Unavailable, "cannot stat the socket"))?;
    if !socket.file_type().is_socket() || socket.uid() != uid || socket.mode() & GROUP_OTHER != 0 {
        return Err(untrusted());
    }
    Ok(())
}

/// `dialTrustedSocket`: validate the path, connect, then require the peer to run as our user.
async fn dial_trusted(path: &Path) -> RpcResult<UnixStream> {
    let uid = current_euid()?;
    validate_socket(path, uid)?;
    let stream = UnixStream::connect(path).await.map_err(|_| RpcError::new(ErrorCode::Unavailable, "nothing answers on the socket"))?;
    let peer = stream.peer_cred().map_err(|_| RpcError::new(ErrorCode::PermissionDenied, "the host peer is unknown"))?;
    if peer.uid() != uid {
        return Err(RpcError::new(ErrorCode::PermissionDenied, "the host peer is another user"));
    }
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::os::unix::net::UnixListener;

    use connectrpc::error::ErrorCode as Cc;

    use super::*;

    fn set_mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[tokio::test]
    async fn only_a_private_socket_in_a_private_directory_is_dialled() {
        let dir = std::env::temp_dir().join(format!("fugue-rpc-client-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        set_mode(&dir, 0o700);
        let path = dir.join("host.sock");
        let _listener = UnixListener::bind(&path).unwrap();
        set_mode(&path, 0o600);
        assert!(dial_trusted(&path).await.is_ok());

        let link = dir.join("link.sock");
        symlink(&path, &link).unwrap();
        assert_eq!(dial_trusted(&link).await.unwrap_err().code(), ErrorCode::PermissionDenied);

        set_mode(&path, 0o660);
        assert_eq!(dial_trusted(&path).await.unwrap_err().code(), ErrorCode::PermissionDenied);
        set_mode(&path, 0o600);
        set_mode(&dir, 0o755);
        assert_eq!(dial_trusted(&path).await.unwrap_err().code(), ErrorCode::PermissionDenied);
        set_mode(&dir, 0o700);

        let uid = current_euid().unwrap();
        assert_eq!(validate_socket(&path, uid.wrapping_add(1)).unwrap_err().code(), ErrorCode::PermissionDenied);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_a_host_error_reply_yields_a_message() {
        let mut wire = ConnectError::new(Cc::NotFound, "the tool is not available");
        wire.response_headers_mut().insert(http::header::CONTENT_TYPE, http::HeaderValue::from_static("application/json"));
        assert_eq!(call_error(&wire), CallError { code: "not_found", host_message: Some("the tool is not available".to_owned()) });

        let local = ConnectError::new(Cc::Internal, "failed to build request: /home/x");
        assert_eq!(call_error(&local).host_message, None);
        let cause = std::io::Error::other("socket /run/x");
        assert_eq!(call_error(&ConnectError::unavailable_from_transport("request failed", cause)).host_message, None);
        let mut http_only = ConnectError::new(Cc::Unavailable, "HTTP error 503: body");
        http_only.response_headers_mut().insert(http::header::CONTENT_TYPE, http::HeaderValue::from_static("application/json"));
        assert_eq!(call_error(&http_only).host_message, None);
        for local in ["response body size exceeds limit 1", "client-side deadline exceeded"] {
            let mut err = ConnectError::new(Cc::ResourceExhausted, local);
            err.response_headers_mut().insert(http::header::CONTENT_TYPE, http::HeaderValue::from_static("application/json"));
            assert_eq!(call_error(&err).host_message, None);
        }
    }
}
