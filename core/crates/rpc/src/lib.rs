//! Purpose: Fugue-owned wrapper boundary around `connectrpc`, `buffa` and `buffa-types` for Unix socket RPC.
//! Owner: Fugue core maintainers (FUG-567).
//! Callers: `fugue-hostd` (and future core daemons/clients).

pub mod error;
pub mod peer;
pub mod server;
pub mod stream;

pub use error::{ErrorCode, ErrorDetail, RpcError, RpcResult, MAX_ERROR_DETAIL_ENCODED_BYTES};
pub use peer::PeerCred;
pub use server::{UnixServerBuilder, UnixServerConfig, MAX_SOCKET_PATH_BYTES, SOCKET_DIR_MODE, SOCKET_FILE_MODE};
pub use stream::{BoxEventStream, EventStream};
