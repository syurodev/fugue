//! Which pull requests belong to an item: the port of `workitems_pr_match.go`. Pure.
//!
//! Callers: `refresh`.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};

use fugue_workitems::{detect_keys, project_from_key, KnownProjects, LinkState, LinkTargetKind, WorkItem};

use super::link_rules::Facts;
use super::pr::PullRequest;

/// The most pull requests one item holds.
pub(super) const MAX_ITEM_PRS: usize = 100;

/// Requests by repository and number.
pub(super) type ByNumber = BTreeMap<(String, i32), PullRequest>;

/// Whether `branch` names the item's key.
pub(super) fn branch_matches(branch: &str, key: &str) -> bool {
    let project = project_from_key(key);
    if project.is_empty() {
        return false;
    }
    detect_keys(branch, &mut KnownProjects::new([project]), &[]).iter().any(|found| found.key == key)
}

/// The branches of the root `root_name` the item is linked to.
pub(super) fn linked_branches(item: &WorkItem, root_name: &str) -> Vec<String> {
    let mut branches: Vec<String> = item
        .links
        .iter()
        .filter(|link| link.target_kind == LinkTargetKind::Branch && link.state == LinkState::Linked)
        .filter_map(|link| link.target_ref.strip_prefix(root_name)?.strip_prefix(':'))
        .filter(|branch| !branch.is_empty())
        .map(str::to_owned)
        .collect();
    branches.sort();
    branches.dedup();
    branches
}

/// Whether `pr` is one of the item `key`: by its head branch, a linked one or the one checked
/// out, or by the key in its branch or title.
pub(super) fn matches(pr: &PullRequest, key: &str, facts: &Facts, linked: &[String], current: Option<&str>) -> bool {
    if current == Some(pr.head.as_str()) || linked.contains(&pr.head) {
        return true;
    }
    if key.is_empty() {
        return false;
    }
    facts.keys(&pr.head, &[]).iter().chain(&facts.keys(&pr.title, &facts.sites)).any(|found| found.key == key)
}

/// Adds each request, keeping the one changed last when two have one number.
pub(super) fn merge<'a>(into: &mut ByNumber, prs: impl IntoIterator<Item = &'a PullRequest>) {
    for pr in prs {
        let at = (pr.repo.clone(), pr.number);
        if into.get(&at).is_none_or(|kept| pr.updated_at > kept.updated_at) {
            into.insert(at, pr.clone());
        }
    }
}

/// The one changed last first, then by repository and number.
pub(super) fn sorted(prs: ByNumber) -> Vec<PullRequest> {
    let mut out: Vec<PullRequest> = prs.into_values().collect();
    // Stable, so ties stay in the order of repository and number.
    out.sort_by_key(|pr| Reverse(pr.updated_at));
    out.truncate(MAX_ITEM_PRS);
    out
}

/// Takes out the requests the user dismissed from `item`.
pub(super) fn drop_dismissed(prs: &mut ByNumber, item: &WorkItem) {
    let dismissed: HashSet<&str> = item
        .links
        .iter()
        .filter(|link| link.target_kind == LinkTargetKind::Pr && link.state == LinkState::Dismissed)
        .map(|link| link.target_ref.as_str())
        .collect();
    prs.retain(|_, pr| !dismissed.contains(pr.reference().as_str()));
}

/// Whether a client is shown other requests than before.
pub(super) fn other_requests(before: &[PullRequest], after: &[PullRequest]) -> bool {
    before.len() != after.len() || after.iter().any(|now| !before.iter().any(|then| then.same_view(now)))
}
