//! The per-session secret the host minted for the vendor process.

use std::ffi::OsString;
use std::fmt;

/// Printed as a mask by every formatter; `reveal` is used only to attach.
pub struct SessionToken(String);

impl SessionToken {
    /// An empty value, one that is not UTF-8 and an unexpanded `${NAME}` placeholder all count as missing.
    pub fn from_env(value: Option<OsString>) -> Option<Self> {
        let value = value?.into_string().ok()?;
        (!value.is_empty() && !value.starts_with("${")).then_some(Self(value))
    }

    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SessionToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SessionToken([REDACTED])")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_and_unexpanded_placeholders_are_missing() {
        assert!(SessionToken::from_env(None).is_none());
        assert!(SessionToken::from_env(Some("".into())).is_none());
        assert!(SessionToken::from_env(Some("${FUGUE_SESSION_TOKEN}".into())).is_none());
        let token = SessionToken::from_env(Some("s3cret-value".into())).unwrap();
        assert_eq!(token.reveal(), "s3cret-value");
        assert!(!format!("{token:?}").contains("s3cret"));
    }
}
