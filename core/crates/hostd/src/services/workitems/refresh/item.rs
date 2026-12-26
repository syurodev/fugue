//! What each item of one refresh shows: the requests of its roots that are its own, held, and
//! told of when a client is shown something else.
//!
//! Callers: `refresh`.

use std::collections::HashMap;

use super::{held, Kept, Listed, Shared, Spent, Wanted};
use crate::services::workitems::link_rules::branch_of;
use crate::services::workitems::matching::{
    branch_matches, drop_dismissed, linked_branches, matches, merge, other_requests, sorted, ByNumber,
};
use crate::services::workitems::pr::{valid_branch, PullRequest, Reader};

impl Shared {
    pub(super) async fn one(
        &self,
        wanted: &Wanted,
        listed: &HashMap<String, Listed>,
        current: &mut HashMap<String, Option<String>>,
        spent: &mut Spent,
    ) {
        let (item, facts) = (&wanted.item, &wanted.facts);
        let before = held(&self.cache).items.get(&item.item_id).map(|kept| kept.by_root.clone()).unwrap_or_default();
        let (mut all, mut by_root) = (ByNumber::new(), HashMap::new());
        for root in &wanted.roots {
            let prs = match listed.get(&root.path) {
                Some(Listed::Prs(prs)) => prs,
                Some(Listed::Elsewhere) => continue,
                _ => {
                    if let Some(prs) = before.get(&root.path) {
                        merge(&mut all, prs);
                        by_root.insert(root.path.clone(), prs.clone());
                    }
                    continue;
                }
            };
            if !current.contains_key(&root.path) {
                current.insert(root.path.clone(), branch_of(&root.path).await);
            }
            let checked_out = current.get(&root.path).and_then(Option::as_deref).filter(|branch| branch_matches(branch, item.key()));
            let linked = linked_branches(item, &root.name);
            let mut mine = ByNumber::new();
            merge(&mut mine, prs.iter().filter(|pr| matches(pr, item.key(), facts, &linked, checked_out)));
            for branch in &linked {
                if !valid_branch(branch) || prs.iter().any(|pr| pr.head == *branch) {
                    continue;
                }
                match self.branch(&root.path, branch, facts, spent).await {
                    Some(found) => merge(&mut mine, found.iter()),
                    None => merge(&mut mine, before.get(&root.path).into_iter().flatten().filter(|pr| pr.head == *branch)),
                }
            }
            let mine = sorted(mine);
            merge(&mut all, &mine);
            by_root.insert(root.path.clone(), mine);
        }
        drop_dismissed(&mut all, item);
        self.keep(&item.item_id, Reader::Ok, sorted(all), by_root).await;
    }

    /// Holds what was read of an item and tells the journal if a client is shown something else.
    pub(super) async fn keep(
        &self,
        item_id: &str,
        reader: Reader,
        mut prs: Vec<PullRequest>,
        mut by_root: HashMap<String, Vec<PullRequest>>,
    ) {
        let changed = {
            let mut cache = held(&self.cache);
            // Under the lock that a dismissal takes: what was dismissed meanwhile stays out.
            if let Some(gone) = cache.dismissed.get(item_id) {
                prs.retain(|pr| !gone.contains(&pr.reference()));
                by_root.values_mut().for_each(|prs| prs.retain(|pr| !gone.contains(&pr.reference())));
            }
            let changed = cache.untold.contains(item_id)
                || match cache.items.get(item_id) {
                    Some(kept) => kept.reader != reader || other_requests(&kept.prs, &prs),
                    None => reader != Reader::Ok || !prs.is_empty(),
                };
            let kept = Kept { at: Some(self.clock.now()), reader, prs, by_root };
            cache.items.insert(item_id.to_owned(), kept);
            changed
        };
        if changed {
            self.tell(item_id).await;
        }
    }

    /// Tells the journal that what is shown of an item changed; one it could not be told of is
    /// told of again when the item is next read.
    pub(super) async fn tell(&self, item_id: &str) {
        match self.linker.items.record_pr_updated(item_id).await {
            Ok(()) => {
                held(&self.cache).untold.remove(item_id);
            }
            Err(err) => {
                held(&self.cache).untold.insert(item_id.to_owned());
                self.linker.warn("tell of new pull requests", err.code());
            }
        }
    }
}
