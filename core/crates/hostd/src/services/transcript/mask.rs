//! The redaction seam. Every text that leaves the host goes through a [`Masker`].

use std::borrow::Cow;

use fugue_transcript::Redactor;

/// A redactor whose values can change: what was redacted under an older generation is stale.
pub(crate) trait Masker: Redactor + Send + Sync {
    fn generation(&self) -> u64;

    /// The second mask over a string that the projection built from masked text, which may have
    /// decoded an escape (ADR 0010).
    fn again<'a>(&self, text: &'a str) -> Cow<'a, str> {
        self.redact(text)
    }
}

/// What the host runs with until the redactor over the secret store is wired in: it knows no
/// value, so it shows no text at all.
pub(crate) struct Withheld;

impl Redactor for Withheld {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if text.is_empty() {
            Cow::Borrowed(text)
        } else {
            Cow::Borrowed("[withheld]")
        }
    }
}

impl Masker for Withheld {
    fn generation(&self) -> u64 {
        0
    }

    /// Nothing is left to decode once every text is withheld whole, and the projection's own
    /// wording is not protected.
    fn again<'a>(&self, text: &'a str) -> Cow<'a, str> {
        Cow::Borrowed(text)
    }
}
