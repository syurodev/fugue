//! One search of a workspace at a time: the second waits for the first, within its own time.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;

use super::{note, Harness};
use crate::{Limits, Memory, Scanner, SearchInput};

async fn found(memory: &Memory, workspace_id: &str) -> Result<usize, Code> {
    let input = SearchInput { workspace_id: workspace_id.to_owned(), query: "gateway".to_owned(), ..SearchInput::default() };
    memory.search(input).await.map(|found| found.results.len()).map_err(|err| err.code())
}

/// Whether `search` is still waiting after its first step.
async fn waits<T>(search: &mut Pin<Box<impl Future<Output = T>>>) -> bool {
    tokio::select! {
        biased;
        _ = search.as_mut() => false,
        () = std::future::ready(()) => true,
    }
}

#[tokio::test]
async fn a_search_waits_for_the_one_that_has_its_workspace() {
    let harness = Harness::new();
    for workspace_id in ["ws-1", "ws-2"] {
        harness.memory.add(note(workspace_id, "gateway")).await.unwrap();
    }
    let patient = harness.sibling(Limits { search_time: Duration::from_secs(60), ..Limits::default() }, Arc::new(Scanner));
    let session = patient.masking_with(Arc::new(|text: &str| text.to_owned()));
    let turn = session.masked_indexes().turn("ws-1").lock_owned().await;
    let (mut first, mut given_up) = (Box::pin(found(&session, "ws-1")), Box::pin(found(&session, "ws-1")));
    assert!(waits(&mut first).await && waits(&mut given_up).await);
    // Another workspace is not held up, and a caller that goes leaves nothing behind.
    assert_eq!(found(&session, "ws-2").await, Ok(1));
    drop(given_up);
    drop(turn);
    assert_eq!(first.await, Ok(1));
    assert_eq!(session.masked_indexes().count(), 2);

    // A vault that locks while a search waits: what it then fills is not kept.
    let turn = session.masked_indexes().turn("ws-1").lock_owned().await;
    let mut waiting = Box::pin(found(&session, "ws-1"));
    assert!(waits(&mut waiting).await);
    session.masked_indexes().forget();
    drop(turn);
    assert_eq!(waiting.await, Ok(1));
    assert_eq!(session.masked_indexes().count(), 0);
}

#[tokio::test]
async fn a_search_waits_no_longer_than_its_time() {
    let harness = Harness::new();
    let hasty = harness.sibling(Limits { search_time: Duration::ZERO, ..Limits::default() }, Arc::new(Scanner));
    let session = hasty.masking_with(Arc::new(|text: &str| text.to_owned()));
    let _turn = session.masked_indexes().turn("ws-1").lock_owned().await;
    assert_eq!(found(&session, "ws-1").await, Err(Code::DeadlineExceeded));
}
