//! How a bare link reads as a short badge.

use std::fmt;

use crate::go_url::{self, Parsed};
use crate::public::{is_invisible_rune, numeric_label};

/// The kinds of badge.
#[cfg_attr(test, derive(serde::Serialize))]
#[cfg_attr(test, serde(rename_all = "kebab-case"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadgeKind {
    /// A GitHub pull request.
    PullRequest,
    /// A GitHub issue.
    Issue,
    /// A GitHub commit.
    Commit,
    /// A GitHub repository.
    Repository,
    /// A Linear issue.
    Linear,
    /// A Jira issue.
    Jira,
    /// Any other page.
    Link,
}

impl BadgeKind {
    /// The wire value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PullRequest => "pull-request",
            Self::Issue => "issue",
            Self::Commit => "commit",
            Self::Repository => "repository",
            Self::Linear => "linear",
            Self::Jira => "jira",
            Self::Link => "link",
        }
    }
}

/// The kind and the short label of a link.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, PartialEq, Eq)]
pub struct Badge {
    /// What the link points at.
    pub kind: BadgeKind,
    /// The text of the badge.
    pub label: String,
}

impl fmt::Debug for Badge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Badge").field("kind", &self.kind).finish_non_exhaustive()
    }
}

const SEGMENT_LIMIT: usize = 24;

fn badge(kind: BadgeKind, label: impl Into<String>) -> Badge {
    Badge { kind, label: label.into() }
}

/// The badge of an http(s) address; `None` when the address is not one, does not parse or carries
/// credentials. It only reads the address: whether it may be opened is `classify_link`'s call.
pub fn classify_badge(href: &str) -> Option<Badge> {
    let (parsed, segments) = split_href(href.trim())?;
    let name = readable_host(parsed.hostname())?;
    // A port or a lookalike host never earns a service badge.
    if parsed.port().is_empty() {
        if let Some(found) = service_badge(&name, &segments) {
            return Some(found);
        }
    }
    Some(generic_badge(&String::from_utf8_lossy(&parsed.host).to_ascii_lowercase(), &segments))
}

/// Parses the authority of an http(s) address and splits its path into segments. Only the authority
/// goes through the URL parser: a stray `%` in the path is still a link to show.
fn split_href(href: &str) -> Option<(Parsed, Vec<&str>)> {
    let (scheme, rest) = href.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "https" && scheme != "http" {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = rest.get(..end)?;
    let path = rest.get(end..)?;
    let path = path.split(['?', '#']).next().unwrap_or("");
    let parsed = go_url::parse(&format!("{scheme}://{authority}"))?;
    if parsed.user || parsed.hostname().is_empty() {
        return None;
    }
    let segments = path.split('/').map(str::trim).filter(|s| !s.is_empty()).collect();
    Some((parsed, segments))
}

/// A host a badge may show as text, lower-cased: ASCII (a Unicode host can pass for another site)
/// and not an address in any form.
fn readable_host(host: &[u8]) -> Option<String> {
    if host.is_empty() || !host.is_ascii() {
        return None;
    }
    let host = String::from_utf8_lossy(host).to_ascii_lowercase();
    if go_url::parse_ip(&host).is_some() || numeric_label(host.rsplit('.').next().unwrap_or("")) {
        return None;
    }
    Some(host)
}

fn service_badge(host: &str, segments: &[&str]) -> Option<Badge> {
    let segment = |i: usize| segments.get(i).copied().unwrap_or("");
    if host == "github.com" || host == "www.github.com" {
        return github_badge(segments);
    }
    if host == "linear.app" {
        let key = segment(2);
        return (segment(1) == "issue" && is_ticket_key(key)).then(|| badge(BadgeKind::Linear, key.to_ascii_uppercase()));
    }
    let key = segment(1);
    (is_atlassian_site(host) && segment(0) == "browse" && is_ticket_key(key)).then(|| badge(BadgeKind::Jira, key.to_ascii_uppercase()))
}

fn github_badge(segments: &[&str]) -> Option<Badge> {
    let [owner, repo, rest @ ..] = segments else { return None };
    if !is_github_name(owner) || !is_github_name(repo) {
        return None;
    }
    let slug = format!("{owner}/{repo}");
    let Some(section) = rest.first() else { return Some(badge(BadgeKind::Repository, slug)) };
    let id = rest.get(1).copied().unwrap_or("");
    let exact = rest.len() == 2;
    match *section {
        "pull" if only_digits(id) => Some(badge(BadgeKind::PullRequest, format!("{slug}#{id}"))),
        "issues" if exact && only_digits(id) => Some(badge(BadgeKind::Issue, format!("{slug}#{id}"))),
        "commit" if exact && is_commit_sha(id) => Some(badge(BadgeKind::Commit, format!("{slug}@{}", id.get(..7)?.to_ascii_lowercase()))),
        _ => None,
    }
}

/// The label of a page with no badge of its own: the host, and the last path segment when there is one.
fn generic_badge(host: &str, segments: &[&str]) -> Badge {
    let host = host.strip_prefix("www.").unwrap_or(host);
    let Some(last) = segments.last() else { return badge(BadgeKind::Link, host) };
    let tail = clip(&decode_segment(last));
    let between = if segments.len() == 1 { "/" } else { "/…/" };
    badge(BadgeKind::Link, format!("{host}{between}{tail}"))
}

/// The decoded segment, or the segment as written when it does not decode to plain text. No
/// invisible or control character reaches a label.
fn decode_segment(segment: &str) -> String {
    let hidden = |c: char| c.is_control() || is_invisible_rune(c);
    let decoded = go_url::path_unescape(segment).and_then(|bytes| String::from_utf8(bytes).ok());
    let shown = match decoded {
        Some(decoded) if !decoded.chars().any(hidden) => decoded,
        _ => segment.to_string(),
    };
    shown.chars().filter(|&c| !hidden(c)).collect()
}

fn clip(text: &str) -> String {
    if text.chars().count() <= SEGMENT_LIMIT {
        return text.to_string();
    }
    let mut out: String = text.chars().take(SEGMENT_LIMIT - 1).collect();
    out.push('…');
    out
}

fn only_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

fn is_github_name(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}

fn is_commit_sha(text: &str) -> bool {
    (7..=40).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// A letter, letters or digits, a dash and digits: `FUG-123`.
fn is_ticket_key(text: &str) -> bool {
    text.split_once('-').is_some_and(|(head, tail)| {
        only_digits(tail) && head.bytes().next().is_some_and(|b| b.is_ascii_alphabetic()) && head.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

/// `<site>.atlassian.net` with a lower-case alphanumeric site that may hold dashes.
fn is_atlassian_site(host: &str) -> bool {
    host.strip_suffix(".atlassian.net").is_some_and(|site| {
        !site.is_empty() && !site.starts_with('-') && site.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    })
}
