//! Purpose: the session principal: the tokens a vendor session is started with, the bridge that
//! carries one and the service that takes it back (the port of `session_tokens.go`,
//! `session_handler.go` and the empty part of `session_tools.go`).
//! Owner: Fugue core maintainers (FUG-657).
//! Callers: `main.rs` routes the service; the vendor runtime mints, holds and revokes the tokens.

mod bridge;
mod rpc;
mod tokens;

pub(crate) use bridge::Bridge;
pub(crate) use rpc::routes;
#[cfg(test)]
pub(crate) use rpc::SessionTools;
pub(crate) use tokens::{SessionBinding, SessionTokens, TokenGrant};
