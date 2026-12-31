//! The queries for the pull requests of a session (FUG-685): one by its repository and number,
//! those of a branch, and the repository's default branch.
//!
//! Callers: `session_pulls`.

use std::path::Path;
use std::time::SystemTime;

use serde::Deserialize;
use tokio::time::Instant;

use super::super::created::address;
use super::super::pr::{time_of, valid_branch};
use super::accounts::{About, GITHUB};
use super::{Failed, Gh, StillWanted};

const MAX_TITLE_BYTES: usize = 1024;
/// The most requests of one branch that are read.
const HEADS: usize = 10;
const VIEW_FIELDS: &str = "--json=title,state,isDraft,additions,deletions,createdAt,url";
const HEAD_FIELDS: &str = "--json=url,title,state,isDraft,additions,deletions,isCrossRepository,createdAt,headRefName";

/// What `gh` says of one request. No `Debug`: the title is not for a log.
pub(in super::super) struct Seen {
    pub(in super::super) title: String,
    /// `open`, `draft`, `merged` or `closed`.
    pub(in super::super) state: &'static str,
    pub(in super::super) additions: i64,
    pub(in super::super) deletions: i64,
    pub(in super::super) created_at: Option<SystemTime>,
    /// The repository as GitHub spells it, when its address was asked for.
    pub(in super::super) repo: Option<String>,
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
    let repo = said.url.as_deref().and_then(address).map(|(repo, _)| repo);
    Some(Seen { title, state, additions: count(said.additions), deletions: count(said.deletions), created_at, repo })
}

impl Gh {
    pub(super) fn about_root(&self, root: &Path) -> About {
        (self.root_host().to_owned(), root.to_string_lossy().into_owned())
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
        let owner = repo.split('/').next().unwrap_or_default().to_ascii_lowercase();
        let about: About = (GITHUB.to_owned(), owner);
        let of: About = (GITHUB.to_owned(), repo.to_ascii_lowercase());
        let repo = format!("--repo=github.com/{repo}").into();
        let args = ["pr".into(), "view".into(), number.to_string().into(), repo, VIEW_FIELDS.into()];
        let stdout = self.ask((about, of, false), root, &args, until, wanted).await?;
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
        let about = self.about_root(root);
        // `@me` is whoever answers, so the active account first.
        let stdout = self.ask((about.clone(), about, true), root, &args, until, wanted).await?;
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

    /// The default branch of the repository at `root`.
    pub(in super::super) async fn default_branch(&self, root: &Path, until: Instant, wanted: StillWanted<'_>) -> Result<String, Failed> {
        #[derive(Deserialize)]
        struct Ref {
            name: String,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Said {
            default_branch_ref: Ref,
        }
        let args = ["repo".into(), "view".into(), "--json=defaultBranchRef".into()];
        let about = self.about_root(root);
        let stdout = self.ask((about.clone(), about, false), root, &args, until, wanted).await?;
        let said: Said = serde_json::from_slice(&stdout).map_err(|_| Failed::Malformed)?;
        Ok(said.default_branch_ref.name)
    }
}
