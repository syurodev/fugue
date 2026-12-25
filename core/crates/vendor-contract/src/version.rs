//! The version a vendor CLI prints. It is shown and logged; no version decides whether it may run.

/// The numeric part of a vendor CLI version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

/// Go's `int` is 64-bit: a larger number is no version.
fn number(digits: &str) -> Option<u64> {
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<i64>().ok().and_then(|n| u64::try_from(n).ok())
}

fn numbers(token: &str) -> Option<Version> {
    let (core, suffix) = token.split_once('-').map_or((token, None), |(core, rest)| (core, Some(rest)));
    if suffix.is_some_and(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))) {
        return None;
    }
    let mut parts = core.split('.');
    let version = Version { major: number(parts.next()?)?, minor: number(parts.next()?)?, patch: number(parts.next()?)? };
    parts.next().is_none().then_some(version)
}

/// Reads `2.1.319 (Claude Code)`, `codex-cli 0.167.0` or a bare `2.1.319-beta.1`.
pub fn parse_version(text: &str) -> Option<Version> {
    let mut fields = text.split_whitespace();
    let first = fields.next()?;
    numbers(first).or_else(|| if first.ends_with("-cli") { numbers(fields.next()?) } else { None })
}

/// `major.minor.patch`, or empty when the output has no recognizable version.
pub fn format_version(output: &str) -> String {
    parse_version(output).map_or_else(String::new, |v| format!("{}.{}.{}", v.major, v.minor, v.patch))
}
