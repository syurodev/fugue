//! The index a session searches is brought up to date where the entries changed, and then ranks as
//! one made anew.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use fugue_platform::errcode::Code;

use super::{note, Harness};
use crate::{Author, InvalidateInput, Limits, Memory, Provenance, Scanner, SearchInput};

const WORDS: [&str; 10] = ["gateway", "token", "vault", "session", "cache", "proxy", "route", "ledger", "worker", "branch"];

/// Words of [`WORDS`], the same for the same `seed`.
fn words(seed: &mut u64, count: u64) -> String {
    let mut next = || {
        *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        *seed >> 33
    };
    let count = 1 + next() % count;
    (0..count).map(|_| WORDS[next() as usize % WORDS.len()]).collect::<Vec<_>>().join(" and the ")
}

fn written(seed: &mut u64, label: String) -> crate::AddInput {
    let mut input = note("ws-1", &label);
    (input.summary, input.body, input.keywords) =
        (format!("It is the {}.", words(seed, 3)), format!("This is the {}.", words(seed, 30)), vec![words(seed, 1)]);
    input
}

/// The ids and scores of the valid entries found, in order.
async fn scored(memory: &Memory, query: &str) -> Vec<(String, f64)> {
    let input = SearchInput { workspace_id: "ws-1".to_owned(), query: query.to_owned(), limit: 30, ..SearchInput::default() };
    let found = memory.search(input).await.unwrap_or_else(|err| panic!("search {query}: {err}"));
    found.results.into_iter().map(|result| (result.id, result.score)).collect()
}

/// A kept index is brought up to date where the entries changed, and then ranks as one made anew:
/// the weights of its words are those of what it holds now.
#[tokio::test]
async fn an_updated_index_ranks_as_a_new_one() {
    let harness = Harness::new();
    let mut seed = 7;
    let mut entries = Vec::new();
    for n in 0..60 {
        entries.push(harness.memory.add(written(&mut seed, format!("entry {n}"))).await.unwrap());
    }
    for n in 0..3 {
        let mut marked = written(&mut seed, format!("marked {n}"));
        marked.body = "This is the marker and the gateway.".to_owned();
        harness.memory.add(marked).await.unwrap();
    }
    // The vault protects "marker" too from a later round on.
    let more = Arc::new(AtomicBool::new(false));
    let masking_more = |memory: &Memory| {
        let more = Arc::clone(&more);
        memory.masking_with(Arc::new(move |text: &str| match more.load(Ordering::SeqCst) {
            true => text.replace("marker", "[secret:vault]"),
            false => text.to_owned(),
        }))
    };
    let kept = masking_more(&harness.memory);
    let queries = ["gateway", "token vault", "session cache proxy", "route ledger worker branch", "gatew", "toke vaul", "entry 7"];
    for round in 0..14 {
        let changed = &entries[round * 2];
        let content = written(&mut seed, changed.label.clone());
        let update = crate::UpdateInput { id: changed.id.clone(), expected_revision: changed.revision, content };
        harness.memory.update(update).await.unwrap();
        let gone = InvalidateInput {
            workspace_id: "ws-1".to_owned(),
            id: entries[round * 2 + 1].id.clone(),
            expected_revision: 1,
            reason: "old".to_owned(),
            superseded_by: String::new(),
            author: Author::User,
            provenance: Provenance { principal: "app".to_owned(), ..Provenance::default() },
        };
        harness.memory.invalidate(gone).await.unwrap();
        harness.memory.add(written(&mut seed, format!("late {round}"))).await.unwrap();
        if round == 5 {
            more.store(true, Ordering::SeqCst);
        }
        if round == 9 {
            // An update that fails half way: the index is not kept, and the next one is new.
            assert_eq!(kept.masked_indexes().taken_out("ws-1"), 2 * 8 + 3);
            kept.masked_indexes().damage("ws-1");
            let input = SearchInput { workspace_id: "ws-1".to_owned(), query: "gateway".to_owned(), ..SearchInput::default() };
            let failed = kept.search(input).await.map(|_| ()).unwrap_err();
            assert_ne!(failed.code(), Code::DeadlineExceeded);
            assert_eq!(kept.masked_indexes().count(), 0);
        }
        // A sibling has indexes of its own: this one is made now.
        let new = masking_more(&harness.sibling(Limits::default(), Arc::new(Scanner)));
        for query in queries {
            let (updated, made) = (scored(&kept, query).await, scored(&new, query).await);
            assert_eq!(updated, made, "round {round}: {query}");
            assert!(!made.is_empty(), "{query}");
        }
    }
    // Made anew after the failure alone: each of the four rounds since took out two entries.
    assert_eq!(kept.masked_indexes().taken_out("ws-1"), 2 * 4);
}
