//! Connect error bodies: the unary error JSON and the streaming end-stream JSON share one shape. A
//! version mismatch rides in a detail, not in the code, so details are decoded here too.

use base64::engine::general_purpose::STANDARD_NO_PAD;
use base64::Engine as _;
use prost::Message;
use serde::Deserialize;

use super::error::{HostError, LinkError};
use super::pb::host::ErrorDetail;

#[derive(Deserialize)]
struct Detail {
    #[serde(default)]
    r#type: String,
    #[serde(default)]
    value: String,
}

/// The type of the one detail read, bare or as a type URL.
const DETAIL_TYPE: &str = "fugue.host.v1.ErrorDetail";
const DETAIL_TYPE_URL: &str = "type.googleapis.com/fugue.host.v1.ErrorDetail";
/// The Connect status codes. Anything else on the wire is not one, and is kept as `unknown`.
const CONNECT_CODES: [&str; 16] = [
    "canceled",
    "unknown",
    "invalid_argument",
    "deadline_exceeded",
    "not_found",
    "already_exists",
    "permission_denied",
    "resource_exhausted",
    "failed_precondition",
    "aborted",
    "out_of_range",
    "unimplemented",
    "internal",
    "unavailable",
    "data_loss",
    "unauthenticated",
];

/// An ErrorDetail holds a code, a short version list and a few numbers: far below this.
const MAX_DETAIL_BYTES: usize = 1024;
/// Details read per error. The host attaches one.
const MAX_DETAILS: usize = 2;

#[derive(Deserialize)]
struct WireError {
    #[serde(default)]
    code: String,
    #[serde(default)]
    details: Vec<Detail>,
}

#[derive(Deserialize)]
struct EndStream {
    #[serde(default)]
    error: Option<WireError>,
}

impl WireError {
    /// The first detail that is an `ErrorDetail`, bounded and valid. The body crosses a process boundary, so
    /// anything else is ignored: another type, an oversize value, bad base64 or bytes that do not decode.
    fn detail(&self) -> Option<ErrorDetail> {
        self.details.iter().take(MAX_DETAILS).find_map(|detail| {
            if !matches!(detail.r#type.as_str(), DETAIL_TYPE | DETAIL_TYPE_URL) || detail.value.len() > MAX_DETAIL_BYTES * 4 / 3 + 4 {
                return None;
            }
            // Connect writes detail bytes as base64 without padding; tolerate padding anyway.
            let raw = STANDARD_NO_PAD.decode(detail.value.trim_end_matches('=')).ok()?;
            if raw.is_empty() || raw.len() > MAX_DETAIL_BYTES {
                return None;
            }
            ErrorDetail::decode(raw.as_slice()).ok()
        })
    }

    fn into_link_error(self) -> LinkError {
        let detail = self.detail();
        if self.code == "failed_precondition" {
            if let Some(d) = detail.as_ref().filter(|d| d.code.eq_ignore_ascii_case("unsupported_version")) {
                return LinkError::VersionMismatch { host_versions: d.supported_api_versions.clone() };
            }
        }
        // The code reaches matches and, in the end, a screen's logic: only a Connect code passes as one.
        let code = if CONNECT_CODES.contains(&self.code.as_str()) { self.code } else { "unknown".to_owned() };
        LinkError::Refused(Box::new(HostError { code, detail }))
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
            Err(LinkError::Refused(err)) => assert_eq!(err.code, "not_found"),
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

    fn body_with(code: &str, detail: &ErrorDetail) -> String {
        let value = STANDARD_NO_PAD.encode(detail.encode_to_vec());
        format!(r#"{{"code":"{code}","message":"secret /path","details":[{{"type":"fugue.host.v1.ErrorDetail","value":"{value}"}}]}}"#)
    }

    #[test]
    fn a_refusal_carries_the_public_code_and_retry_after_but_no_message() {
        let detail = ErrorDetail { code: "vault.rate_limited".into(), retry_after_seconds: 42, ..Default::default() };
        match unary_error(body_with("resource_exhausted", &detail).as_bytes()) {
            LinkError::Refused(err) => {
                assert_eq!(err.code, "resource_exhausted");
                assert_eq!(err.public_code(), Some("vault.rate_limited"));
                assert_eq!(err.retry_after_seconds(), 42);
                assert!(!format!("{err:?}").contains("secret"));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_detail_that_is_foreign_oversize_or_broken_is_dropped() {
        let wrong_type = r#"{"code":"internal","details":[{"type":"other.Detail","value":"CgFh"}]}"#;
        let broken = r#"{"code":"internal","details":[{"type":"fugue.host.v1.ErrorDetail","value":"!!!"}]}"#;
        let huge = format!(r#"{{"code":"internal","details":[{{"type":"fugue.host.v1.ErrorDetail","value":"{}"}}]}}"#, "A".repeat(4000));
        for body in [wrong_type.to_owned(), broken.to_owned(), huge] {
            match unary_error(body.as_bytes()) {
                LinkError::Refused(err) => assert!(err.detail.is_none() && err.public_code().is_none(), "{body}"),
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn a_code_outside_the_connect_codes_is_unknown_and_a_type_url_is_accepted() {
        let detail = ErrorDetail { code: "vault.locked".into(), ..Default::default() };
        let value = STANDARD_NO_PAD.encode(detail.encode_to_vec());
        let url =
            format!(r#"{{"code":"not_a_code","details":[{{"type":"type.googleapis.com/fugue.host.v1.ErrorDetail","value":"{value}"}}]}}"#);
        match unary_error(url.as_bytes()) {
            LinkError::Refused(err) => assert_eq!((err.code.as_str(), err.public_code()), ("unknown", Some("vault.locked"))),
            other => panic!("{other:?}"),
        }
        let lookalike = format!(r#"{{"code":"internal","details":[{{"type":"evil.fugue.host.v1.ErrorDetail","value":"{value}"}}]}}"#);
        match unary_error(lookalike.as_bytes()) {
            LinkError::Refused(err) => assert!(err.detail.is_none()),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_body_that_is_not_connect_json_is_unavailable() {
        assert!(matches!(unary_error(b"upstream timeout"), LinkError::Unavailable));
    }
}
