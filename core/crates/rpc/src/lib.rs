//! Purpose: Fugue-owned wrapper boundary around `connectrpc`, `buffa` and `buffa-types` for Unix socket RPC.
//! Owner: Fugue core maintainers (FUG-567, FUG-568).
//! Callers: `fugue-hostd`, `fugue-mcp-bridge` (and future core daemons/clients).

mod budget;
pub mod client;
pub mod codec;
pub mod connection;
pub mod error;
pub mod fs_trust;
pub mod hooks;
mod paced;
pub mod peer;
pub mod router;
pub mod server;
pub mod server_config;
pub mod stream;
mod watched;

pub use client::{CallError, UnixChannel};
pub use codec::{decode_message, encode_message, RpcMessage};
pub use connection::{HANDSHAKE_TIMEOUT, MAX_HEADER_LIST_BYTES, MAX_STREAMS_PER_CONNECTION, STREAM_SEND_BUFFER_BYTES};
pub use error::{ErrorCode, ErrorDetail, ProtoErrorDetail, RpcError, RpcResult, MAX_ERROR_DETAIL_ENCODED_BYTES};
pub use fs_trust::{clear_stale_socket, current_euid, remove_file_if_exists, set_socket_mode, verify_private_dir};
pub use hooks::{ConnectionHooks, Refusal};
pub use peer::{ConnMeta, ConnectionId, PeerCred};
pub use router::{CallContext, RpcRouter};
pub use server::{BoundUnixServer, ShutdownHandle, MAX_CONNECTIONS};
pub use server_config::{
    UnixServerBuilder, UnixServerConfig, DEFAULT_DRAIN_TIMEOUT, DEFAULT_REQUEST_BUDGET_BYTES, DEFAULT_STRAGGLER_TIMEOUT,
    MAX_SOCKET_PATH_BYTES, SOCKET_DIR_MODE, SOCKET_FILE_MODE,
};
pub use stream::{BoxEventStream, EventStream};
