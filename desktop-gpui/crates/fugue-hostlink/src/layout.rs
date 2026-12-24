//! The window's saved slot layout over `fugue.appstate.v1` (FUG-436): the two typed calls and the rules that keep
//! them small. The host keeps the layout as opaque bytes (a versioned JSON document the app owns); what is in it is
//! the store's business (`fugue-store/src/layout_doc.rs`), not this file's.
//!
//! The read is `ListWindows`, because the service has no `GetWindow`: the answer holds every saved window and only
//! the one asked for is kept. A write names the revision it saw (compare and swap) and is refused here, before any
//! call, when the document is over `MAX_LAYOUT_WRITE_BYTES`. `DeleteWindow` is not allowlisted.

use super::accounts::RpcFailure;
use super::client::HostClient;
use super::error::LinkError;
use super::methods::{LIST_WINDOWS_RPC, PUT_WINDOW_RPC};
use super::pb::appstate as pb;
use super::redacted::redacted_debug;

/// The largest document this client writes: room for six slots and their File tabs with caret and scroll. The store leaves
/// tabs out until its document fits, so the grid is saved whatever the paths are. The host allows 64 KiB.
pub const MAX_LAYOUT_WRITE_BYTES: usize = 16 * 1024;
/// The host's own limit for a layout (`MaxLayoutBytes`): a stored document may be as large as another client made it. A larger
/// one is not read (it is treated as unreadable), though its revision still counts.
pub const MAX_LAYOUT_READ_BYTES: usize = 64 * 1024;

/// The host refused the write because the stored revision moved on (`appstate.revision_conflict`).
pub const CODE_CONFLICT: &str = "layout.conflict";
/// The document is over `MAX_LAYOUT_WRITE_BYTES`; nothing was sent.
pub const CODE_TOO_LARGE: &str = "layout.too_large";
const HOST_CODE_CONFLICT: &str = "appstate.revision_conflict";

impl std::fmt::Debug for pb::PutWindowRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PutWindowRequest")
            .field("command_id", &self.command_id)
            .field("window_id", &self.window_id)
            .field("expected_revision", &self.expected_revision)
            .field("bytes", &self.layout.len())
            .finish()
    }
}

impl std::fmt::Debug for pb::SavedWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SavedWindow")
            .field("window_id", &self.window_id)
            .field("revision", &self.revision)
            .field("bytes", &self.layout.len())
            .finish()
    }
}

impl std::fmt::Debug for pb::ListWindowsResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ListWindowsResponse").field("windows", &self.windows.len()).finish()
    }
}

/// One window's stored layout. `revision` is the compare-and-swap token of the next write; 0 means nothing was ever
/// stored for this window. `document` is empty for a window never stored and for one stored over the read limit.
#[derive(Clone, PartialEq, Eq)]
pub struct SavedLayout {
    pub revision: u64,
    pub document: Vec<u8>,
}

// The document names sessions and paths: only its size is printed.
redacted_debug!(SavedLayout, "SavedLayout", revision);

/// The layout of `window_id` in a `ListWindows` answer; `revision` 0 and no document when the host holds none for it.
pub(crate) fn pick(response: pb::ListWindowsResponse, window_id: &str) -> SavedLayout {
    let found = response.windows.into_iter().find(|w| w.window_id == window_id);
    match found {
        None => SavedLayout { revision: 0, document: Vec::new() },
        Some(w) if w.layout.len() > MAX_LAYOUT_READ_BYTES => SavedLayout { revision: w.revision, document: Vec::new() },
        Some(w) => SavedLayout { revision: w.revision, document: w.layout },
    }
}

/// The failure of a write: the host's conflict code becomes ours, so the store need not know the host's.
pub fn put_failure(error: LinkError) -> RpcFailure {
    let failure = RpcFailure::from(error);
    if failure.code == HOST_CODE_CONFLICT {
        return RpcFailure { code: CODE_CONFLICT.into() };
    }
    failure
}

impl HostClient {
    /// The stored layout of one window.
    pub async fn saved_layout(&self, window_id: &str) -> Result<SavedLayout, LinkError> {
        Ok(pick(self.unary(&LIST_WINDOWS_RPC, &pb::ListWindowsRequest {}).await?, window_id))
    }

    /// Stores `document` as the layout of `window_id` if the host still holds `expected_revision`; returns the new revision.
    pub async fn put_layout(&self, command_id: &str, window_id: &str, expected_revision: u64, document: Vec<u8>) -> Result<u64, LinkError> {
        let request = pb::PutWindowRequest {
            command_id: command_id.to_owned(),
            window_id: window_id.to_owned(),
            expected_revision,
            layout: document,
        };
        Ok(self.unary(&PUT_WINDOW_RPC, &request).await?.revision)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(id: &str, revision: u64, layout: &[u8]) -> pb::SavedWindow {
        pb::SavedWindow { window_id: id.into(), revision, layout: layout.to_vec(), updated_at: None }
    }

    #[test]
    fn only_the_asked_window_is_kept() {
        let response = pb::ListWindowsResponse { windows: vec![saved("other", 9, b"{}"), saved("mine", 3, b"{\"a\":1}")] };
        let got = pick(response, "mine");
        assert_eq!((got.revision, got.document.as_slice()), (3, &b"{\"a\":1}"[..]));
    }

    #[test]
    fn a_window_the_host_does_not_hold_reads_as_revision_zero_and_nothing() {
        let got = pick(pb::ListWindowsResponse { windows: vec![saved("other", 9, b"{}")] }, "mine");
        assert_eq!((got.revision, got.document.len()), (0, 0));
    }

    #[test]
    fn a_document_over_the_read_limit_keeps_its_revision_and_loses_its_text() {
        let big = vec![b' '; MAX_LAYOUT_READ_BYTES + 1];
        let got = pick(pb::ListWindowsResponse { windows: vec![saved("mine", 5, &big)] }, "mine");
        assert_eq!((got.revision, got.document.len()), (5, 0));
    }

    #[test]
    fn the_hosts_conflict_becomes_the_layout_one_and_the_debug_text_hides_the_document() {
        let conflict = LinkError::Refused(Box::new(crate::HostError {
            code: "failed_precondition".into(),
            detail: Some(crate::pb::host::ErrorDetail { code: HOST_CODE_CONFLICT.into(), ..Default::default() }),
        }));
        assert_eq!(put_failure(conflict).code, CODE_CONFLICT);
        assert_eq!(put_failure(LinkError::Unavailable).code, "unavailable");
        let request = pb::PutWindowRequest { layout: b"secret-session".to_vec(), ..Default::default() };
        assert!(!format!("{request:?}").contains("secret-session"));
    }
}
