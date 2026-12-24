//! Purpose: Fugue-owned wrapper boundary around `connectrpc`, `buffa` and `buffa-types` for Unix socket RPC.
//! Owner: Fugue core maintainers (FUG-567, FUG-568).
//! Callers: `fugue-hostd`, `fugue-mcp-bridge` (and future core daemons/clients).

pub mod client;
pub mod codec;
pub mod error;
pub mod fs_trust;
pub mod peer;
pub mod router;
pub mod server;
pub mod stream;

pub use client::{CallError, UnixChannel};
pub use codec::{decode_message, encode_message, RpcMessage};
pub use error::{ErrorCode, ErrorDetail, ProtoErrorDetail, RpcError, RpcResult, MAX_ERROR_DETAIL_ENCODED_BYTES};
pub use fs_trust::{clear_stale_socket, current_euid, remove_file_if_exists, set_socket_mode, verify_private_dir};
pub use peer::{ConnMeta, ConnectionId, PeerCred};
pub use router::{CallContext, RpcRouter};
pub use server::{
    BoundUnixServer, ShutdownHandle, UnixServerBuilder, UnixServerConfig, DEFAULT_DRAIN_TIMEOUT, MAX_SOCKET_PATH_BYTES, SOCKET_DIR_MODE,
    SOCKET_FILE_MODE,
};
pub use stream::{BoxEventStream, EventStream};
