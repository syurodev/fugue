use std::collections::BTreeMap;

use fugue_platform::errcode::Error;

use super::*;

/// The Connect codes of the Go host, recorded from `internal/hostapi`.
const GO: &str = include_str!("../../testdata/connect_codes.json");

/// The stable code a client reads in the detail of a refusal.
pub(crate) fn reason(err: &RpcError) -> String {
    use base64::Engine;
    let base64 = base64::engine::general_purpose::STANDARD_NO_PAD;
    err.proto_detail()
        .and_then(|detail| base64.decode(&detail.encoded).ok())
        .and_then(|bytes| fugue_rpc::decode_message::<ErrorDetail>(&bytes).ok())
        .map(|detail| detail.code)
        .unwrap_or_default()
}

#[test]
fn every_public_code_maps_to_the_transport_code_the_go_host_sends() {
    let mut go: BTreeMap<String, String> = serde_json::from_str(GO).unwrap();
    // A code of the Rust host alone (FUG-703).
    go.insert("vendor.attachment_too_large".to_owned(), "resource_exhausted".to_owned());
    // Codes of the Rust host alone (FUG-731).
    go.insert("database.password_expired".to_owned(), "failed_precondition".to_owned());
    go.insert("database.connection_changed".to_owned(), "failed_precondition".to_owned());
    let public: Vec<Code> = Code::ALL.iter().copied().filter(|c| c.is_public()).collect();
    assert_eq!(go.len(), public.len());
    for code in public {
        assert_eq!(connect_code(code).as_str(), go[code.as_str()], "{code}");
    }
}

#[test]
fn a_hidden_failure_carries_neither_its_message_nor_a_detail() {
    let err = rpc_error(&Error::new(Code::Internal, "disk at /private failed"));
    assert_eq!(err.code(), ErrorCode::Internal);
    assert_eq!(err.message(), "internal error");
    assert!(err.proto_detail().is_none());
    assert!(rpc_error(&Error::new(Code::NotFound, "gone")).proto_detail().is_some());
}
