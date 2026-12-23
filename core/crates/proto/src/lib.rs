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

#[cfg(test)]
mod tests {
    use super::generated::fugue::host::v1::{ClientKind, HelloRequest, HelloResponse};
    use buffa::Message;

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
