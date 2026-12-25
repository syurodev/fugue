//! Structured RPC error codes, errors and base64-encoded detail payloads.

use std::fmt;

use base64::engine::general_purpose::STANDARD_NO_PAD;
use base64::Engine;
use serde::{Deserialize, Serialize};

/// Maximum accepted length in bytes for a base64-encoded [`ErrorDetail`] payload.
pub const MAX_ERROR_DETAIL_ENCODED_BYTES: usize = 16 * 1024;

/// Convenience alias for RPC fallible results.
pub type RpcResult<T> = Result<T, RpcError>;

/// Canonical error codes mirroring the Host API ConnectRPC error contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidArgument,
    NotFound,
    AlreadyExists,
    PermissionDenied,
    Unauthenticated,
    FailedPrecondition,
    ResourceExhausted,
    Unimplemented,
    Internal,
    Unavailable,
    Canceled,
    DeadlineExceeded,
}

impl ErrorCode {
    /// Returns the wire name used in ConnectRPC status codes and logs.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidArgument => "invalid_argument",
            Self::NotFound => "not_found",
            Self::AlreadyExists => "already_exists",
            Self::PermissionDenied => "permission_denied",
            Self::Unauthenticated => "unauthenticated",
            Self::FailedPrecondition => "failed_precondition",
            Self::ResourceExhausted => "resource_exhausted",
            Self::Unimplemented => "unimplemented",
            Self::Internal => "internal",
            Self::Unavailable => "unavailable",
            Self::Canceled => "canceled",
            Self::DeadlineExceeded => "deadline_exceeded",
        }
    }

    /// Maps this Fugue error code onto the underlying ConnectRPC status code.
    pub(crate) fn to_connect_code(self) -> connectrpc::error::ErrorCode {
        match self {
            Self::InvalidArgument => connectrpc::error::ErrorCode::InvalidArgument,
            Self::NotFound => connectrpc::error::ErrorCode::NotFound,
            Self::AlreadyExists => connectrpc::error::ErrorCode::AlreadyExists,
            Self::PermissionDenied => connectrpc::error::ErrorCode::PermissionDenied,
            Self::Unauthenticated => connectrpc::error::ErrorCode::Unauthenticated,
            Self::FailedPrecondition => connectrpc::error::ErrorCode::FailedPrecondition,
            Self::ResourceExhausted => connectrpc::error::ErrorCode::ResourceExhausted,
            Self::Unimplemented => connectrpc::error::ErrorCode::Unimplemented,
            Self::Internal => connectrpc::error::ErrorCode::Internal,
            Self::Unavailable => connectrpc::error::ErrorCode::Unavailable,
            Self::Canceled => connectrpc::error::ErrorCode::Canceled,
            Self::DeadlineExceeded => connectrpc::error::ErrorCode::DeadlineExceeded,
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Typed, non-secret error detail attached to an [`RpcError`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorDetail {
    /// Public machine-readable error code (never a raw internal or secret string).
    pub code: String,
    /// Optional safe message written for end users.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_message: Option<String>,
}

impl ErrorDetail {
    /// Creates a new detail with a public code and no user message.
    pub fn new(code: impl Into<String>) -> Self {
        Self { code: code.into(), user_message: None }
    }

    /// Attaches a fixed, safe user-facing message.
    pub fn with_user_message(mut self, message: impl Into<String>) -> Self {
        self.user_message = Some(message.into());
        self
    }

    /// Encodes the detail payload as unpadded standard base64 JSON suitable for Connect error details.
    pub fn encode_base64(&self) -> RpcResult<String> {
        let json = serde_json::to_vec(self).map_err(|_| RpcError::new(ErrorCode::Internal, "failed to encode error detail"))?;
        Ok(STANDARD_NO_PAD.encode(json))
    }

    /// Decodes a detail payload previously produced by [`Self::encode_base64`].
    pub fn decode_base64(encoded: &str) -> RpcResult<Self> {
        if encoded.len() > MAX_ERROR_DETAIL_ENCODED_BYTES {
            return Err(RpcError::new(ErrorCode::InvalidArgument, "error detail exceeds maximum encoded size"));
        }
        let bytes =
            STANDARD_NO_PAD.decode(encoded).map_err(|_| RpcError::new(ErrorCode::InvalidArgument, "invalid base64 error detail"))?;
        serde_json::from_slice(&bytes).map_err(|_| RpcError::new(ErrorCode::InvalidArgument, "invalid json error detail"))
    }
}

/// Typed, non-secret protobuf error detail encoded as unpadded base64 for ConnectRPC wire parity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtoErrorDetail {
    /// Bare fully-qualified protobuf type name, e.g. `fugue.host.v1.ErrorDetail`.
    pub type_url: String,
    /// Unpadded standard base64 encoding of the serialized protobuf wire bytes.
    pub encoded: String,
}

impl ProtoErrorDetail {
    /// Encodes serialized protobuf wire bytes into a ConnectRPC-compatible detail.
    pub fn from_wire_bytes(type_url: impl Into<String>, wire_bytes: &[u8]) -> Self {
        Self { type_url: type_url.into(), encoded: STANDARD_NO_PAD.encode(wire_bytes) }
    }
}

/// Fugue-owned RPC error returned across the `fugue-rpc` boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RpcError {
    code: ErrorCode,
    message: String,
    detail: Option<Box<ErrorDetail>>,
    proto_detail: Option<Box<ProtoErrorDetail>>,
}

impl RpcError {
    /// Constructs a new RPC error with a code and safe summary message.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), detail: None, proto_detail: None }
    }

    /// Attaches a typed [`ErrorDetail`] to this error.
    pub fn with_detail(mut self, detail: ErrorDetail) -> Self {
        self.detail = Some(Box::new(detail));
        self
    }

    /// Attaches a protobuf-encoded [`ProtoErrorDetail`] to this error for wire parity.
    pub fn with_proto_detail(mut self, type_url: impl Into<String>, wire_bytes: &[u8]) -> Self {
        self.proto_detail = Some(Box::new(ProtoErrorDetail::from_wire_bytes(type_url, wire_bytes)));
        self
    }

    /// Returns the error code.
    pub fn code(&self) -> ErrorCode {
        self.code
    }

    /// Returns the summary message.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Returns the attached detail, if any.
    pub fn detail(&self) -> Option<&ErrorDetail> {
        self.detail.as_deref()
    }

    /// Returns the attached protobuf wire detail, if any.
    pub fn proto_detail(&self) -> Option<&ProtoErrorDetail> {
        self.proto_detail.as_deref()
    }

    /// Converts this Fugue error into a ConnectRPC transport error.
    pub(crate) fn into_connect_error(self) -> connectrpc::error::ConnectError {
        let mut err = connectrpc::error::ConnectError::new(self.code.to_connect_code(), self.message);
        if let Some(pd) = self.proto_detail {
            err = err.with_detail(connectrpc::error::ErrorDetail { type_url: pd.type_url, value: Some(pd.encoded), debug: None });
        }
        err
    }
}

impl fmt::Display for RpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for RpcError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_display_and_code() {
        let err = RpcError::new(ErrorCode::PermissionDenied, "peer uid mismatch")
            .with_detail(ErrorDetail::new("auth.denied").with_user_message("access denied"));
        assert_eq!(err.code(), ErrorCode::PermissionDenied);
        assert_eq!(err.to_string(), "permission_denied: peer uid mismatch");
        assert_eq!(err.detail().unwrap().code, "auth.denied");
    }

    #[test]
    fn maps_every_error_code_to_connectrpc() {
        use connectrpc::error::ErrorCode as Cc;
        let cases = [
            (ErrorCode::InvalidArgument, Cc::InvalidArgument),
            (ErrorCode::NotFound, Cc::NotFound),
            (ErrorCode::AlreadyExists, Cc::AlreadyExists),
            (ErrorCode::PermissionDenied, Cc::PermissionDenied),
            (ErrorCode::Unauthenticated, Cc::Unauthenticated),
            (ErrorCode::FailedPrecondition, Cc::FailedPrecondition),
            (ErrorCode::ResourceExhausted, Cc::ResourceExhausted),
            (ErrorCode::Unimplemented, Cc::Unimplemented),
            (ErrorCode::Internal, Cc::Internal),
            (ErrorCode::Unavailable, Cc::Unavailable),
        ];
        for (fugue_code, connect_code) in cases {
            assert_eq!(fugue_code.to_connect_code(), connect_code);
        }
        let _ = std::any::type_name::<buffa_types::google::protobuf::Timestamp>();
    }

    #[test]
    fn error_detail_base64_round_trip() {
        let detail = ErrorDetail::new("unsupported_version").with_user_message("update required");
        let encoded = detail.encode_base64().unwrap();
        let decoded = ErrorDetail::decode_base64(&encoded).unwrap();
        assert_eq!(decoded, detail);
    }

    #[test]
    fn error_detail_rejects_corrupt_and_oversized_base64() {
        let err = ErrorDetail::decode_base64("!!!not-base64!!!").unwrap_err();
        assert_eq!(err.code(), ErrorCode::InvalidArgument);

        let oversized = "A".repeat(MAX_ERROR_DETAIL_ENCODED_BYTES + 1);
        let err = ErrorDetail::decode_base64(&oversized).unwrap_err();
        assert_eq!(err.code(), ErrorCode::InvalidArgument);
    }
}
