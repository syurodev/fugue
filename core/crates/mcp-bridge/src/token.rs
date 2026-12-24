//! The per-session secret the host minted for the vendor process.

use std::ffi::OsString;

use fugue_platform::redact::Secret;

/// Printed as a mask by every formatter and wiped on drop; `reveal` is used only to attach.
#[derive(Debug)]
pub struct SessionToken(Secret);

impl SessionToken {
    /// An empty value, one that is not UTF-8 and an unexpanded `${NAME}` placeholder all count as missing.
    pub fn from_env(value: Option<OsString>) -> Option<Self> {
        let value = Secret::new(value?.into_string().ok()?);
        (!value.is_empty() && !value.reveal().starts_with("${")).then_some(Self(value))
    }

    pub fn reveal(&self) -> &str {
        self.0.reveal()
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
