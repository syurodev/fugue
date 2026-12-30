//! What closes the memory writes of a run, what a card shows and refuses of the values, and what
//! ends a card.

use fugue_memory::Limits;
use fugue_secretstore::{Scope, SecretStore};
use serde_json::{json, Value};

use super::approvals::reply;
use super::session_checks::rig_with;
use super::session_fakes::{Held, LocksOnWrite};
use super::session_memory::{add, text_of, Rig, DENIED, WITHDRAWN};
use super::*;
use crate::services::vendor::ops::Message;

const PROTECTED: &str = "the memory entry holds a protected value";
const CLOSED: &str = "memory writes are closed for this session: too many entries held a protected value";
const DENIED_OUT: &str = "the user denied the last memory writes: no more are asked about until they send a message";

fn leak(label: &str) -> Value {
    let mut write = add(label);
    write["body"] = json!(format!("is it {SECRET}"));
    write
}

async fn say(rig: &Rig, command: &str, steer: bool) {
    let message = Message { session_id: rig.session.clone(), text: "go on".to_owned(), attachments: Vec::new(), files: Vec::new() };
    match steer {
        true => rig.host.service.steer_command(command, message).await.unwrap(),
        false => rig.host.service.send_command(command, message).await.unwrap(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn three_denials_in_a_row_close_the_writes_until_the_user_says_something() {
    let rig = Rig::asking().await;
    let deny = |n: u32| {
        let rig = &rig;
        async move { assert_eq!(text_of(&rig.asked(&add(&format!("no {n}")), "denied").await), (DENIED, true)) }
    };
    deny(1).await;
    deny(2).await;
    // An allowed write starts the count anew.
    assert!(!rig.asked(&add("yes"), "allowed_once").await.is_error);
    for n in 3..6 {
        deny(n).await;
    }
    assert_eq!(text_of(&rig.run(&add("again")).await), (DENIED_OUT, true));
    // Reads go on.
    assert!(!rig.uncarded(rig.call(1, "fugue_memory_overview", "")).await.unwrap().is_error);
    // A message, which starts a turn, and then one into the running turn.
    for (command, steer) in [("say-1", false), ("say-2", true)] {
        say(&rig, command, steer).await;
        for n in 0..3 {
            deny(n).await;
        }
        assert_eq!(text_of(&rig.run(&add("again")).await), (DENIED_OUT, true));
    }
    assert_eq!(rig.labels().await, ["yes"]);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_of_the_workspace_ends_a_waiting_card_and_counts_as_no_denial() {
    let rig = Rig::asking().await;
    for _ in 0..3 {
        let arguments = add("configured away");
        let mut call = rig.write(&arguments);
        let ticket = rig.card(&mut call).await;
        rig.served.approvals.invalidate_workspace("another");
        assert_eq!(rig.cards().len(), 1);
        rig.served.approvals.invalidate_workspace(&rig.host.data.workspace);
        assert_eq!(text_of(&rig.uncarded(call).await.unwrap()), (WITHDRAWN, true));
        rig.ended(&ticket).await;
    }
    assert!(!rig.asked(&add("next"), "allowed_once").await.is_error);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_denial_passes_the_users_words_on_masked_and_bounded() {
    let rig = Rig::asking().await;
    for (words, told) in [
        ("  not this one \n".to_owned(), format!("{DENIED}. The user said: not this one")),
        (format!("it is {SECRET}"), format!("{DENIED}. The user said: it is [secret:")),
        ("é".repeat(1500), format!("{DENIED}. The user said: {}", "é".repeat(512))),
        ("   ".to_owned(), DENIED.to_owned()),
    ] {
        let arguments = add("noted");
        let mut call = rig.write(&arguments);
        let ticket = rig.card(&mut call).await;
        let mut answer = reply(&ticket, &format!("{}-no", ticket.request_id), "denied", "");
        answer.text = words;
        rig.served.approvals.answer(answer).await.unwrap();
        let said = call.await.unwrap();
        assert!(said.is_error && said.text.starts_with(&told) && !said.text.contains(SECRET), "{}", said.text);
        assert!(said.text.len() <= told.len() + 64, "{}", said.text.len());
        // Three denials in a row would end the asking.
        assert!(!rig.asked(&add(&ticket.request_id), "allowed_once").await.is_error);
    }
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_mode_and_the_values_are_looked_at_again_after_the_card() {
    let rig = Rig::asking().await;
    let arguments = add("switched");
    let mut call = rig.write(&arguments);
    let ticket = rig.card(&mut call).await;
    rig.mode("plan").await;
    rig.answer(&ticket, "allowed_once").await.unwrap();
    assert_eq!(text_of(&call.await.unwrap()), ("refused by the session policy: plan_mode", true));

    // A value that the vault came to protect while the card waited.
    rig.mode("ask").await;
    let mut arguments = add("later");
    arguments["body"] = json!("the value is later-protected-value");
    let mut call = rig.write(&arguments);
    let ticket = rig.card(&mut call).await;
    let data = &rig.host.data;
    let secrets = SecretStore::new(Arc::clone(&data.store), data.vault.clone(), Arc::new(SystemClock), Arc::new(Sequence::new("late")));
    secrets.put(Scope::global(), "late", "", Secret::new(b"later-protected-value".to_vec())).await.unwrap();
    // As the host does after a secret changed.
    rig.host.transcripts.mask().reread().await.unwrap();
    rig.answer(&ticket, "allowed_once").await.unwrap();
    assert_eq!(text_of(&call.await.unwrap()), (PROTECTED, true));
    assert!(rig.labels().await.is_empty());
    rig.stop().await;
}

/// Each field of a write, the nested ones too, with a protected value in it. A run is asked about
/// three at most, so each three have a host of their own.
#[tokio::test(flavor = "multi_thread")]
async fn a_protected_value_is_refused_in_every_field() {
    let split = SECRET.replacen('-', "-\u{200b}", 1);
    let fields = ["label", "summary", "body", "split", "keywords", "root_name", "rel_path", "reason", "superseded_by"];
    for three in fields.chunks(3) {
        let rig = Rig::asking().await;
        let entry = rig.seed("kept", "s").await;
        for field in three {
            let mut write = add("new");
            match *field {
                "split" => write["body"] = json!(split),
                "keywords" => write["keywords"] = json!([SECRET]),
                "root_name" | "rel_path" => {
                    write["anchors"] = json!([{"root_name": "repo", "rel_path": "a"}]);
                    write["anchors"][0][*field] = json!(SECRET);
                }
                "reason" | "superseded_by" => {
                    write = json!({"op": "invalidate", "id": entry.id, "revision": 1, "reason": "wrong"});
                    write[*field] = json!(SECRET);
                }
                field => write[field] = json!(SECRET),
            }
            assert_eq!(text_of(&rig.run(&write).await), (PROTECTED, true), "{field}");
        }
        assert_eq!(rig.labels().await, ["kept"]);
        rig.stop().await;
    }
}

/// What a person stored may hold a protected value: the card of a change masks it everywhere.
#[tokio::test(flavor = "multi_thread")]
async fn the_card_masks_every_part_of_the_entry_it_changes() {
    let rig = Rig::asking().await;
    let mut entry = rig.seed("kept", "s").await;
    let content = fugue_memory::AddInput {
        workspace_id: entry.workspace_id.clone(),
        kind: Some(fugue_memory::Kind::Note),
        label: format!("l {SECRET}"),
        summary: format!("s {SECRET}"),
        body: format!("b {SECRET}"),
        keywords: vec![SECRET.to_owned()],
        anchors: vec![fugue_memory::AnchorInput { root_name: SECRET.to_owned(), rel_path: format!("p/{SECRET}") }],
        author: fugue_memory::Author::User,
        provenance: fugue_memory::Provenance { principal: "app".to_owned(), ..Default::default() },
    };
    let input = fugue_memory::UpdateInput { id: entry.id.clone(), expected_revision: 1, content };
    entry = rig.memory.update(input).await.unwrap();
    let invalidate = json!({"op": "invalidate", "id": entry.id, "revision": entry.revision, "reason": "wrong"});
    let mut call = rig.write(&invalidate);
    let ticket = rig.card(&mut call).await;
    let detail = &ticket.request.detail;
    assert!(!detail.contains(SECRET) && detail.matches("[secret:").count() == 6, "{detail}");
    rig.answer(&ticket, "allowed_once").await.unwrap();
    assert!(!call.await.unwrap().is_error);

    // And an update of an invalidated one says it becomes valid again.
    let entry = rig.entries().await.remove(0);
    let change = json!({"op": "update", "id": entry.id, "revision": entry.revision, "kind": "note", "label": "back", "summary": "back"});
    let mut call = rig.write(&change);
    let ticket = rig.card(&mut call).await;
    let shown: Value = serde_json::from_str(&ticket.request.detail).unwrap();
    assert_eq!(shown["current"]["validity"], "invalid");
    assert_eq!(shown["becomes"]["validity"], "valid");
    assert_eq!(shown["removed"], json!(["keywords", "anchors", "body"]));
    drop(call);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_few_protected_values_close_the_writes_of_the_run() {
    let rig = Rig::asking().await;
    // An entry that is not there is refused before the values are looked at: nothing to learn.
    for _ in 0..4 {
        let guess = json!({"op": "invalidate", "id": "none", "revision": 1, "reason": SECRET});
        assert_eq!(text_of(&rig.run(&guess).await), ("workspace memory entry not found", true));
    }
    for n in 0..3 {
        assert_eq!(text_of(&rig.run(&leak(&n.to_string())).await), (PROTECTED, true));
    }
    rig.mode("full").await;
    for write in [add("clean"), leak("more")] {
        assert_eq!(text_of(&rig.run(&write).await), (CLOSED, true));
    }
    assert!(!rig.uncarded(rig.call(1, "fugue_memory_overview", "")).await.unwrap().is_error);
    let log = rig.host.log();
    let line = format!("memory writes closed after writes with a protected value session_id={}", rig.session);
    assert!(log.contains(&line) && !log.contains(SECRET), "{log}");
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_protected_value_counts_as_a_write_of_the_hour() {
    let limits = Limits { writes_per_session_hour: 3, ..Limits::default() };
    let rig = rig_with(Arc::new(Held::default()), Arc::new(LocksOnWrite::default()), limits).await;
    assert!(!rig.run(&add("one")).await.is_error);
    for n in 0..2 {
        assert_eq!(text_of(&rig.run(&leak(&n.to_string())).await), (PROTECTED, true));
    }
    let over = "workspace memory write rate limit exceeded for this session";
    for write in [add("two"), leak("third")] {
        assert_eq!(text_of(&rig.run(&write).await), (over, true));
    }
    assert_eq!(rig.labels().await, ["one"]);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_store_refuses_opens_no_card() {
    let rig = Rig::asking().await;
    rig.seed("taken", "s").await;
    let mut long = add("long");
    long["body"] = json!("x".repeat(9 << 10));
    let mut unnamed = add("unnamed");
    unnamed["anchors"] = json!([{"root_name": "repo"}]);
    let mut blank = add("blank");
    blank["summary"] = json!("");
    for (write, refusal) in [
        (add("taken"), "label"),
        (long, "size limit"),
        (unnamed, "anchor root_name and rel_path are required"),
        (blank, "summary is required"),
        (json!({"op": "invalidate", "id": "x", "revision": 1}), "reason is required"),
        (json!({"op": "update", "id": "x"}), "expected_revision"),
    ] {
        let answer = rig.run(&write).await;
        assert!(answer.is_error && answer.text.contains(refusal), "{}", answer.text);
    }
    assert_eq!(rig.labels().await, ["taken"]);
    rig.stop().await;
}
