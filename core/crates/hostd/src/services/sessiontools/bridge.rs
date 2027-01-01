//! Where the MCP bridge is: the `fugue-mcp-bridge` beside the running host, by absolute path and
//! never through `PATH`, so that nothing else named so is given a session token.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;

use fugue_platform::errcode::Error;
use fugue_vendor_contract::StartSpec;

use super::tokens::{SessionTokens, TokenGrant};
use super::views::VIEW_IMAGE;

const BINARY: &str = "fugue-mcp-bridge";

/// What a vendor session is started with to reach Fugue's tools.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Bridge {
    pub(crate) binary: String,
    pub(crate) socket: String,
}

impl Bridge {
    /// The bridge beside `executable`, serving from `socket`. `None` when there is no such
    /// program, or a path is not one the vendor's configuration can name.
    pub(crate) fn beside(executable: &Path, socket: &Path) -> Option<Self> {
        // Where the program really is, not a link someone made to it.
        let binary = executable.canonicalize().ok()?.parent()?.join(BINARY);
        let found = std::fs::metadata(&binary).ok()?;
        if !found.is_file() || found.permissions().mode() & 0o111 == 0 || !socket.is_absolute() {
            return None;
        }
        Some(Self { binary: binary.to_str()?.to_owned(), socket: socket.to_str()?.to_owned() })
    }

    /// [`Self::beside`] the running host.
    pub(crate) fn of_this_host(socket: &Path) -> Option<Self> {
        Self::beside(&std::env::current_exe().ok()?, socket)
    }

    /// Gives the start of `spec` a token of its own and this bridge. Pre-approved, by their exact
    /// names: the image tool, which only reads an image the user attached to this very session,
    /// and the tools of the groups the role has, which never ask.
    pub(crate) fn equip(
        &self,
        tokens: &Arc<SessionTokens>,
        role: &str,
        workspace_id: &str,
        spec: &mut StartSpec,
    ) -> Result<TokenGrant, Error> {
        let (token, grant) = tokens.mint(&spec.session_id, role, workspace_id)?;
        spec.session_token = token;
        spec.bridge_binary.clone_from(&self.binary);
        spec.bridge_socket.clone_from(&self.socket);
        let grouped = tokens.groups().tools(role).into_iter().map(|tool| tool.name);
        spec.bridge_pre_approved = std::iter::once(VIEW_IMAGE).chain(grouped).map(str::to_owned).collect();
        Ok(grant)
    }
}

#[cfg(test)]
#[path = "tests/bridge.rs"]
mod tests;
