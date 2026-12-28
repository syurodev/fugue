//! A pull request as `gh` lists it. Every text in it was written by whoever opened the request,
//! so each field is bounded and checked as it is read: the port of `pr_types.go` and of the
//! parser of `pr_reader.go`.
//!
//! Callers: `gh`, `refresh`, `matching` and `wire`.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fugue_urlpolicy::classify_link;
use jiff::Timestamp;
use serde::Deserialize;

/// The most pull requests one answer of `gh` gives: what `--limit` asks for.
pub(super) const MAX_LISTED: usize = 100;
const MAX_TITLE_BYTES: usize = 1024;
const MAX_WORD_BYTES: usize = 32;
const MAX_URL_BYTES: usize = 2048;
/// `maxGitBranchBytes` of the Go host.
const MAX_BRANCH_BYTES: usize = 255;

/// Whether `gh` can be used.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Reader {
    #[default]
    Ok,
    GhMissing,
    GhLoggedOut,
}

impl Reader {
    /// What the user can do about it.
    pub(super) const fn hint(self) -> &'static str {
        match self {
            Self::Ok => "",
            Self::GhMissing => "Install GitHub CLI (gh) and run 'gh auth login' to see pull requests and CI status.",
            Self::GhLoggedOut => "Run 'gh auth login' to connect GitHub pull requests and CI status.",
        }
    }
}

/// What the checks of a pull request came to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Ci {
    #[default]
    None,
    Success,
    Pending,
    Failure,
}

/// One pull request. It has no `Debug`: its texts are not for a log.
#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct PullRequest {
    /// `<owner>/<repo>`, read from the address.
    pub(super) repo: String,
    pub(super) number: i32,
    pub(super) url: String,
    pub(super) title: String,
    pub(super) state: String,
    pub(super) draft: bool,
    /// Empty when the name is not one git could have given.
    pub(super) head: String,
    pub(super) review: String,
    pub(super) ci: Ci,
    pub(super) updated_at: Option<SystemTime>,
}

impl PullRequest {
    /// What a link to it points at.
    pub(super) fn reference(&self) -> String {
        format!("{}#{}", self.repo, self.number)
    }

    /// Whether a client is shown the same: everything it is sent, not the head branch.
    pub(super) fn same_view(&self, other: &Self) -> bool {
        self.repo == other.repo
            && self.number == other.number
            && self.url == other.url
            && self.title == other.title
            && self.state == other.state
            && self.draft == other.draft
            && self.review == other.review
            && self.ci == other.ci
            && self.updated_at == other.updated_at
    }
}

/// Whether `branch` may be named to `gh`: `ValidateGitBranchRef`.
pub(super) fn valid_branch(branch: &str) -> bool {
    let unsafe_pattern = branch.starts_with('-')
        || branch.contains("..")
        || branch.contains("@{")
        || branch.contains("//")
        || branch.starts_with('/')
        || branch.ends_with('/')
        || branch.starts_with('.')
        || branch.ends_with('.')
        || branch.ends_with(".lock");
    !branch.is_empty()
        && branch.len() <= MAX_BRANCH_BYTES
        && !unsafe_pattern
        && !branch.bytes().any(|b| b <= 0x20 || b == 0x7f || b"~^:?*[\\".contains(&b))
}

/// The repository of `https://<host>/<owner>/<repo>/pull/<number>`, and nothing of any other
/// address: one with a user, a query, a fragment or a longer path names no request.
fn repository_of(url: &str, number: i32) -> Option<String> {
    if url.len() > MAX_URL_BYTES || !classify_link(url).openable {
        return None;
    }
    let mut parts = url.strip_prefix("https://")?.split('/');
    let (host, owner, repo) = (parts.next()?, parts.next()?, parts.next()?);
    let (pull, named) = (parts.next()?, parts.next()?);
    let host_ok = !host.is_empty() && host.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:".contains(&b));
    let name_ok = |name: &str| {
        !name.is_empty() && name != "." && name != ".." && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    let whole = parts.next().is_none() && pull == "pull" && named == number.to_string();
    (host_ok && name_ok(owner) && name_ok(repo) && whole).then(|| format!("{owner}/{repo}"))
}

/// A state word of GitHub: lower-case letters and `_`, or nothing.
fn word(raw: Option<String>) -> String {
    let word = raw.unwrap_or_default().trim().to_ascii_lowercase();
    let plain = word.len() <= MAX_WORD_BYTES && word.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
    if plain {
        word
    } else {
        String::new()
    }
}

fn bounded(mut text: String, limit: usize) -> String {
    let mut end = text.len().min(limit);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Listed {
    number: Option<i64>,
    title: Option<String>,
    url: Option<String>,
    state: Option<String>,
    is_draft: Option<bool>,
    head_ref_name: Option<String>,
    review_decision: Option<String>,
    status_check_rollup: Option<Vec<Check>>,
    updated_at: Option<String>,
}

#[derive(Deserialize)]
struct Check {
    #[serde(rename = "__typename")]
    type_name: Option<String>,
    status: Option<String>,
    conclusion: Option<String>,
    state: Option<String>,
}

fn upper(raw: Option<&String>) -> String {
    raw.map(|text| text.trim().to_ascii_uppercase()).unwrap_or_default()
}

fn outcome(check: &Check) -> Ci {
    let (state, conclusion, status) = (upper(check.state.as_ref()), upper(check.conclusion.as_ref()), upper(check.status.as_ref()));
    let context = check.type_name.as_deref() == Some("StatusContext") || (conclusion.is_empty() && status.is_empty() && !state.is_empty());
    if context {
        return match state.as_str() {
            "FAILURE" | "ERROR" => Ci::Failure,
            "SUCCESS" => Ci::Success,
            _ => Ci::Pending,
        };
    }
    match conclusion.as_str() {
        "FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" | "STARTUP_FAILURE" | "STALE" => Ci::Failure,
        "SUCCESS" | "NEUTRAL" | "SKIPPED" if matches!(status.as_str(), "" | "COMPLETED") => Ci::Success,
        _ => Ci::Pending,
    }
}

fn combined(checks: &[Check]) -> Ci {
    let all: Vec<Ci> = checks.iter().map(outcome).collect();
    [Ci::Failure, Ci::Pending, Ci::Success].into_iter().find(|worst| all.contains(worst)).unwrap_or_default()
}

/// An RFC 3339 time from 1970 on.
pub(super) fn time_of(text: &str) -> Option<SystemTime> {
    let at: Timestamp = text.trim().parse().ok()?;
    let since = Duration::new(u64::try_from(at.as_second()).ok()?, u32::try_from(at.subsec_nanosecond()).ok()?);
    UNIX_EPOCH.checked_add(since)
}

/// The pull requests of the JSON `gh pr list` printed; `None` when it is not that. One whose
/// address does not name it is left out.
pub(super) fn parse_list(stdout: &[u8]) -> Option<Vec<PullRequest>> {
    let listed: Vec<Listed> = serde_json::from_slice(stdout).ok()?;
    let read = listed.into_iter().take(MAX_LISTED).filter_map(|listed| {
        let number = i32::try_from(listed.number?).ok().filter(|number| *number > 0)?;
        let url = listed.url.unwrap_or_default().trim().to_owned();
        let repo = repository_of(&url, number)?;
        let updated_at = listed.updated_at.as_deref().and_then(time_of);
        Some(PullRequest {
            repo,
            number,
            url,
            title: bounded(listed.title.unwrap_or_default(), MAX_TITLE_BYTES),
            state: word(listed.state),
            draft: listed.is_draft.unwrap_or_default(),
            head: listed.head_ref_name.filter(|head| valid_branch(head)).unwrap_or_default(),
            review: word(listed.review_decision),
            ci: combined(listed.status_check_rollup.as_deref().unwrap_or_default()),
            updated_at,
        })
    });
    Some(read.collect())
}

#[cfg(test)]
mod tests;
