//! The `gh` queries of one refresh: each repository once, the linked branches the list did not
//! have, and the links the new and renamed requests make.
//!
//! Callers: `refresh`.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use super::{fresh, held, Facts, Listed, Shared, Spent, Wanted, BRANCH_QUERIES, BRANCH_TTL, CREATED_PER_BATCH, TTL};
use crate::services::workitems::gh::Failed;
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
        let mut listed = HashMap::new();
        for (path, using) in roots {
            listed.insert(path.to_owned(), self.list_one(path, &using, spent).await);
        }
        listed
    }

    async fn list_one(&self, path: &str, using: &[&Arc<Facts>], spent: &mut Spent) -> Listed {
        let now = self.clock.now();
        if let Some(listing) = held(&self.cache).roots.get(path).filter(|listing| fresh(listing.at, now, TTL)) {
            return if listing.elsewhere { Listed::Elsewhere } else { Listed::Prs(Arc::clone(&listing.prs)) };
        }
        let (prs, elsewhere) = match self.gh.of_repository(path.as_ref()).await {
            Ok(prs) => (Arc::new(prs), false),
            Err(Failed::NotGitHub) => (Arc::default(), true),
            Err(failed) => {
                self.warn(failed);
                return Listed::Failed;
            }
        };
        {
            let mut cache = held(&self.cache);
            let listing = cache.roots.entry(path.to_owned()).or_default();
            (listing.at, listing.prs, listing.elsewhere) = (Some(self.clock.now()), Arc::clone(&prs), elsewhere);
        }
        self.observe(path, &prs, using, true, spent).await;
        if elsewhere {
            Listed::Elsewhere
        } else {
            Listed::Prs(prs)
        }
    }

    /// Links the items the new and renamed requests name. `whole` says `prs` is all the root
    /// lists. Nothing is remembered while the vault is locked, so that it is done later.
    async fn observe(&self, path: &str, prs: &[PullRequest], using: &[&Arc<Facts>], whole: bool, spent: &mut Spent) {
        if !self.linker.unlocked() {
            return;
        }
        let changed: Vec<&PullRequest> = {
            let mut cache = held(&self.cache);
            let listing = cache.roots.entry(path.to_owned()).or_default();
            let before = if whole { std::mem::take(&mut listing.seen) } else { listing.seen.clone() };
            prs.iter()
                .filter(|pr| {
                    let at = (pr.repo.clone(), pr.number);
                    let signed = (pr.head.clone(), pr.title.clone());
                    let new = before.get(&at) != Some(&signed);
                    listing.seen.insert(at, signed);
                    new
                })
                .collect()
        };
        for facts in using {
            for pr in &changed {
                self.linker.pull_request(facts, pr, (&mut spent.created, CREATED_PER_BATCH)).await;
            }
        }
    }

    /// The requests of one linked branch the list did not have; `None` when they are not known.
    pub(super) async fn branch(&self, root: &str, branch: &str, facts: &Arc<Facts>, spent: &mut Spent) -> Option<Arc<Vec<PullRequest>>> {
        let at = (root.to_owned(), branch.to_owned());
        if let Some((read, prs)) = held(&self.cache).branches.get(&at) {
            if fresh(Some(*read), self.clock.now(), BRANCH_TTL) {
                return Some(Arc::clone(prs));
            }
        }
        if spent.branches >= BRANCH_QUERIES {
            return None;
        }
        spent.branches += 1;
        let prs = match self.gh.of_branch(root.as_ref(), branch).await {
            Ok(prs) => Arc::new(prs),
            Err(Failed::NotGitHub) => return None,
            Err(failed) => {
                self.warn(failed);
                return None;
            }
        };
        held(&self.cache).branches.insert(at, (self.clock.now(), Arc::clone(&prs)));
        self.observe(root, &prs, &[facts], false, spent).await;
        Some(prs)
    }
}
