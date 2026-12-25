//! The envelope of an app document: within the size limit, a JSON object, with an integer
//! `schema_version` of at least 1. Nothing else is read. The port of
//! `internal/appstate/document.go`, the way Go's decoder reads it included.

use std::borrow::Cow;
use std::fmt;

use fugue_platform::errcode::{Code, Error};
use serde::de::{Deserialize, Deserializer, IgnoredAny, MapAccess, Visitor};
use serde_json::value::RawValue;

pub(super) const LAYOUT_MAX_BYTES: usize = 64 * 1024;
pub(super) const PREFERENCES_MAX_BYTES: usize = 16 * 1024;

fn invalid() -> Error {
    Error::new(Code::AppStateInvalidDocument, "the document is not valid JSON with an integer schema_version >= 1")
}

pub(super) fn validate(raw: &[u8], limit: usize, too_large: &'static str) -> Result<(), Error> {
    if raw.len() > limit {
        return Err(Error::new(Code::AppStateTooLarge, too_large));
    }
    let envelope: Envelope<'_> = serde_json::from_slice(raw).map_err(|_| invalid())?;
    // A number only: Go refuses a quoted one, and reads no fraction or exponent.
    let version = envelope.0.map(RawValue::get);
    let integer = version.and_then(|text| text.parse::<i64>().ok());
    match integer {
        Some(n) if n >= 1 => Ok(()),
        _ => Err(invalid()),
    }
}

struct Envelope<'a>(Option<&'a RawValue>);

/// A key as bytes, so one with a lone surrogate reads, as it does in Go.
struct Key<'a>(Cow<'a, [u8]>);

impl Key<'_> {
    /// Go matches a field name without regard to case, `ſ` as `s` included.
    fn is_schema_version(&self) -> bool {
        String::from_utf8_lossy(&self.0).replace('\u{17f}', "s").eq_ignore_ascii_case("schema_version")
    }
}

impl<'de> Deserialize<'de> for Key<'de> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Bytes;
        impl<'de> Visitor<'de> for Bytes {
            type Value = Key<'de>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a key")
            }

            fn visit_borrowed_bytes<E>(self, value: &'de [u8]) -> Result<Self::Value, E> {
                Ok(Key(Cow::Borrowed(value)))
            }

            fn visit_bytes<E>(self, value: &[u8]) -> Result<Self::Value, E> {
                Ok(Key(Cow::Owned(value.to_vec())))
            }
        }
        deserializer.deserialize_bytes(Bytes)
    }
}

impl<'de> Deserialize<'de> for Envelope<'de> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Object;
        impl<'de> Visitor<'de> for Object {
            type Value = Envelope<'de>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object")
            }

            /// Go reads `null` as an object with no field.
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(Envelope(None))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut version = None;
                while let Some(key) = map.next_key::<Key<'de>>()? {
                    if key.is_schema_version() {
                        version = Some(map.next_value::<&'de RawValue>()?);
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(Envelope(version))
            }
        }
        deserializer.deserialize_any(Object)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(raw: &str) -> Result<(), Code> {
        validate(raw.as_bytes(), LAYOUT_MAX_BYTES, "too large").map_err(|err| err.code())
    }

    #[test]
    fn the_envelope_is_read_as_go_reads_it() {
        let deep = format!(r#"{{"schema_version":1,"slots":{}{}}}"#, "[".repeat(2000), "]".repeat(2000));
        for good in [
            r#"{"schema_version":1}"#,
            r#"{"Schema_Version":2,"n":1e999}"#,
            r#"{"schema_version":"x","schema_version":3}"#,
            r#"{"\ud800":1,"schema_version":1}"#,
            "{\"\u{17f}chema_version\":1}",
            &deep,
        ] {
            assert_eq!(check(good), Ok(()), "{good}");
        }
        for bad in [
            "",
            "null",
            "[]",
            "1",
            "{}",
            r#"{"schema_version":0}"#,
            r#"{"schema_version":-1}"#,
            r#"{"schema_version":1.0}"#,
            r#"{"schema_version":1e2}"#,
            r#"{"schema_version":"1"}"#,
            r#"{"schema_version":true}"#,
            r#"{"schema_version":null}"#,
            r#"{"schema_version":99999999999999999999}"#,
            r#"{"schema_version":1} x"#,
            r#"{"schema_version":1,}"#,
            r#"{"schema_version":3,"schema_version":"x"}"#,
        ] {
            assert_eq!(check(bad), Err(Code::AppStateInvalidDocument), "{bad}");
        }
    }

    #[test]
    fn the_size_is_checked_first() {
        let raw = vec![b'x'; 11];
        assert_eq!(validate(&raw, 10, "too large").unwrap_err().code(), Code::AppStateTooLarge);
    }
}
