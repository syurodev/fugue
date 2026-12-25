//! The detector: known values first, then token shapes, then assignments.

use std::fmt;

use fugue_platform::redact::Secret;

use crate::assignments;
use crate::known::Automaton;
use crate::patterns;
use crate::selection::{select, Candidate};

/// The shortest known value, in characters, a detector keeps.
const MIN_KNOWN_CHARS: usize = 8;

/// What was recognised. Declared in the order of the wire names, which decides between two equal
/// known values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[allow(missing_docs)]
pub enum Kind {
    Anthropic,
    Assigned,
    AwsAccessKey,
    Credential,
    Env,
    GitHubToken,
    GoogleApiKey,
    Jwt,
    OpenAiToken,
    PrivateKey,
    SlackToken,
    StripeToken,
    Vault,
}

impl Kind {
    /// The stable marker name, which holds no secret material.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic-token",
            Self::Assigned => "assigned",
            Self::AwsAccessKey => "aws-access-key",
            Self::Credential => "credential",
            Self::Env => "env",
            Self::GitHubToken => "github-token",
            Self::GoogleApiKey => "google-api-key",
            Self::Jwt => "jwt",
            Self::OpenAiToken => "openai-token",
            Self::PrivateKey => "private-key",
            Self::SlackToken => "slack-token",
            Self::StripeToken => "stripe-token",
            Self::Vault => "vault",
        }
    }
}

/// A half-open byte span of one text, on character boundaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct Finding {
    pub start: usize,
    pub end: usize,
    pub kind: Kind,
}

/// A value to protect. A value of kind [`Kind::Env`] counts only when `key` names a secret.
#[derive(Clone)]
#[allow(missing_docs)]
pub struct KnownValue {
    pub value: Secret<Vec<u8>>,
    pub kind: Kind,
    pub key: String,
}

impl KnownValue {
    fn usable(&self) -> bool {
        // As Go counts runes: each byte that is not UTF-8 is one.
        let chars: usize = self.value.reveal().utf8_chunks().map(|c| c.valid().chars().count() + c.invalid().len()).sum();
        chars >= MIN_KNOWN_CHARS
            && match self.kind {
                Kind::Env => assignments::sensitive_name(&self.key),
                Kind::Credential | Kind::Vault => true,
                _ => false,
            }
    }
}

/// Immutable once built and safe to share. The default one finds patterns and assignments only.
#[derive(Default)]
pub struct Detector {
    known: Automaton,
}

impl Detector {
    /// A detector over the values it may protect: at least eight characters, of kind `env`,
    /// `credential` or `vault`.
    pub fn new(values: &[KnownValue]) -> Self {
        let values = values.iter().filter(|v| v.usable()).map(|v| (v.value.reveal().as_slice(), v.kind));
        Self { known: Automaton::new(values.collect()) }
    }

    /// Ordered spans that do not overlap. Known values win over patterns, which win over
    /// assignments; overlapping matches are joined under the highest of them.
    pub fn find(&self, text: &str) -> Vec<Finding> {
        find_all(&[self], text)
    }

    /// `text` with every finding masked.
    pub fn redact(&self, text: &str) -> String {
        mask(text, &self.find(text))
    }
}

/// As [`Detector::find`] over the known values of every detector at once. Masking with one and
/// then another would leave the part of a value that overlaps a value of the first.
pub fn find_all(detectors: &[&Detector], text: &str) -> Vec<Finding> {
    let mut candidates = Vec::new();
    for detector in detectors {
        detector.known.find(text, &mut |finding| candidates.push(Candidate { finding, priority: 3 }));
    }
    patterns::find(text, &mut |finding| candidates.push(Candidate { finding, priority: 2 }));
    assignments::find(text, &mut |finding| candidates.push(Candidate { finding, priority: 1 }));
    select(candidates)
}

impl fmt::Debug for Detector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Detector")
    }
}

/// Replaces valid, ordered spans with fixed markers. A span that is out of order, empty, past the
/// end or inside a character is ignored: pass the findings of this exact text.
pub fn mask(text: &str, findings: &[Finding]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut end = 0;
    for f in findings {
        if f.start < end || f.end <= f.start || !text.is_char_boundary(f.start) || !text.is_char_boundary(f.end) {
            continue;
        }
        out.push_str(&text[end..f.start]);
        out.push_str("[secret:");
        out.push_str(f.kind.as_str());
        out.push(']');
        end = f.end;
    }
    out.push_str(&text[end..]);
    out
}
