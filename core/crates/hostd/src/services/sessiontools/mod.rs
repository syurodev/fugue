//! Purpose: the session principal: the tokens a vendor session is started with, the bridge that
//! carries one, the service that takes it back, the image tool, the screen tools and the workspace memory tools it serves, a write
//! confirmed by a client where the session's approval mode asks (the port of `session_tokens.go`,
//! `session_handler.go`, `session_tools.go` and `memory_tools.go`).
//! Owner: Fugue core maintainers (FUG-657).
//! Callers: `main.rs` routes the service; the vendor runtime mints, holds and revokes the tokens.

mod bridge;
mod confirm;
mod db_tools;
mod group;
mod heavy;
mod memory;
mod rpc;
mod run;
mod shown;
mod tokens;
mod ui_request;
mod ui_tools;
#[cfg(test)]
pub(crate) use db_tools::DbTools;
#[cfg(test)]
pub(crate) use group::Later;
#[cfg(test)]
pub(crate) use ui_tools::UiTools;
mod views;

pub(crate) use bridge::Bridge;
#[cfg(test)]
pub(crate) use confirm::CARD_LIFETIME;
#[cfg(test)]
pub(crate) use group::{Outcome, Tool, ToolGroup};
pub(crate) use rpc::routes;
#[cfg(test)]
pub(crate) use rpc::{Ports, SessionTools};
pub(crate) use run::HEAVY;
#[cfg(test)]
pub(crate) use run::VIEWS;
#[cfg(test)]
pub(crate) use run::{RunLimits, RUNNING, WAITING};
pub(crate) use tokens::{SessionBinding, SessionTokens, TokenGrant};
pub(crate) use views::VIEW_IMAGE;
