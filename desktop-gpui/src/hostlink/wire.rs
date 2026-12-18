//! Connect error bodies: the unary error JSON and the streaming end-stream JSON share one shape. A
//! version mismatch rides in a detail, not in the code, so details are decoded here too.

use base64::engine::general_purpose::STANDARD_NO_PAD;
use base64::Engine as _;
use prost::Message;
use serde::Deserialize;

use super::error::LinkError;
use super::pb::host::ErrorDetail;

#[derive(Deserialize)]
struct Detail {
    #[serde(default)]
    r#type: String,
    #[serde(default)]
    value: String,
}

#[derive(Deserialize)]
struct WireError {
    #[serde(default)]
    code: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    details: Vec<Detail>,
}

#[derive(Deserialize)]
struct EndStream {
    #[serde(default)]
    error: Option<WireError>,
}

impl WireError {
    fn into_link_error(self) -> LinkError {
        if self.code == "failed_precondition" {
            for detail in &self.details {
                if !detail.r#type.ends_with("fugue.host.v1.ErrorDetail") {
                    continue;
                }
                // Connect writes detail bytes as base64 without padding; tolerate padding anyway.
                let Ok(raw) = STANDARD_NO_PAD.decode(detail.value.trim_end_matches('=')) else { continue };
                let Ok(decoded) = ErrorDetail::decode(raw.as_slice()) else { continue };
                if decoded.code.eq_ignore_ascii_case("unsupported_version") {
                    return LinkError::VersionMismatch { host_versions: decoded.supported_api_versions };
                }
            }
        }
        LinkError::Refused { code: self.code, message: self.message }
    }
}

/// The error a non-200 unary answer carries. A body that is not Connect JSON is the host being
/// unreachable behind a proxy-like failure, which this client reports as unavailable.
pub fn unary_error(body: &[u8]) -> LinkError {
    match serde_json::from_slice::<WireError>(body) {
        Ok(parsed) if !parsed.code.is_empty() => parsed.into_link_error(),
        _ => LinkError::Unavailable,
    }
}

/// The end-stream envelope: `Ok(())` for a clean end, the host's error otherwise.
pub fn end_stream(body: &[u8]) -> Result<(), LinkError> {
    let parsed: EndStream = serde_json::from_slice(body).map_err(|_| LinkError::Protocol("the end-stream message is not JSON"))?;
    match parsed.error {
        Some(err) => Err(err.into_link_error()),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clean_end_stream_is_ok() {
        assert!(end_stream(b"{}").is_ok());
        assert!(end_stream(br#"{"metadata":{}}"#).is_ok());
    }

    #[test]
    fn an_end_stream_error_is_the_hosts_refusal() {
        match end_stream(br#"{"error":{"code":"not_found","message":"gone"}}"#) {
            Err(LinkError::Refused { code, .. }) => assert_eq!(code, "not_found"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_end_stream_that_is_not_json_is_a_protocol_error() {
        assert!(matches!(end_stream(b"<html>"), Err(LinkError::Protocol(_))));
    }

    #[test]
    fn the_unsupported_version_detail_is_a_version_mismatch() {
        let detail = ErrorDetail { code: "unsupported_version".into(), supported_api_versions: vec!["v2".into()], ..Default::default() };
        let value = STANDARD_NO_PAD.encode(detail.encode_to_vec());
        let body = format!(
            r#"{{"code":"failed_precondition","message":"x","details":[{{"type":"fugue.host.v1.ErrorDetail","value":"{value}"}}]}}"#
        );
        match unary_error(body.as_bytes()) {
            LinkError::VersionMismatch { host_versions } => assert_eq!(host_versions, ["v2"]),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_body_that_is_not_connect_json_is_unavailable() {
        assert!(matches!(unary_error(b"upstream timeout"), LinkError::Unavailable));
    }
}
