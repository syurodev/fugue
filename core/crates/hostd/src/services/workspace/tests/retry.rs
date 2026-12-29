//! What a retried patch answers when its first attempt had no answer to keep.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

use fugue_proto::generated::fugue::workspace::v1 as pb;

use super::{lock, Fixture};
use crate::services::workspace::lifecycle::CONFIG_MAX_BYTES;

#[tokio::test]
async fn a_retry_of_a_change_too_large_to_carry_does_not_answer_a_later_file() {
    let fx = Fixture::new("too-large");
    let caller = fx.connect(1);
    // Once with the change made whole, once with its last write refused.
    for (command, sealed) in [("c1", false), ("c2", true)] {
        let created = fx.create(caller).await;
        let file = fx.config_path(&created.id);
        let dir = file.parent().unwrap().to_owned();
        // A comment that leaves the file just under what the API carries: the patch takes it over.
        let small = fs::read(&file).unwrap();
        let mut full = [small.as_slice(), b"#"].concat();
        full.resize(CONFIG_MAX_BYTES - 2, b'x');
        full.push(b'\n');
        fs::write(&file, &full).unwrap();
        let read = fx.get(caller, &created.id).await.unwrap();
        let patch: pb::ConfigPatch = serde_json::from_value(serde_json::json!({
            "dottedKey": "policy.approval_mode", "op": "CONFIG_PATCH_OP_SET", "value": "ask"
        }))
        .unwrap();
        let request = pb::PatchWorkspaceConfigRequest {
            command_id: command.to_owned(),
            workspace_id: created.id.clone(),
            expected_hash: read.config_hash.clone(),
            patches: vec![patch],
            ..Default::default()
        };
        if sealed {
            fx.hang.seal(dir.clone());
        }
        assert!(Arc::clone(&fx.host).patch(caller, request.clone()).await.is_err());

        // The file fits again, as after a later change.
        fs::write(&file, &small).unwrap();
        let refused = Arc::clone(&fx.host).patch(caller, request).await.unwrap_err();
        assert_eq!(refused.message(), "workspace configuration exceeds 256 KiB", "sealed: {sealed}");
        // Or the fixture cannot remove what is in it.
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
}

#[tokio::test]
async fn what_a_connection_was_shown_goes_with_it() {
    let fx = Fixture::new("shown");
    let caller = fx.connect(1);
    let created = fx.create(caller).await;
    fx.edit(&created.id, "[policy]\napproval_mode = \"ask\"");
    let pending = fx.get(caller, &created.id).await.unwrap();
    assert!(!fx.host.shown(caller.conn, &created.id, &pending.config_hash).is_empty());

    fx.close(caller);
    assert!(fx.host.shown(caller.conn, &created.id, &pending.config_hash).is_empty());
    // An answer that is made after the connection closed is not remembered.
    let _ = fx.get(caller, &created.id).await;
    assert!(lock(&fx.host.shown).is_empty());
}
