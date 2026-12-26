use std::collections::BTreeMap;

use fugue_platform::errcode::Error;

use super::*;

/// Written and checked by `TestConnectCodesForTheRustPortAreCurrent` of `internal/hostapi`.
const GO: &str = include_str!("../../testdata/connect_codes.json");

#[test]
fn every_public_code_maps_to_the_transport_code_the_go_host_sends() {
    let go: BTreeMap<String, String> = serde_json::from_str(GO).unwrap();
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
