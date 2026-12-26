//! The `gh` queries of one refresh: each repository once, the linked branches the list did not
//! have, and the links the requests make.
//!
//! Callers: `refresh`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use fugue_vault::State;

use super::{fresh, held, Facts, Listed, Seen, Shared, Spent, Wanted};
use super::{BRANCH_QUERIES, BRANCH_TTL, CREATED_PER_BATCH, FAILED_TTL, NOWHERE_TTL, TTL};
use crate::services::workitems::gh::Failed;
use crate::services::workitems::link_rules::Unlinked;
use crate::services::workitems::pr::PullRequest;

impl Shared {
    /// Each root of the wanted items once.
    pub(super) async fn list(&self, wanted: &[Wanted], spent: &mut Spent) -> HashMap<String, Listed> {
        let mut roots: BTreeMap<&str, Vec<&Arc<Facts>>> = BTreeMap::new();
        for each in wanted {
            for root in &each.roots {
                let using = roots.entry(&root.path).or_default();
                if !using.iter().any(|facts| facts.workspace_id == each.facts.workspace_id) {
                    using.push(&each.facts);
                }
            }
        }
        // The one tried longest ago first: a refresh out of time does not leave the same ones.
        let mut roots: Vec<_> = roots.into_iter().collect();
        {
            let cache = held(&self.cache);
            roots.sort_by_key(|(path, _)| cache.roots.get(*path).and_then(|listing| listing.at.max(listing.failed_at)));
        }
        let mut listed = HashMap::new();
        for (path, using) in roots {
            listed.insert(path.to_owned(), self.list_one(path, &using, spent).await);
        }
        listed
    }

    async fn list_one(&self, path: &str, using: &[&Arc<Facts>], spent: &mut Spent) -> Listed {
        let now = self.clock.now();
        let kept = {
            let cache = held(&self.cache);
            let listing = cache.roots.get(path);
            if listing.is_some_and(|listing| !fresh(listing.at, now, TTL) && fresh(listing.failed_at, now, FAILED_TTL)) {
                return Listed::Failed;
            }
            listing.filter(|listing| fresh(listing.at, now, TTL)).map(|listing| (Arc::clone(&listing.prs), listing.elsewhere))
        };
        if let Some((prs, elsewhere)) = kept {
            // What a lock kept from being linked, or another workspace has not linked yet.
            self.observe(path, &prs, using, false, spent).await;
            return if elsewhere { Listed::Elsewhere } else { Listed::Prs(prs) };
        }
        if spent.out_of_time() {
            return Listed::Failed;
        }
        let (prs, elsewhere) = match self.gh.of_repository(path.as_ref(), spent.until).await {
            Ok(prs) => (Arc::new(prs), false),
            Err(Failed::NotGitHub) => (Arc::default(), true),
            // Not tried: it keeps its place in the order.
            Err(Failed::Late) => return Listed::Failed,
            Err(failed) => {
                self.warn("gh", failed);
                held(&self.cache).roots.entry(path.to_owned()).or_default().failed_at = Some(self.clock.now());
                return Listed::Failed;
            }
        };
        {
            let mut cache = held(&self.cache);
            let listing = cache.roots.entry(path.to_owned()).or_default();
            (listing.at, listing.prs, listing.elsewhere) = (Some(self.clock.now()), Arc::clone(&prs), elsewhere);
            listing.failed_at = None;
        }
        self.observe(path, &prs, using, true, spent).await;
        if elsewhere {
            Listed::Elsewhere
        } else {
            Listed::Prs(prs)
        }
    }

    /// Links the items the requests name, those a workspace has not linked whole. `whole` says
    /// `prs` is all the root lists. Nothing is remembered while the vault is locked, and no
    /// request with a key that may be linked soon, so that it is done later. One with a key that
    /// has nowhere to go is remembered for [`NOWHERE_TTL`].
    async fn observe(&self, path: &str, prs: &[PullRequest], using: &[&Arc<Facts>], whole: bool, spent: &mut Spent) {
        let under = self.linker.vault.snapshot();
        if under.state != State::Unlocked {
            return;
        }
        let before = {
            let cache = &mut *held(&self.cache);
            let listing = cache.roots.entry(path.to_owned()).or_default();
            let before = listing.seen.clone();
            if whole {
                // What is gone from the list and from the branches is forgotten.
                let branched: HashSet<(&str, i32)> = cache
                    .branches
                    .iter()
                    .filter(|((root, _), _)| root == path)
                    .flat_map(|(_, (_, prs))| prs.iter().map(|pr| (pr.repo.as_str(), pr.number)))
                    .collect();
                listing.seen.retain(|(_, repo, number), _| branched.contains(&(repo.as_str(), *number)));
            }
            before
        };
        for facts in using {
            for pr in prs {
                let at = (facts.workspace_id.clone(), pr.repo.clone(), pr.number);
                let now = self.clock.now();
                let (keys, sites) = (facts.request_keys(pr), &facts.sites);
                let known = before.get(&at).filter(|seen| {
                    let holds = seen.nowhere.is_none_or(|then| fresh(Some(then), now, NOWHERE_TTL));
                    holds && seen.keys == keys && seen.sites == *sites
                });
                let nowhere = match known {
                    Some(seen) => seen.nowhere,
                    None => match self.linker.pull_request(facts, pr, (&mut spent.created, CREATED_PER_BATCH), &under).await {
                        Ok(()) => None,
                        Err(Unlinked::Nowhere) => Some(now),
                        Err(Unlinked::Later) => continue,
                    },
                };
                let seen = Seen { keys, sites: sites.clone(), nowhere };
                held(&self.cache).roots.entry(path.to_owned()).or_default().seen.insert(at, seen);
            }
        }
    }

    /// The requests of one linked branch the list did not have; `None` when they are not known.
    pub(super) async fn branch(&self, root: &str, branch: &str, facts: &Arc<Facts>, spent: &mut Spent) -> Option<Arc<Vec<PullRequest>>> {
        let at = (root.to_owned(), branch.to_owned());
        let now = self.clock.now();
        let kept =
            held(&self.cache).branches.get(&at).filter(|(read, _)| fresh(Some(*read), now, BRANCH_TTL)).map(|(_, prs)| Arc::clone(prs));
        if let Some(prs) = kept {
            self.observe(root, &prs, &[facts], false, spent).await;
            return Some(prs);
        }
        if spent.branches >= BRANCH_QUERIES || spent.out_of_time() {
            return None;
        }
        spent.branches += 1;
        let prs = match self.gh.of_branch(root.as_ref(), branch, spent.until).await {
            Ok(prs) => Arc::new(prs),
            Err(Failed::NotGitHub | Failed::Late) => return None,
            Err(failed) => {
                self.warn("gh", failed);
                return None;
            }
        };
        held(&self.cache).branches.insert(at, (self.clock.now(), Arc::clone(&prs)));
        self.observe(root, &prs, &[facts], false, spent).await;
        Some(prs)
    }
}
