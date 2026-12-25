//! The token shapes. `(?-u:\b)` is Go's `\b`, which knows ASCII words only.

use std::sync::LazyLock;

use regex::Regex;

use crate::detector::{Finding, Kind};

struct Pattern {
    kind: Kind,
    /// Cheap text of which a match holds at least one.
    needles: &'static [&'static str],
    re: Option<Regex>,
}

fn pattern(kind: Kind, needles: &'static [&'static str], re: &str) -> Pattern {
    Pattern { kind, needles, re: Regex::new(re).ok() }
}

/// In the order that settles equal spans: Anthropic before the general `sk-`.
static PATTERNS: LazyLock<[Pattern; 9]> = LazyLock::new(|| {
    [
        // AWS access ids have exactly sixteen uppercase alphanumeric suffix bytes.
        pattern(Kind::AwsAccessKey, &["AKIA", "ASIA"], r"(?-u:\b)(?:AKIA|ASIA)[A-Z0-9]{16}(?-u:\b)"),
        // GitHub classic suffixes are 36 bytes; fine-grained tokens need at least 22.
        pattern(
            Kind::GitHubToken,
            &["ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_"],
            r"(?-u:\b)(?:gh[pousr]_[A-Za-z0-9]{36}|github_pat_[A-Za-z0-9_]{22,})(?-u:\b)",
        ),
        pattern(Kind::SlackToken, &["xox"], r"(?-u:\b)xox[abprs]-[A-Za-z0-9-]{10,}"),
        pattern(Kind::Anthropic, &["sk-ant-"], r"(?-u:\b)sk-ant-[A-Za-z0-9_-]{20,}"),
        pattern(Kind::OpenAiToken, &["sk-"], r"(?-u:\b)sk-[A-Za-z0-9_-]{20,}"),
        // Google keys have exactly 35 bytes after AIza.
        pattern(Kind::GoogleApiKey, &["AIza"], r"(?-u:\b)AIza[A-Za-z0-9_-]{35}"),
        pattern(Kind::StripeToken, &["k_live_"], r"(?-u:\b)[rs]k_live_[A-Za-z0-9]{16,}"),
        pattern(Kind::Jwt, &["eyJ"], r"(?-u:\b)eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+"),
        pattern(
            Kind::PrivateKey,
            &["-----BEGIN "],
            r"(?m)^-----BEGIN ((?:[A-Z0-9]+ )*PRIVATE KEY)-----\r?\n((?:(?:[A-Za-z][A-Za-z0-9-]*: [^\r\n]*\r?\n)+\r?\n)?[A-Za-z0-9+/=]+(?:\r?\n[A-Za-z0-9+/=]+)*)\r?\n-----END ((?:[A-Z0-9]+ )*PRIVATE KEY)-----\r?$",
        ),
    ]
});

pub(crate) fn find(text: &str, push: &mut impl FnMut(Finding)) {
    for p in PATTERNS.iter() {
        if !p.needles.iter().any(|needle| text.contains(needle)) {
            continue;
        }
        // A pattern that did not compile masks the whole text: it never lets a secret pass.
        let Some(re) = &p.re else {
            push(Finding { start: 0, end: text.len(), kind: p.kind });
            continue;
        };
        if p.kind == Kind::PrivateKey {
            // Only the body is masked, and only between matching labels.
            for c in re.captures_iter(text) {
                if let (Some(begin), Some(body), Some(end)) = (c.get(1), c.get(2), c.get(3)) {
                    if begin.as_str() == end.as_str() {
                        push(Finding { start: body.start(), end: body.end(), kind: p.kind });
                    }
                }
            }
            continue;
        }
        for m in re.find_iter(text) {
            if !excluded(p.kind, text, m.start(), m.end()) {
                push(Finding { start: m.start(), end: m.end(), kind: p.kind });
            }
        }
    }
}

/// Google keys may end in `-`, so a word boundary would refuse valid ones: the next byte is
/// checked instead, which also keeps a longer body from being masked in part.
fn excluded(kind: Kind, text: &str, start: usize, end: usize) -> bool {
    match kind {
        Kind::OpenAiToken => text[start..end].starts_with("sk-ant-"),
        Kind::GoogleApiKey => text.as_bytes().get(end).is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
        _ => false,
    }
}
