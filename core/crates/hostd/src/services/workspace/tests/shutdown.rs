//! What a stop does with the store while a change of a workspace still runs.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::clock::SystemClock;
use fugue_platform::ids::Sequence;
use fugue_proto::generated::fugue::workspace::v1 as pb;
use fugue_storage::Store;

use super::{Fixture, BOUND};
use crate::stop::close_store;

#[tokio::test]
async fn the_data_directory_stays_locked_while_a_change_still_runs() {
    let fx = Fixture::new("late-change");
    let caller = fx.connect(1);
    let created = fx.create(caller).await;
    // The drain of the changes is what fails, not the stop of the watcher.
    fx.host.stop_looking().await;
    let another_host = || Store::open(&fx.dir.join("data"), &SystemClock, &Sequence::new("next"));

    let mut stuck = fx.hang.arm(&created.id, 0);
    let request = pb::RejectWorkspaceConfigRequest { id: created.id.clone(), expected_hash: created.config_hash, ..Default::default() };
    let change = tokio::spawn(Arc::clone(&fx.host).reject(caller, request));
    stuck.reached().await;
    let drained = fx.host.close(Duration::ZERO).await;
    let mut why = String::new();
    close_store(&fx.store, drained, BOUND, |message| why = message.to_owned()).await;
    // The process would end here, and until it has nothing else may open the data.
    assert!(why.starts_with("close the workspaces:") && why.contains("still running"), "{why}");
    assert!(another_host().is_err());
    // The change comes back and finds its store.
    drop(stuck);
    change.await.unwrap().unwrap();

    // With no change running the store is closed, and the directory is free.
    close_store(&fx.store, Ok(()), BOUND, |why| panic!("{why}")).await;
    assert!(another_host().is_ok());
}
