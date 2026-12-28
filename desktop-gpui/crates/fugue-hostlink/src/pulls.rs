//! The pull requests of a session (FUG-685): the plain values the sidebar draws, their mapping from
//! `SessionPullService.ListSessionPulls`, and the address of one.

use super::pb::pulls::{ListSessionPullsRequest, ListSessionPullsResponse};
use super::pb::vendors::SessionPullState;

/// The state of a pull request, or the one a row sums its pull requests up with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PullState {
    /// The host has not read it yet, or says a value this client does not know.
    #[default]
    Unknown,
    Open,
    Draft,
    Merged,
    Closed,
}

impl From<SessionPullState> for PullState {
    fn from(state: SessionPullState) -> Self {
        match state {
            SessionPullState::Open => Self::Open,
            SessionPullState::Draft => Self::Draft,
            SessionPullState::Merged => Self::Merged,
            SessionPullState::Closed => Self::Closed,
            SessionPullState::Unspecified => Self::Unknown,
        }
    }
}

/// One pull request on github.com.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PullRequest {
    /// "owner/name".
    pub repo: String,
    pub number: u32,
    /// Empty while the host has not read it.
    pub title: String,
    pub state: PullState,
    pub additions: u32,
    pub deletions: u32,
}

impl PullRequest {
    /// The address, built from the repository and the number. `None` unless the two have the form GitHub allows, so that
    /// nothing else can end up in a link.
    pub fn url(&self) -> Option<String> {
        let (owner, name) = self.repo.split_once('/')?;
        let owner_ok = !owner.is_empty() && owner.len() <= 39 && owner.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        let name_ok = !matches!(name, "" | "." | "..")
            && name.len() <= 100
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
        (owner_ok && name_ok && self.number > 0).then(|| format!("https://github.com/{}/pull/{}", self.repo, self.number))
    }
}

/// What the host holds about one session's pull requests.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionPulls {
    /// The last linked first.
    pub pulls: Vec<PullRequest>,
    /// What the user can do when `gh` cannot be used; empty when it can.
    pub reader_hint: String,
    pub vault_locked: bool,
    /// The requests the host leaves out, since their repository name holds a protected value.
    pub hidden: u32,
}

impl From<ListSessionPullsResponse> for SessionPulls {
    fn from(r: ListSessionPullsResponse) -> Self {
        let pulls = r.pulls.into_iter().map(|p| PullRequest {
            state: p.state().into(),
            repo: p.repo,
            number: p.number,
            title: p.title,
            additions: p.additions,
            deletions: p.deletions,
        });
        Self { pulls: pulls.collect(), reader_hint: r.reader_hint, vault_locked: r.vault_locked, hidden: r.hidden }
    }
}

pub(crate) fn request(session_id: String, refresh: bool) -> ListSessionPullsRequest {
    ListSessionPullsRequest { session_id, refresh }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_built_only_from_a_repository_and_a_number_of_githubs_form() {
        let url = |repo: &str, number| PullRequest { repo: repo.into(), number, ..Default::default() }.url();
        assert_eq!(url("o-1/r_.x", 7).as_deref(), Some("https://github.com/o-1/r_.x/pull/7"));
        for repo in ["", "o", "/r", "o/", "o/..", "o/r/x", "o/r?x=1", "o/r#f", "o@evil.com/r", "o.evil/r", "o/r s"] {
            assert_eq!(url(repo, 7), None, "{repo}");
        }
        assert_eq!(url("o/r", 0), None);
    }
}
