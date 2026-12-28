//! The queries for the pull requests of a session (FUG-685): one by its repository and number,
//! those of a branch, and the repository's default branch.
//!
//! Callers: `session_pulls`.

use std::ffi::OsString;
use std::path::Path;
use std::time::SystemTime;

use serde::Deserialize;
use tokio::time::Instant;

use super::super::created::address;
use super::super::pr::{time_of, valid_branch};
use super::{failure, Failed, Gh, StillWanted};

const MAX_TITLE_BYTES: usize = 1024;
/// The most requests of one branch that are read.
const HEADS: usize = 10;
/// The most bytes of a login: 39 of a user, and the `[bot]` of an app.
const MAX_LOGIN_BYTES: usize = 64;
const VIEW_FIELDS: &str = "--json=title,state,isDraft,additions,deletions,createdAt,author";
const HEAD_FIELDS: &str = "--json=url,title,state,isDraft,additions,deletions,isCrossRepository,createdAt,headRefName";

/// What `gh` says of one request. No `Debug`: the title is not for a log.
pub(in super::super) struct Seen {
    pub(in super::super) title: String,
    /// `open`, `draft`, `merged` or `closed`.
    pub(in super::super) state: &'static str,
    pub(in super::super) additions: i64,
    pub(in super::super) deletions: i64,
    pub(in super::super) created_at: Option<SystemTime>,
    /// The login of who opened it; empty when not said.
    pub(in super::super) author: String,
}

/// The repository `gh` takes a directory to be of.
pub(in super::super) struct Repository {
    /// `<owner>/<name>`.
    pub(in super::super) name: String,
    pub(in super::super) default_branch: String,
}

/// A request of the signed-in user whose head is a branch.
pub(in super::super) struct Head {
    pub(in super::super) repo: String,
    pub(in super::super) number: i64,
    /// Its head is in another repository, so it is not of this branch.
    pub(in super::super) cross: bool,
    pub(in super::super) seen: Seen,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Said {
    url: Option<String>,
    title: Option<String>,
    state: String,
    #[serde(default)]
    is_draft: bool,
    #[serde(default)]
    additions: i64,
    #[serde(default)]
    deletions: i64,
    #[serde(default)]
    is_cross_repository: bool,
    created_at: Option<String>,
    head_ref_name: Option<String>,
    author: Option<Author>,
}

#[derive(Deserialize)]
struct Author {
    login: String,
}

/// `None` for a state that is none of the four: it is then a failed read, never "closed".
fn seen(said: &mut Said) -> Option<Seen> {
    let state = match (said.state.as_str(), said.is_draft) {
        ("OPEN", true) => "draft",
        ("OPEN", false) => "open",
        ("MERGED", _) => "merged",
        ("CLOSED", _) => "closed",
        _ => return None,
    };
    let mut title: String = said.title.take().unwrap_or_default().chars().filter(|c| !c.is_control()).collect();
    let mut end = title.len().min(MAX_TITLE_BYTES);
    while !title.is_char_boundary(end) {
        end -= 1;
    }
    title.truncate(end);
    let count = |n: i64| n.clamp(0, i64::from(i32::MAX));
    let created_at = said.created_at.as_deref().and_then(time_of);
    let author = said.author.take().map(|author| author.login).unwrap_or_default();
    Some(Seen { title, state, additions: count(said.additions), deletions: count(said.deletions), created_at, author })
}

impl Gh {
    async fn answered(&self, root: &Path, args: &[OsString], until: Instant, wanted: StillWanted<'_>) -> Result<Vec<u8>, Failed> {
        let ran = self.run(root, args, Some(until), wanted).await?;
        match ran.code {
            0 => Ok(ran.stdout),
            _ => Err(failure(&ran.stderr)),
        }
    }

    /// The request `number` of `repo` on github.com. What is named to `gh` is checked here too,
    /// whatever the store holds.
    pub(in super::super) async fn view(
        &self,
        root: &Path,
        repo: &str,
        number: i64,
        until: Instant,
        wanted: StillWanted<'_>,
    ) -> Result<Seen, Failed> {
        if address(&format!("https://github.com/{repo}/pull/{number}")).is_none() {
            return Err(Failed::Unavailable);
        }
        let repo = format!("--repo=github.com/{repo}").into();
        let args = ["pr".into(), "view".into(), number.to_string().into(), repo, VIEW_FIELDS.into()];
        let stdout = self.answered(root, &args, until, wanted).await?;
        serde_json::from_slice(&stdout).ok().and_then(|mut said| seen(&mut said)).ok_or(Failed::Malformed)
    }

    /// The requests on github.com that the signed-in user opened and whose head is named `branch`.
    pub(in super::super) async fn heads(
        &self,
        root: &Path,
        branch: &str,
        until: Instant,
        wanted: StillWanted<'_>,
    ) -> Result<Vec<Head>, Failed> {
        if !valid_branch(branch) {
            return Err(Failed::Unavailable);
        }
        let head = format!("--head={branch}").into();
        let limit = format!("--limit={HEADS}").into();
        let args = ["pr".into(), "list".into(), "--state=all".into(), head, limit, "--author=@me".into(), HEAD_FIELDS.into()];
        let stdout = self.answered(root, &args, until, wanted).await?;
        let listed: Vec<Said> = serde_json::from_slice(&stdout).map_err(|_| Failed::Malformed)?;
        let read = listed.into_iter().take(HEADS).filter_map(|mut said| {
            // With an author, `gh` searches, and a search does not promise the whole name.
            if said.head_ref_name.as_deref() != Some(branch) {
                return None;
            }
            let (repo, number) = address(said.url.as_deref()?)?;
            let seen = seen(&mut said)?;
            Some(Head { repo, number, cross: said.is_cross_repository, seen })
        });
        Ok(read.collect())
    }

    /// Who is signed in on github.com.
    pub(in super::super) async fn viewer(&self, root: &Path, until: Instant, wanted: StillWanted<'_>) -> Result<String, Failed> {
        let args = ["api".into(), "--hostname=github.com".into(), "user".into(), "--jq=.login".into()];
        let stdout = self.answered(root, &args, until, wanted).await?;
        let login = String::from_utf8(stdout).map_err(|_| Failed::Malformed)?;
        let login = login.trim();
        if login.is_empty() || login.len() > MAX_LOGIN_BYTES {
            return Err(Failed::Malformed);
        }
        Ok(login.to_owned())
    }

    /// The repository at `root`: its name and its default branch.
    pub(in super::super) async fn repository(&self, root: &Path, until: Instant, wanted: StillWanted<'_>) -> Result<Repository, Failed> {
        #[derive(Deserialize)]
        struct Ref {
            name: String,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Said {
            name_with_owner: String,
            default_branch_ref: Ref,
        }
        let args = ["repo".into(), "view".into(), "--json=nameWithOwner,defaultBranchRef".into()];
        let stdout = self.answered(root, &args, until, wanted).await?;
        let said: Said = serde_json::from_slice(&stdout).map_err(|_| Failed::Malformed)?;
        Ok(Repository { name: said.name_with_owner, default_branch: said.default_branch_ref.name })
    }
}
