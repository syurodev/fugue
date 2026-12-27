//! What a session reads of a workspace that holds a protected value, with the mask of the host, and
//! what ends a write before its card.

use fugue_memory::{AddInput, AnchorInput, Author, Kind, Limits, Provenance};
use fugue_rpc::ErrorCode;
use serde_json::{json, Value};

use super::session_checks::rig_with;
use super::session_fakes::{Held, LocksOnWrite};
use super::session_memory::{add, text_of, update, Rig};
use super::session_tools::PID;
use super::*;

const PROTECTED: &str = "the memory entry holds a protected value";

/// An entry of the user's own with an anchored file, labelled `label`.
async fn anchored(rig: &Rig, label: &str, body: String) -> String {
    let input = AddInput {
        workspace_id: rig.host.data.workspace.clone(),
        kind: Some(Kind::Note),
        label: label.to_owned(),
        summary: "what the gateway needs".to_owned(),
        body,
        keywords: Vec::new(),
        anchors: vec![AnchorInput { root_name: "repo".to_owned(), rel_path: "a".to_owned() }],
        author: Author::User,
        provenance: Provenance { principal: "app".to_owned(), ..Provenance::default() },
    };
    rig.memory.add(input).await.unwrap().id
}

async fn read(rig: &Rig, name: &str, arguments: Value) -> String {
    let answer = rig.uncarded(rig.call(1, name, arguments.to_string())).await.unwrap();
    answer.text
}

#[tokio::test(flavor = "multi_thread")]
async fn a_protected_value_is_neither_read_nor_found() {
    let rig = Rig::open().await;
    // The snippet around "needle" would end inside the value.
    let body = format!("{} needle {}{SECRET}{}", "p".repeat(200), "q".repeat(70), "r".repeat(200));
    let id = anchored(&rig, "windowed", body).await;
    anchored(&rig, SECRET, "short".to_owned()).await;
    let half = &SECRET[..SECRET.len() / 2];
    let told = rig.served.tools.instructions(rig.served.connection(1, Some(PID))).await.unwrap().instructions;
    let texts = [
        told,
        read(&rig, "fugue_memory_overview", json!({})).await,
        read(&rig, "fugue_memory_get", json!({"id": id})).await,
        read(&rig, "fugue_memory_search", json!({"query": "needle gateway"})).await,
    ];
    for text in &texts {
        assert!(!text.contains(half), "{text}");
    }
    // Nor does a search for a part of it, or a label that is it, say that it is there.
    let guessed = read(&rig, "fugue_memory_search", json!({"query": half})).await;
    assert_eq!(guessed, "No matching workspace memory entries found.");
    let labelled = read(&rig, "fugue_memory_get", json!({"label": SECRET})).await;
    assert_eq!(labelled, "workspace memory entry not found");
    // Guessed as a label it is refused and counted as a guess, not answered "taken" for free.
    let mut guess = add("x");
    guess["label"] = json!(SECRET);
    for _ in 0..3 {
        assert_eq!(text_of(&rig.run(&guess).await), (PROTECTED, true));
    }
    assert!(rig.run(&add("closed now")).await.is_error);
    rig.stop().await;
}

/// The index a masked search keeps goes when the vault locks.
#[tokio::test(flavor = "multi_thread")]
async fn a_lock_drops_the_index_of_a_masked_search() {
    let rig = Rig::open().await;
    anchored(&rig, "kept", format!("gateway {SECRET}")).await;
    let asked = json!({"query": "gateway"});
    assert!(read(&rig, "fugue_memory_search", asked.clone()).await.starts_with("- "));
    assert_eq!(rig.served.tools.kept.count(), 1);
    rig.host.data.vault.lock();
    assert_eq!(rig.served.tools.kept.count(), 0);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn instructions_under_way_are_refused_once_the_token_ends() {
    let held = Arc::new(Held::default());
    let rig = rig_with(Arc::clone(&held) as _, Arc::new(LocksOnWrite::default()), Limits::default()).await;
    anchored(&rig, "kept", "held".to_owned()).await;
    held.arm();
    let mut told = Box::pin(rig.served.tools.instructions(rig.served.connection(1, Some(PID))));
    // An overview opens the files of its entries after it read them.
    tokio::select! {
        answer = told.as_mut() => panic!("answered at once: {answer:?}"),
        () = held.entered.notified() => {}
    }
    rig.host.service.tokens().revoke_session(&rig.session);
    held.release.notify_one();
    assert_eq!(told.await.unwrap_err().code(), ErrorCode::PermissionDenied);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_over_a_lock_is_not_released() {
    let held = Arc::new(Held::default());
    let rig = rig_with(Arc::clone(&held) as _, Arc::new(LocksOnWrite::default()), Limits::default()).await;
    anchored(&rig, "kept", format!("use {SECRET}")).await;
    held.arm();
    let mut call = rig.call(1, "fugue_memory_overview", "");
    // An overview opens the files of its entries after it read them.
    tokio::select! {
        answer = call.as_mut() => panic!("answered at once: {answer:?}"),
        () = held.entered.notified() => {}
    }
    rig.host.data.vault.lock();
    rig.host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    held.release.notify_one();
    let refused = call.await.unwrap_err();
    assert_eq!(refused.message(), "the result could not be released");
    // Nor are the instructions.
    held.arm();
    let mut told = Box::pin(rig.served.tools.instructions(rig.served.connection(1, Some(PID))));
    tokio::select! {
        answer = told.as_mut() => panic!("answered at once: {answer:?}"),
        () = held.entered.notified() => {}
    }
    rig.host.data.vault.lock();
    rig.host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    held.release.notify_one();
    assert_eq!(told.await.unwrap_err().message(), "the result could not be released");
    rig.stop().await;
}

/// Another call of the run closes its writes while the card of one is being made.
#[tokio::test(flavor = "multi_thread")]
async fn a_card_is_not_opened_once_the_writes_of_the_run_closed() {
    let held = Arc::new(Held::default());
    let rig = rig_with(Arc::clone(&held) as _, Arc::new(LocksOnWrite::default()), Limits::default()).await;
    rig.mode("ask").await;
    anchored(&rig, "kept", "body".to_owned()).await;
    let entry = rig.entries().await.remove(0);
    held.arm();
    let change = update(&entry, "changed");
    let mut call = rig.write(&change);
    // The card of a change reads the entry, whose files are opened.
    tokio::select! {
        answer = call.as_mut() => panic!("answered at once: {answer:?}"),
        () = held.entered.notified() => {}
    }
    for n in 0..3 {
        let mut leak = add(&format!("leak {n}"));
        leak["body"] = json!(SECRET);
        assert_eq!(text_of(&rig.run(&leak).await), (PROTECTED, true));
    }
    held.release.notify_one();
    let closed = "memory writes are closed for this session: too many entries held a protected value";
    assert_eq!(text_of(&rig.uncarded(call).await.unwrap()), (closed, true));
    assert!(rig.cards().is_empty());
    rig.stop().await;
}
