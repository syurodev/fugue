//! The stored JSON: written byte for byte as Go's `encoding/json` writes it, and read strictly.
//!
//! Reading is narrower than Go's: a value must be an object holding every field exactly once under
//! its exact name, and nothing else. Go also takes unknown, repeated, missing or differently cased
//! fields; none of its writers produces them.

use std::fmt;
use std::io;
use std::marker::PhantomData;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use fugue_platform::errcode::{Code, Error};
use serde::de::{self, Deserializer, MapAccess, Visitor};
use serde::ser::{Serialize, Serializer};

/// Writes `value` with the escapes Go adds on top of JSON's: `<`, `>`, `&`, U+2028 and U+2029.
pub(crate) fn encode(value: &impl Serialize) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    let mut serializer = serde_json::Serializer::with_formatter(&mut out, GoFormatter);
    value.serialize(&mut serializer).map_err(|_| Error::new(Code::Internal, "encode JSON failed"))?;
    Ok(out)
}

/// Reads one value of at most `max` bytes, with nothing after it. The parser's own error is
/// dropped: it quotes the input.
pub(crate) fn decode<T: Object>(input: &[u8], max: usize, invalid: &'static str) -> Result<T, Error> {
    if input.len() > max {
        return Err(Error::new(Code::InvalidArgument, invalid));
    }
    serde_json::from_slice::<Strict<T>>(input).map(|strict| strict.0).map_err(|_| Error::new(Code::InvalidArgument, invalid))
}

struct GoFormatter;

impl serde_json::ser::Formatter for GoFormatter {
    fn write_string_fragment<W: ?Sized + io::Write>(&mut self, writer: &mut W, fragment: &str) -> io::Result<()> {
        let mut written = 0;
        for (at, found) in fragment.match_indices(['<', '>', '&', '\u{2028}', '\u{2029}']) {
            writer.write_all(&fragment.as_bytes()[written..at])?;
            for character in found.chars() {
                write!(writer, "\\u{:04x}", u32::from(character))?;
            }
            written = at + found.len();
        }
        writer.write_all(&fragment.as_bytes()[written..])
    }
}

/// Bytes, stored as padded standard base64 like a Go `[]byte`.
pub(crate) fn serialize_base64<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&STANDARD.encode(bytes))
}

pub(crate) struct Base64Bytes(pub(crate) Vec<u8>);

impl<'de> serde::Deserialize<'de> for Base64Bytes {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        STANDARD.decode(text).map(Self).map_err(|_| de::Error::custom("invalid base64"))
    }
}

/// A struct read from a JSON object only. The derived reader of serde also takes an array of the
/// field values, which Go refuses.
pub(crate) trait Object: Sized {
    /// The fields collected so far.
    type Fields: Default;

    /// Reads the value of the field `name`. Unknown and repeated names are errors.
    fn field<'de, A: MapAccess<'de>>(fields: &mut Self::Fields, name: &str, map: &mut A) -> Result<(), A::Error>;

    /// The value, when every field was present.
    fn finish(fields: Self::Fields) -> Option<Self>;
}

/// Reads the next value into `slot`, which must still be empty.
pub(crate) fn set<'de, A: MapAccess<'de>, T: serde::Deserialize<'de>>(slot: &mut Option<T>, map: &mut A) -> Result<(), A::Error> {
    if slot.is_some() {
        return Err(de::Error::custom("repeated field"));
    }
    *slot = Some(map.next_value()?);
    Ok(())
}

/// The one way serde reads an [`Object`]. The public types have no serde implementation of their
/// own, so no caller can read or write one around the checks here.
pub(crate) struct Strict<T>(pub(crate) T);

impl<'de, T: Object> serde::Deserialize<'de> for Strict<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(ObjectVisitor(PhantomData)).map(Self)
    }
}

struct ObjectVisitor<T>(PhantomData<T>);

impl<'de, T: Object> Visitor<'de> for ObjectVisitor<T> {
    type Value = T;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<T, A::Error> {
        let mut fields = T::Fields::default();
        while let Some(name) = map.next_key::<String>()? {
            T::field(&mut fields, &name, &mut map)?;
        }
        T::finish(fields).ok_or_else(|| de::Error::custom("missing field"))
    }
}
