//! A write the store refuses: the agent is told what it got wrong, and the store keeps what it
//! had.

use serde_json::json;

use super::session_memory::{add, text_of, Rig};

#[tokio::test(flavor = "multi_thread")]
async fn a_write_the_store_refuses_is_answered_to_the_agent() {
    let rig = Rig::open().await;
    rig.run(&add("twice")).await;
    let exists = "a valid memory entry with this label already exists in the workspace";
    assert_eq!(text_of(&rig.run(&add("twice")).await), (exists, true));
    let unsummed = json!({"op": "add", "kind": "note", "label": "no summary"});
    assert_eq!(text_of(&rig.run(&unsummed).await), ("memory summary is required", true));
    assert_eq!(rig.labels().await, ["twice"]);
    rig.stop().await;
}
