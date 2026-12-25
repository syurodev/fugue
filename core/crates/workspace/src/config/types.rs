//! The merged configuration.

use std::collections::BTreeMap;

use crate::Root;

/// A configuration layer, lowest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Default = 1,
    Global = 2,
    Workspace = 3,
    Session = 4,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct EnvTagRule {
    pub pattern: String,
    pub tag: String,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Policy {
    pub approval_mode: String,
    pub sandbox_profile: String,
    pub shell_ask: Vec<String>,
    pub shell_allow: Vec<String>,
    pub env_tags: Vec<EnvTagRule>,
    /// `ask`, `allow` or `deny`: whether language servers may run.
    pub language_servers: String,
}

/// A role of the team catalog. Kept so that a file with roles reads; teams are not ported.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Role {
    pub name: String,
    pub description: String,
    pub vendor: String,
    pub model: String,
    pub effort: String,
    pub permission: String,
    pub is_lead_eligible: bool,
    pub cross_review: bool,
    pub checks: Vec<String>,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Profile {
    pub vendor: String,
    pub model: String,
    pub effort: String,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Session {
    pub scratch_dir: String,
    pub model: String,
    pub effort: String,
    pub teams: bool,
    pub teams_auto_approve: bool,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Teams {
    pub idle_detach_seconds: i64,
    pub task_deadline_seconds: i64,
    pub task_max_turns: i64,
    pub silence_timeout_seconds: i64,
    pub team_deadline_seconds: i64,
    pub team_max_agents: i64,
    pub approve_every_diff_step: bool,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct McpTool {
    pub pattern: String,
    pub key_input: String,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Jira {
    pub sites: Vec<String>,
    pub projects: Vec<String>,
    pub mine_jql: String,
    pub fields: Vec<String>,
    pub mcp_tools: Vec<McpTool>,
}

/// Host-wide settings, from `config.toml` only.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Host {
    pub workspaces_dir: String,
    pub output_retention_total: String,
    pub seen_versions_per_session: String,
    pub snapshot_disk: String,
    pub per_account_sessions: i64,
    pub max_sessions: i64,
    pub heavy_commands: i64,
    pub heavy_slot_max_hold_seconds: i64,
    pub prompt_pacing_min_seconds: i64,
    pub prompt_pacing_max_seconds: i64,
    pub multi_account_enabled: bool,
    pub multi_account_terms_accepted: bool,
    pub account_strategy: String,
    pub extra_accounts: BTreeMap<String, Vec<String>>,
    pub vendor_trace: bool,
}

/// The four tiers merged, with the tier each key came from. It has no `Debug`: it holds paths and
/// command lines.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct EffectiveConfig {
    pub name: String,
    pub roots: Vec<Root>,
    pub policy: Policy,
    pub env_keep: Vec<String>,
    pub env_override_allow: Vec<String>,
    pub redact_allow_keys: Vec<String>,
    pub redact_allow_paths: Vec<String>,
    pub files_exclude: Vec<String>,
    pub roles: Vec<Role>,
    pub profiles: BTreeMap<String, Profile>,
    pub session: Session,
    pub teams: Teams,
    pub tasks_key_prefix: String,
    pub jira: Jira,
    pub host: Host,
    pub provenance: BTreeMap<String, Tier>,
}

/// The model and effort one session overrides.
#[derive(Clone, Default)]
pub struct SessionOverride {
    pub model: String,
    pub effort: String,
}
