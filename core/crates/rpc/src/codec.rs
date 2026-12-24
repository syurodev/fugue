//! Fugue-owned message codec boundary hiding `buffa` and `connectrpc` serialization traits.

use buffa::Message;
use connectrpc::codec::{JsonDeserialize, JsonSerialize};

use crate::error::{ErrorCode, RpcError, RpcResult};

mod sealed {
    pub trait Sealed {}
    impl<T> Sealed for T where T: buffa::Message + connectrpc::codec::JsonDeserialize + connectrpc::codec::JsonSerialize + Send + 'static {}
}

/// Marker trait implemented automatically for generated protobuf messages carried over `fugue-rpc`.
pub trait RpcMessage: sealed::Sealed + Message + JsonDeserialize + JsonSerialize + Send + 'static {}

impl<T> RpcMessage for T where T: Message + JsonDeserialize + JsonSerialize + Send + 'static {}

/// Encodes a protobuf message into wire bytes without exposing `buffa` to callers.
pub fn encode_message<M: RpcMessage>(msg: &M) -> Vec<u8> {
    Message::encode_to_vec(msg)
}

/// Decodes a protobuf message from wire bytes without exposing `buffa` to callers.
pub fn decode_message<M: RpcMessage>(bytes: &[u8]) -> RpcResult<M> {
    M::decode(&mut &bytes[..]).map_err(|_| RpcError::new(ErrorCode::InvalidArgument, "failed to decode protobuf message"))
}

#[cfg(test)]
mod tests {
    /// A workspace build unifies `serde_json` features, and one of them (`arbitrary_precision`) makes the
    /// protobuf JSON types read a fraction as a map.
    #[test]
    fn a_json_fraction_stays_a_number_in_protobuf_json() {
        let value: buffa_types::google::protobuf::Value = serde_json::from_str("0.5").unwrap();
        assert_eq!(serde_json::to_string(&value).unwrap(), "0.5");
    }
}
