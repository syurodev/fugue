//! The RPC paths the app may call (the counterpart of `desktop/src/shared/allowlist.ts`). The transport
//! refuses everything else before it builds a request, so a write RPC cannot be sent by mistake.

use super::error::LinkError;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CallKind {
    Unary,
    ServerStream,
}

pub const HELLO: &str = "/fugue.host.v1.HostService/Hello";
pub const HOST_STATUS: &str = "/fugue.host.v1.HostService/HostStatus";
pub const SUBSCRIBE: &str = "/fugue.host.v1.HostService/Subscribe";
pub const LIST_SESSIONS: &str = "/fugue.vendors.v1.VendorService/ListSessions";
pub const LIST_WORKSPACES: &str = "/fugue.workspace.v1.WorkspaceService/ListWorkspaces";
pub const TRANSCRIPT_PAGE: &str = "/fugue.transcript.v1.TranscriptService/TranscriptPage";

const ALLOWED: [(&str, CallKind); 6] = [
    (HELLO, CallKind::Unary),
    (HOST_STATUS, CallKind::Unary),
    (SUBSCRIBE, CallKind::ServerStream),
    (LIST_SESSIONS, CallKind::Unary),
    (LIST_WORKSPACES, CallKind::Unary),
    (TRANSCRIPT_PAGE, CallKind::Unary),
];

/// Passes only an exact path with the call kind it is listed under.
pub fn check(path: &str, kind: CallKind) -> Result<(), LinkError> {
    if ALLOWED.contains(&(path, kind)) {
        Ok(())
    } else {
        Err(LinkError::NotAllowed(path.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_path_passes_only_under_its_own_kind() {
        assert!(check(HELLO, CallKind::Unary).is_ok());
        assert!(check(SUBSCRIBE, CallKind::ServerStream).is_ok());
        assert!(matches!(check(SUBSCRIBE, CallKind::Unary), Err(LinkError::NotAllowed(_))));
        assert!(matches!(check(HELLO, CallKind::ServerStream), Err(LinkError::NotAllowed(_))));
    }

    #[test]
    fn an_unlisted_or_inexact_path_is_refused() {
        for path in ["/fugue.host.v1.HostService/Shutdown", "/fugue.host.v1.HostService/Hello/", "fugue.host.v1.HostService/Hello", ""] {
            assert!(matches!(check(path, CallKind::Unary), Err(LinkError::NotAllowed(_))), "{path}");
        }
    }
}
