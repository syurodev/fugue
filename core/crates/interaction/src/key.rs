//! The operation id of a request: one check of Fugue's tools, or one request of a vendor's turn.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use fugue_platform::errcode::{Code, Error};

/// The id of a check of one of Fugue's tools.
pub fn native_operation_key(invocation_id: &str, attempt_id: &str, check_generation: u64) -> Result<String, Error> {
    if invocation_id.is_empty() || attempt_id.is_empty() || check_generation == 0 {
        return Err(refused("native operation key requires invocation ID, attempt ID and a nonzero generation"));
    }
    if invocation_id.contains(':') || attempt_id.contains(':') {
        return Err(refused("operation key components must not contain the key separator"));
    }
    Ok(format!("native:{invocation_id}:{attempt_id}:{check_generation}"))
}

/// The id of a vendor's request. The parts are encoded, so that a vendor id holding the separator
/// can never read as another request's.
pub fn vendor_operation_key(session_id: &str, turn_id: &str, vendor_request_id: &str) -> Result<String, Error> {
    if session_id.is_empty() || turn_id.is_empty() || vendor_request_id.is_empty() {
        return Err(refused("vendor operation key requires session, turn and vendor request IDs"));
    }
    let part = |text: &str| URL_SAFE_NO_PAD.encode(text);
    Ok(format!("vendor:{}:{}:{}", part(session_id), part(turn_id), part(vendor_request_id)))
}

fn refused(message: &'static str) -> Error {
    Error::new(Code::InvalidArgument, message)
}
