//! Tests of the mapping of a workspace from the wire: what is shown, what is refused and what is never printed.

use super::*;

const SECRET_LOOKING: &str = "token = \"hunter2\"\n";

fn wire() -> pb::Workspace {
    pb::Workspace {
        id: "w1".into(),
        name: "Main".into(),
        raw_toml: SECRET_LOOKING.as_bytes().to_vec(),
        config_hash: "h1".into(),
        config_revision: 5,
        ..Default::default()
    }
}

fn diff(key: &str) -> pb::PolicyDiffEntry {
    pb::PolicyDiffEntry { key: key.into(), old_value: "hunter2-old".into(), new_value: "hunter2-new".into() }
}

#[test]
fn a_plain_workspace_maps_with_its_text_and_hash_and_nothing_pending() {
    let detail = WorkspaceDetail::try_from(wire()).unwrap();
    assert_eq!((detail.id.as_str(), detail.name.as_str(), detail.config_hash.as_str(), detail.config_revision), ("w1", "Main", "h1", 5));
    assert_eq!(detail.raw_toml.as_str(), SECRET_LOOKING);
    assert!(detail.pending.is_none() && detail.config_error.is_none());
}

#[test]
fn a_pending_change_carries_the_hash_it_was_read_on_and_its_diff() {
    let w = pb::Workspace { pending_policy_confirmation: true, policy_diff: vec![diff("tools.shell")], ..wire() };
    let pending = WorkspaceDetail::try_from(w).unwrap().pending.unwrap();
    assert_eq!(pending.hash(), "h1");
    assert_eq!(pending.changes.len(), 1);
    assert_eq!((pending.changes[0].key.as_str(), pending.changes[0].new_value.as_str()), ("tools.shell", "hunter2-new"));
    assert!(!pending.truncated);
}

#[test]
fn a_pending_change_without_a_hash_cannot_be_decided_so_the_workspace_is_refused() {
    let w = pb::Workspace { pending_policy_confirmation: true, config_hash: String::new(), ..wire() };
    assert!(matches!(WorkspaceDetail::try_from(w), Err(LinkError::Protocol(_))));
}

#[test]
fn a_long_diff_is_cut_and_says_so() {
    let many = (0..MAX_POLICY_CHANGES + 5).map(|i| diff(&format!("k{i}"))).collect();
    let w = pb::Workspace { pending_policy_confirmation: true, policy_diff: many, ..wire() };
    let pending = WorkspaceDetail::try_from(w).unwrap().pending.unwrap();
    assert_eq!(pending.changes.len(), MAX_POLICY_CHANGES);
    assert!(pending.truncated);
}

#[test]
fn text_that_is_too_large_or_not_utf8_is_refused_and_one_at_the_cap_passes() {
    assert!(WorkspaceDetail::try_from(pb::Workspace { raw_toml: vec![b'a'; MAX_CONFIG_BYTES], ..wire() }).is_ok());
    assert!(matches!(
        WorkspaceDetail::try_from(pb::Workspace { raw_toml: vec![b'a'; MAX_CONFIG_BYTES + 1], ..wire() }),
        Err(LinkError::Protocol(_))
    ));
    assert!(matches!(WorkspaceDetail::try_from(pb::Workspace { raw_toml: vec![0xff, 0xfe], ..wire() }), Err(LinkError::Protocol(_))));
}

#[test]
fn a_config_error_is_a_key_and_a_place_and_negative_numbers_read_as_zero() {
    let w = pb::Workspace { config_error_key: "agent.model".into(), config_error_line: 4, config_error_column: -2, ..wire() };
    assert_eq!(WorkspaceDetail::try_from(w).unwrap().config_error, Some(ConfigError { key: "agent.model".into(), line: 4, column: 0 }));
    let by_line = pb::Workspace { config_error_line: 9, ..wire() };
    assert!(WorkspaceDetail::try_from(by_line).unwrap().config_error.is_some());
}

#[test]
fn an_issue_keeps_its_place_and_its_fixed_wording() {
    let issue = ConfigIssue::from(pb::ConfigIssue { key: "a.b".into(), line: 3, column: 7, message: "invalid configuration".into() });
    assert_eq!(issue, ConfigIssue { key: "a.b".into(), line: 3, column: 7, message: "invalid configuration".into() });
}

#[test]
fn nothing_that_holds_the_text_or_a_policy_value_prints_it() {
    let w = pb::Workspace { pending_policy_confirmation: true, policy_diff: vec![diff("tools.shell")], ..wire() };
    let shown = [
        format!("{w:?}"),
        format!("{:?}", w.policy_diff[0]),
        format!("{:?}", pb::GetWorkspaceResponse { workspace: Some(w.clone()) }),
        format!("{:?}", pb::UpdateWorkspaceConfigResponse { workspace: Some(w.clone()) }),
        format!("{:?}", pb::ConfirmWorkspaceConfigResponse { workspace: Some(w.clone()) }),
        format!("{:?}", pb::RejectWorkspaceConfigResponse { workspace: Some(w.clone()) }),
        format!("{:?}", pb::ValidateConfigRequest { id: "w1".into(), raw_toml: SECRET_LOOKING.into() }),
        format!("{:?}", pb::UpdateWorkspaceConfigRequest { id: "w1".into(), raw_toml: SECRET_LOOKING.into(), expected_hash: "h".into() }),
        format!("{:?}", pb::GetEffectiveConfigResponse { values: Some(prost_types::Struct::default()), provenance: Default::default() }),
        format!("{:?}", WorkspaceDetail::try_from(w).unwrap()),
    ];
    for text in shown {
        assert!(!text.contains("hunter2"), "{text}");
    }
}

#[test]
fn a_save_cap_leaves_room_for_the_ids_under_the_hosts_cap() {
    let request =
        pb::UpdateWorkspaceConfigRequest { id: "i".repeat(256), raw_toml: vec![b'a'; MAX_SAVE_BYTES], expected_hash: "h".repeat(128) };
    assert!(prost::Message::encoded_len(&request) <= MAX_CONFIG_BYTES);
}

fn pending(changes: Vec<pb::PolicyDiffEntry>) -> PendingPolicy {
    let w = pb::Workspace { pending_policy_confirmation: true, policy_diff: changes, ..wire() };
    WorkspaceDetail::try_from(w).unwrap().pending.unwrap()
}

#[test]
fn a_short_clean_change_is_fully_shown_and_so_confirmable() {
    let pending = pending(vec![diff("tools.shell")]);
    assert!(pending.fully_shown() && !pending.changes[0].clipped);
}

#[test]
fn a_value_over_the_bound_is_marked_clipped_in_its_text_and_in_its_flag() {
    let long = pb::PolicyDiffEntry { key: "k".into(), old_value: "a".into(), new_value: format!("{}rm -rf", "x".repeat(MAX_TEXT_BYTES)) };
    let pending = pending(vec![long]);
    let change = &pending.changes[0];
    assert!(change.clipped && !pending.fully_shown());
    assert!(change.new_value.ends_with("...") && change.new_value.len() <= MAX_TEXT_BYTES && !change.new_value.contains("rm -rf"));
    assert!(!change.old_value.ends_with("..."));
}

#[test]
fn a_cut_key_or_old_value_also_counts_as_clipped() {
    for entry in [
        pb::PolicyDiffEntry { key: "k".repeat(MAX_TEXT_BYTES + 1), ..Default::default() },
        pb::PolicyDiffEntry { old_value: "o".repeat(MAX_TEXT_BYTES + 1), ..Default::default() },
    ] {
        assert!(!pending(vec![entry]).fully_shown());
    }
}

#[test]
fn more_changes_than_are_kept_is_not_fully_shown() {
    let many = (0..MAX_POLICY_CHANGES + 1).map(|i| diff(&format!("k{i}"))).collect();
    assert!(!pending(many).fully_shown());
}

#[test]
fn a_pending_change_with_nothing_listed_is_not_fully_shown() {
    assert!(!pending(Vec::new()).fully_shown());
}

#[test]
fn control_and_bidi_characters_are_written_visibly_in_displayed_values() {
    let spoof = pb::PolicyDiffEntry {
        key: "a\u{202E}b".into(),
        old_value: "x\ny\u{7}".into(),
        new_value: "\u{2066}ok\u{2069}\u{200F}\u{85}".into(),
    };
    let change = pending(vec![spoof]).changes.remove(0);
    assert_eq!(change.key, "a\\u{202E}b");
    assert_eq!(change.old_value, "x\\u{A}y\\u{7}");
    assert_eq!(change.new_value, "\\u{2066}ok\\u{2069}\\u{200F}\\u{85}");
    assert!(!change.clipped);
}

#[test]
fn an_id_or_hash_that_does_not_fit_is_refused_and_one_at_the_bound_passes() {
    let at = "a".repeat(MAX_ID_BYTES);
    assert_eq!(WorkspaceDetail::try_from(pb::Workspace { id: at.clone(), config_hash: at.clone(), ..wire() }).unwrap().id, at);
    for w in [
        pb::Workspace { id: "a".repeat(MAX_ID_BYTES + 1), ..wire() },
        pb::Workspace { config_hash: "h".repeat(MAX_ID_BYTES + 1), ..wire() },
    ] {
        assert!(matches!(WorkspaceDetail::try_from(w), Err(LinkError::Protocol(_))));
    }
}
