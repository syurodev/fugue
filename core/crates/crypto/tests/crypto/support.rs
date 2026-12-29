//! The vector file, the random stream of the vectors and small decoders.

use std::sync::Mutex;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use fugue_crypto::KdfParams;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::{Random, RandomError};
use serde::Deserialize;

#[derive(Deserialize)]
pub(crate) struct Parity {
    pub(crate) original_keyring: String,
    pub(crate) stream: String,
    pub(crate) seal: Vec<SealVector>,
    pub(crate) keyring: KeyringVector,
    pub(crate) derive: Vec<DeriveVector>,
    pub(crate) envelope: Vec<DecodeVector>,
    pub(crate) keyrings: Vec<DecodeVector>,
}

#[derive(Deserialize)]
pub(crate) struct SealVector {
    pub(crate) name: String,
    pub(crate) record_type: String,
    pub(crate) record_id: String,
    pub(crate) key_id: String,
    pub(crate) plaintext_byte: u8,
    pub(crate) plaintext_len: usize,
    pub(crate) json_len: usize,
    pub(crate) json_tail: String,
}

#[derive(Deserialize)]
pub(crate) struct KeyringVector {
    pub(crate) phrase: String,
    pub(crate) json: String,
    pub(crate) recovery_key: String,
    pub(crate) data_key: String,
    pub(crate) next_phrase: String,
    pub(crate) changed_json: String,
}

#[derive(Deserialize)]
pub(crate) struct DeriveVector {
    pub(crate) input: String,
    pub(crate) params: DeriveParams,
    pub(crate) key: String,
}

#[derive(Deserialize)]
pub(crate) struct DeriveParams {
    algorithm: String,
    memory: u32,
    iterations: u32,
    parallelism: u8,
    key_length: u32,
    salt: String,
}

impl From<DeriveParams> for KdfParams {
    fn from(p: DeriveParams) -> Self {
        let DeriveParams { algorithm, memory, iterations, parallelism, key_length, salt } = p;
        Self { algorithm, memory, iterations, parallelism, key_length, salt: base64(&salt) }
    }
}

#[derive(Deserialize)]
pub(crate) struct DecodeVector {
    pub(crate) name: String,
    pub(crate) input: String,
    pub(crate) key_id: Option<String>,
    pub(crate) result: String,
}

pub(crate) fn parity() -> Parity {
    serde_json::from_str(include_str!("../../testdata/parity.json")).unwrap()
}

pub(crate) fn base64(text: &str) -> Vec<u8> {
    STANDARD.decode(text).unwrap()
}

pub(crate) fn hex(text: &str) -> Vec<u8> {
    assert_eq!(text.len() % 2, 0);
    (0..text.len()).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap()).collect()
}

/// The key `0x00..0x1f` the vectors were made with.
pub(crate) fn test_key() -> Vec<u8> {
    (0..32).collect()
}

pub(crate) fn code<T>(result: Result<T, Error>) -> Code {
    match result {
        Ok(_) => panic!("accepted"),
        Err(err) => err.code(),
    }
}

/// The random stream the vectors were made with, or its first `limit` bytes.
pub(crate) struct Stream {
    left: Mutex<Vec<u8>>,
}

impl Stream {
    pub(crate) fn new() -> Self {
        Self::limited(usize::MAX)
    }

    pub(crate) fn limited(limit: usize) -> Self {
        let mut bytes = hex(&parity().stream);
        bytes.truncate(limit);
        Self { left: Mutex::new(bytes) }
    }
}

impl Random for Stream {
    fn fill(&self, buf: &mut [u8]) -> Result<(), RandomError> {
        let mut left = self.left.lock().unwrap();
        if left.len() < buf.len() {
            return Err(RandomError("the stream ended".into()));
        }
        let taken: Vec<u8> = left.drain(..buf.len()).collect();
        buf.copy_from_slice(&taken);
        Ok(())
    }
}
