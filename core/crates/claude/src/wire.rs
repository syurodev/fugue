//! Reading of untrusted stream-json. A frame is read object by object with the typing rules of the
//! Go decoder: an absent or `null` field is the zero value, a field of another type spoils the
//! whole struct. Unknown fields are ignored; names match exactly.

use std::borrow::Cow;
use std::collections::HashMap;

use serde_json::value::RawValue;

/// The deepest JSON a frame may nest.
pub(crate) const MAX_DEPTH: usize = 128;

/// A field does not have the expected shape.
pub(crate) struct Bad;

pub(crate) type Read<T> = Result<T, Bad>;

/// Whether no array or object nests deeper than [`MAX_DEPTH`].
pub(crate) fn depth_ok(text: &str) -> bool {
    let (mut depth, mut string, mut escaped) = (0_usize, false, false);
    for b in text.bytes() {
        if string {
            string = escaped || b != b'"';
            escaped = !escaped && b == b'\\';
        } else {
            match b {
                b'"' => string = true,
                b'{' | b'[' => depth += 1,
                b'}' | b']' => depth = depth.saturating_sub(1),
                _ => {}
            }
            if depth > MAX_DEPTH {
                return false;
            }
        }
    }
    true
}

/// `text` (valid JSON) without the whitespace between tokens.
pub(crate) fn compact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut string, mut escaped) = (false, false);
    for c in text.chars() {
        if string {
            string = escaped || c != '"';
            escaped = !escaped && c == '\\';
        } else if matches!(c, ' ' | '\t' | '\n' | '\r') {
            continue;
        } else {
            string = c == '"';
        }
        out.push(c);
    }
    out
}

/// A string literal. A lone surrogate, which a JavaScript writer can emit for a cut emoji, reads as
/// the replacement character, as the Go decoder reads it.
pub(crate) fn string(raw: &RawValue) -> Read<String> {
    let text = raw.get();
    if !text.starts_with('"') {
        return Err(Bad);
    }
    serde_json::from_str(text).or_else(|_| serde_json::from_str(&repair_surrogates(text))).map_err(|_| Bad)
}

fn escape_at(text: &[u8], at: usize) -> Option<u16> {
    let hex = text.get(at..at + 6)?;
    if hex[0] != b'\\' || hex[1] != b'u' {
        return None;
    }
    std::str::from_utf8(&hex[2..]).ok().and_then(|h| u16::from_str_radix(h, 16).ok())
}

fn repair_surrogates(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = text.as_bytes().to_vec();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'\\' {
            at += 1;
            continue;
        }
        match escape_at(bytes, at) {
            Some(0xD800..=0xDBFF) if matches!(escape_at(bytes, at + 6), Some(0xDC00..=0xDFFF)) => at += 12,
            Some(0xD800..=0xDFFF) => {
                out[at..at + 6].copy_from_slice(b"\\ufffd");
                at += 6;
            }
            Some(_) => at += 6,
            None => at += 2,
        }
    }
    String::from_utf8(out).unwrap_or_default()
}

/// A JSON object by field name.
#[derive(Default)]
pub(crate) struct Obj<'a>(HashMap<Cow<'a, str>, &'a RawValue>);

impl<'a> Obj<'a> {
    /// An object, or `null` as the empty one.
    pub(crate) fn parse(text: &'a str) -> Read<Self> {
        serde_json::from_str::<Option<HashMap<Cow<'a, str>, &'a RawValue>>>(text).map(|m| Self(m.unwrap_or_default())).map_err(|_| Bad)
    }

    /// The names of its fields, in no order.
    pub(crate) fn keys(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(AsRef::as_ref)
    }

    /// The field as written, `null` included.
    pub(crate) fn raw(&self, key: &str) -> Option<&'a RawValue> {
        self.0.get(key).copied()
    }

    /// The field, unless absent or `null`.
    pub(crate) fn get(&self, key: &str) -> Option<&'a RawValue> {
        self.0.get(key).copied().filter(|raw| raw.get() != "null")
    }

    pub(crate) fn str(&self, key: &str) -> Read<String> {
        self.get(key).map_or_else(|| Ok(String::new()), string)
    }

    pub(crate) fn opt_int(&self, key: &str) -> Read<Option<i64>> {
        self.get(key).map(|raw| raw.get().parse().map_err(|_| Bad)).transpose()
    }

    pub(crate) fn int(&self, key: &str) -> Read<i64> {
        Ok(self.opt_int(key)?.unwrap_or(0))
    }

    pub(crate) fn float(&self, key: &str) -> Read<f64> {
        let Some(raw) = self.get(key) else { return Ok(0.0) };
        serde_json::from_str::<f64>(raw.get()).ok().filter(|v| v.is_finite()).ok_or(Bad)
    }

    pub(crate) fn opt_bool(&self, key: &str) -> Read<Option<bool>> {
        self.get(key).map(|raw| raw.get().parse().map_err(|_| Bad)).transpose()
    }

    pub(crate) fn bool(&self, key: &str) -> Read<bool> {
        Ok(self.opt_bool(key)?.unwrap_or(false))
    }

    pub(crate) fn obj(&self, key: &str) -> Read<Obj<'a>> {
        self.get(key).map_or_else(|| Ok(Obj::default()), |raw| Obj::parse(raw.get()))
    }

    pub(crate) fn list(&self, key: &str) -> Read<Option<Vec<&'a RawValue>>> {
        self.get(key).map(list).transpose()
    }

    /// An array of objects; absent reads as empty, a `null` element as the empty object.
    pub(crate) fn objects(&self, key: &str) -> Read<Vec<Obj<'a>>> {
        self.get(key).map_or_else(|| Ok(Vec::new()), |raw| objects(raw))
    }

    pub(crate) fn strings(&self, key: &str) -> Read<Option<Vec<String>>> {
        self.get(key).map(strings).transpose()
    }
}

pub(crate) fn list(raw: &RawValue) -> Read<Vec<&RawValue>> {
    serde_json::from_str::<Vec<&RawValue>>(raw.get()).map_err(|_| Bad)
}

pub(crate) fn objects(raw: &RawValue) -> Read<Vec<Obj<'_>>> {
    list(raw)?.into_iter().map(|item| Obj::parse(item.get())).collect()
}

pub(crate) fn strings(raw: &RawValue) -> Read<Vec<String>> {
    list(raw)?.into_iter().map(|item| if item.get() == "null" { Ok(String::new()) } else { string(item) }).collect()
}
