//! Purpose: Generated protobuf messages and ConnectRPC service definitions for the Fugue Host API v1 contracts.
//! Owner: Fugue core maintainers (FUG-567).
//! Callers: `fugue-hostd` (and future core services).

pub mod generated {
    #[allow(
        clippy::all,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::todo,
        clippy::unimplemented,
        clippy::dbg_macro,
        reason = "generated code emitted by connectrpc-build and buffa"
    )]
    pub mod inner {
        include!(concat!(env!("OUT_DIR"), "/_connectrpc.rs"));
    }
    pub use inner::*;
}

/// Sets `HostStatusResponse.started_at` without exposing `buffa` or `buffa-types` to callers.
pub fn set_status_started_at(resp: &mut generated::fugue::host::v1::HostStatusResponse, seconds: i64, nanos: i32) {
    resp.started_at = buffa::MessageField::some(buffa_types::google::protobuf::Timestamp { seconds, nanos, ..Default::default() });
}

/// Extracts the `ClientKind` enum value from a `HelloRequest` without exposing `buffa` to callers.
pub fn hello_client_kind(req: &generated::fugue::host::v1::HelloRequest) -> Option<generated::fugue::host::v1::ClientKind> {
    req.client_kind.as_known()
}

/// Sets `HostStatusResponse.clients` without exposing `buffa` wrapper types to callers.
pub fn set_status_clients(resp: &mut generated::fugue::host::v1::HostStatusResponse, clients: generated::fugue::host::v1::ClientCounts) {
    resp.clients = buffa::MessageField::some(clients);
}

/// Sets `GetEffectiveConfigResponse.values` from a JSON object, without exposing `buffa-types`.
pub fn set_effective_values(
    resp: &mut generated::fugue::workspace::v1::GetEffectiveConfigResponse,
    values: serde_json::Value,
) -> Result<(), serde_json::Error> {
    let object: buffa_types::google::protobuf::Struct = serde_json::from_value(values)?;
    resp.values = buffa::MessageField::some(object);
    Ok(())
}

/// The operation of a config patch; `None` for one this version does not know.
pub fn patch_op(patch: &generated::fugue::workspace::v1::ConfigPatch) -> Option<generated::fugue::workspace::v1::ConfigPatchOp> {
    patch.op.as_known()
}

/// The value of a config patch as JSON; `None` when it carries none. An error is a number JSON
/// cannot hold.
pub fn patch_value(patch: &generated::fugue::workspace::v1::ConfigPatch) -> Result<Option<serde_json::Value>, serde_json::Error> {
    patch.value.as_option().map(serde_json::to_value).transpose()
}

/// Sets `SavedWindow.updated_at` without exposing `buffa` or `buffa-types` to callers.
pub fn set_saved_window_updated_at(window: &mut generated::fugue::appstate::v1::SavedWindow, seconds: i64, nanos: i32) {
    window.updated_at = buffa::MessageField::some(buffa_types::google::protobuf::Timestamp { seconds, nanos, ..Default::default() });
}

#[cfg(test)]
mod tests {
    use super::generated::fugue::host::v1::{ClientKind, HelloRequest, HelloResponse};
    use buffa::Message;

    #[test]
    fn the_session_token_is_not_printed() {
        let request = super::generated::fugue::sessiontools::v1::AttachRequest { session_token: "s3cret".to_owned(), ..Default::default() };
        assert!(!format!("{request:?}").contains("s3cret"));
    }

    #[test]
    fn a_passphrase_is_not_printed() {
        let request = super::generated::fugue::vault::v1::UnlockRequest { passphrase: vec![b'z'; 10], ..Default::default() };
        let printed = format!("{request:?}");
        assert!(!printed.contains("122, 122") && !printed.contains("zz"), "{printed}");
    }

    #[test]
    fn hello_round_trip() {
        let req = HelloRequest {
            client_name: "fugue-test".to_string(),
            client_version: "0.0.0".to_string(),
            supported_api_versions: vec!["v1".to_string()],
            client_kind: ClientKind::CLIENT_KIND_CLI.into(),
            ..Default::default()
        };
        let encoded = req.encode_to_vec();
        let decoded = HelloRequest::decode(&mut encoded.as_slice()).unwrap();
        assert_eq!(decoded.client_name, "fugue-test");
        assert_eq!(decoded.supported_api_versions, vec!["v1".to_string()]);

        let resp = HelloResponse { api_version: "v1".to_string(), host_version: "0.0.0".to_string(), ..Default::default() };
        let resp_bytes = resp.encode_to_vec();
        let resp_decoded = HelloResponse::decode(&mut resp_bytes.as_slice()).unwrap();
        assert_eq!(resp_decoded.api_version, "v1");
    }
}
