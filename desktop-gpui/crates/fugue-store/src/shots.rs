//! Sample states of the settings stores, for the screenshots of the Settings window. The values are made up and are
//! applied the way the link applies an answer, so the views draw what they draw for a real host. Compiled only with
//! the `shots` feature.

use fugue_hostlink::pb::workspace::{PolicyDiffEntry, Workspace as PbWorkspace};
use fugue_hostlink::{
    EffectiveConfig, EffectiveRow, LinkState, Preferences, PreferencesUpdate, Tier, Update, WorkspaceConfigUpdate, WorkspaceDetail,
    WorkspaceSummary,
};
use gpui::{App, Entity};

use crate::SessionStore;

const WORKSPACE_ID: &str = "ws-fugue";
const TOML: &str = "[agent]\nmodel = \"sonnet\"\neffort = \"medium\"\n\n[policy]\nsandbox = \"workspace-write\"\nnetwork = \"ask\"\n";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsScene {
    /// Preferences stored by this client, a connected host.
    Ready,
    /// A preferences document from a newer client: read-only.
    NewerDocument,
    /// A workspace with a pending policy change that is listed whole.
    PendingPolicy,
    /// A pending change with a value that was cut: only Reject is open.
    PendingPolicyCut,
    /// A stored configuration that does not load.
    ConfigError,
}

fn detail(scene: SettingsScene) -> Option<WorkspaceDetail> {
    let pending = matches!(scene, SettingsScene::PendingPolicy | SettingsScene::PendingPolicyCut);
    let cut = scene == SettingsScene::PendingPolicyCut;
    let diff = |key: &str, old: &str, new: &str| PolicyDiffEntry { key: key.into(), old_value: old.into(), new_value: new.into() };
    let new_network = if cut { format!("\"{}", "allow-all-hosts-".repeat(80)) } else { "\"allow\"".into() };
    let error = scene == SettingsScene::ConfigError;
    let workspace = PbWorkspace {
        id: WORKSPACE_ID.into(),
        name: "fugue-harness".into(),
        raw_toml: TOML.as_bytes().to_vec(),
        config_hash: "sample-hash".into(),
        config_revision: 4,
        pending_policy_confirmation: pending,
        policy_diff: if pending {
            vec![diff("policy.network", "\"ask\"", &new_network), diff("policy.sandbox", "\"workspace-write\"", "\"danger-full-access\"")]
        } else {
            Vec::new()
        },
        config_error_key: if error { "agent.effort".into() } else { String::new() },
        config_error_line: if error { 3 } else { 0 },
        config_error_column: if error { 10 } else { 0 },
        ..PbWorkspace::default()
    };
    // The sample is well formed; a conversion that failed would leave the pane without its detail, which the shot shows.
    WorkspaceDetail::try_from(workspace).ok()
}

fn effective() -> EffectiveConfig {
    let row = |key: &str, value: &str, tier| EffectiveRow { key: key.into(), value: value.into(), tier };
    EffectiveConfig {
        rows: vec![
            row("agent.effort", "\"medium\"", Tier::Workspace),
            row("agent.model", "\"sonnet\"", Tier::Workspace),
            row("approvals.timeout_seconds", "300", Tier::Default),
            row("policy.network", "\"ask\"", Tier::Workspace),
            row("policy.sandbox", "\"workspace-write\"", Tier::Workspace),
            row("ui.density", "\"comfortable\"", Tier::Global),
        ],
        truncated: false,
    }
}

/// Puts the stores of `store` into `scene`.
pub fn settings_scene(store: &Entity<SessionStore>, scene: SettingsScene, cx: &mut App) {
    let preferences = if scene == SettingsScene::NewerDocument {
        Preferences::decode(2, br#"{"schema_version": 9}"#)
    } else {
        Preferences::decode(3, br#"{"schema_version": 1, "theme_mode": "system"}"#)
    };
    let summary = WorkspaceSummary {
        id: WORKSPACE_ID.into(),
        name: "fugue-harness".into(),
        config_revision: 4,
        pending_policy_confirmation: matches!(scene, SettingsScene::PendingPolicy | SettingsScene::PendingPolicyCut),
        missing_roots: 0,
    };
    let mut updates = vec![
        Update::Link(LinkState::Connected { host_version: "0.9.0".into() }),
        Update::Preferences(PreferencesUpdate::Loaded { seq: 1, result: Ok(preferences) }),
        Update::WorkspaceConfig(WorkspaceConfigUpdate::Listed { seq: 1, result: Ok(vec![summary]) }),
        Update::WorkspaceConfig(WorkspaceConfigUpdate::Effective { seq: 1, workspace_id: WORKSPACE_ID.into(), result: Ok(effective()) }),
    ];
    if let Some(detail) = detail(scene) {
        updates.push(Update::WorkspaceConfig(WorkspaceConfigUpdate::Detail {
            seq: 1,
            workspace_id: WORKSPACE_ID.into(),
            result: Ok(Box::new(detail)),
        }));
    }
    for update in updates {
        store.update(cx, |store, cx| store.apply(update, cx));
    }
}
