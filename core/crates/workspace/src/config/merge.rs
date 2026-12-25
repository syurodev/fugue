//! The four tiers into one configuration.

use super::decode::{Layer, ListPair};
use super::types::{EffectiveConfig, Host, Policy, Session, SessionOverride, Teams, Tier};
use crate::paths::{expand_home, Paths};

const DEFAULT_KEYS: &[&str] = &[
    "policy.approval_mode",
    "policy.sandbox_profile",
    "policy.shell_ask",
    "policy.shell_allow",
    "policy.env_tags",
    "policy.language_servers",
    "env.keep",
    "env.override_allow",
    "redact.allow_keys",
    "redact.allow_paths",
    "files.exclude",
    "roles",
    "profiles",
    "session.scratch_dir",
    "session.teams",
    "session.teams_auto_approve",
    "teams.idle_detach_seconds",
    "teams.task_deadline_seconds",
    "teams.task_max_turns",
    "teams.silence_timeout_seconds",
    "teams.team_deadline_seconds",
    "teams.team_max_agents",
    "teams.approve_every_diff_step",
    "tasks.key_prefix",
    "workitems.jira.sites",
    "workitems.jira.projects",
    "workitems.jira.mine_jql",
    "workitems.jira.fields",
    "workitems.jira.mcp_tools",
    "host.workspaces_dir",
    "host.output_retention_total",
    "host.seen_versions_per_session",
    "host.snapshot_disk",
    "host.per_account_sessions",
    "host.max_sessions",
    "host.heavy_commands",
    "host.heavy_slot_max_hold_seconds",
    "host.prompt_pacing_min_seconds",
    "host.prompt_pacing_max_seconds",
    "host.multi_account_enabled",
    "host.multi_account_terms_accepted",
    "host.account_strategy",
    "host.extra_accounts",
];

/// The embedded first tier; an empty `id` is no workspace.
pub(crate) fn default_config(paths: &Paths, id: &str) -> EffectiveConfig {
    let text = |path: std::path::PathBuf| path.to_string_lossy().into_owned();
    EffectiveConfig {
        policy: Policy {
            approval_mode: "auto".to_owned(),
            sandbox_profile: "workspace-write".to_owned(),
            language_servers: "ask".to_owned(),
            ..Policy::default()
        },
        session: Session {
            scratch_dir: if id.is_empty() { String::new() } else { text(paths.scratch_dir(id)) },
            teams: true,
            ..Session::default()
        },
        teams: Teams {
            idle_detach_seconds: 300,
            task_deadline_seconds: 3600,
            task_max_turns: 50,
            silence_timeout_seconds: 600,
            team_deadline_seconds: 14_400,
            team_max_agents: 12,
            approve_every_diff_step: false,
        },
        host: Host {
            workspaces_dir: text(paths.fugue_home.join("workspaces")),
            output_retention_total: "64 MiB".to_owned(),
            seen_versions_per_session: "8 MiB".to_owned(),
            snapshot_disk: "1 GiB".to_owned(),
            per_account_sessions: 6,
            heavy_slot_max_hold_seconds: 3600,
            prompt_pacing_min_seconds: 10,
            prompt_pacing_max_seconds: 15,
            account_strategy: "order".to_owned(),
            ..Host::default()
        },
        provenance: DEFAULT_KEYS.iter().map(|key| ((*key).to_owned(), Tier::Default)).collect(),
        ..EffectiveConfig::default()
    }
}

struct Merge {
    out: EffectiveConfig,
    tier: Tier,
}

impl Merge {
    fn from(&mut self, key: &str) {
        self.out.provenance.insert(key.to_owned(), self.tier);
    }
}

/// Sets `$field` from `$value` if the layer has it.
macro_rules! set {
    ($merge:ident, $key:literal, $($field:ident).+, $value:expr) => {
        if let Some(value) = $value.clone() {
            $merge.out.$($field).+ = value;
            $merge.from($key);
        }
    };
}

/// A replacing list wins over an appending one.
macro_rules! list {
    ($merge:ident, $key:literal, $($field:ident).+, $pair:expr) => {{
        let pair: &ListPair = $pair;
        if let Some(replace) = &pair.replace {
            $merge.out.$($field).+ = replace.clone();
            $merge.from($key);
        } else if let Some(add) = &pair.add {
            $merge.out.$($field).+.extend(add.iter().cloned());
            $merge.from($key);
        }
    }};
}

fn apply(m: &mut Merge, layer: &Layer, home: &str) {
    set!(m, "name", name, layer.name);
    set!(m, "roots", roots, layer.roots);
    let p = &layer.policy;
    set!(m, "policy.approval_mode", policy.approval_mode, p.approval_mode);
    set!(m, "policy.sandbox_profile", policy.sandbox_profile, p.sandbox_profile);
    set!(m, "policy.language_servers", policy.language_servers, p.language_servers);
    set!(m, "policy.env_tags", policy.env_tags, p.env_tags);
    list!(m, "policy.shell_ask", policy.shell_ask, &ListPair { replace: p.shell_ask.clone(), add: p.shell_ask_add.clone() });
    list!(m, "policy.shell_allow", policy.shell_allow, &ListPair { replace: p.shell_allow.clone(), add: p.shell_allow_add.clone() });
    list!(m, "env.keep", env_keep, &layer.env_keep);
    list!(m, "env.override_allow", env_override_allow, &layer.env_override_allow);
    list!(m, "redact.allow_keys", redact_allow_keys, &layer.redact_allow_keys);
    list!(m, "redact.allow_paths", redact_allow_paths, &layer.redact_allow_paths);
    list!(m, "files.exclude", files_exclude, &layer.files_exclude);
    if let Some(roles) = &layer.roles {
        for role in roles {
            match m.out.roles.iter_mut().find(|have| have.name == role.name) {
                Some(have) => *have = role.clone(),
                None => m.out.roles.push(role.clone()),
            }
        }
        m.from("roles");
    }
    for (name, profile) in &layer.profiles {
        let prefix = format!("profiles.{name}");
        m.from("profiles");
        m.from(&prefix);
        let mut current = m.out.profiles.remove(name).unwrap_or_default();
        for (field, value, target) in [
            ("vendor", &profile.vendor, &mut current.vendor),
            ("model", &profile.model, &mut current.model),
            ("effort", &profile.effort, &mut current.effort),
        ] {
            if !value.is_empty() {
                target.clone_from(value);
                m.from(&format!("{prefix}.{field}"));
            }
        }
        m.out.profiles.insert(name.clone(), current);
    }
    set!(m, "session.scratch_dir", session.scratch_dir, layer.session.scratch_dir.as_deref().map(|dir| expand_home(dir, home)));
    set!(m, "session.teams", session.teams, layer.session.teams);
    set!(m, "session.teams_auto_approve", session.teams_auto_approve, layer.session.teams_auto_approve);
    set!(m, "tasks.key_prefix", tasks_key_prefix, layer.key_prefix);
    apply_teams(m, layer);
}

fn apply_teams(m: &mut Merge, layer: &Layer) {
    let t = &layer.teams;
    set!(m, "teams.idle_detach_seconds", teams.idle_detach_seconds, t.idle_detach_seconds);
    set!(m, "teams.task_deadline_seconds", teams.task_deadline_seconds, t.task_deadline_seconds);
    set!(m, "teams.task_max_turns", teams.task_max_turns, t.task_max_turns);
    set!(m, "teams.silence_timeout_seconds", teams.silence_timeout_seconds, t.silence_timeout_seconds);
    set!(m, "teams.team_deadline_seconds", teams.team_deadline_seconds, t.team_deadline_seconds);
    set!(m, "teams.team_max_agents", teams.team_max_agents, t.team_max_agents);
    set!(m, "teams.approve_every_diff_step", teams.approve_every_diff_step, t.approve_every_diff_step);
}

fn apply_global(m: &mut Merge, layer: &Layer, home: &str) {
    let j = &layer.jira;
    set!(m, "workitems.jira.sites", jira.sites, j.sites);
    set!(m, "workitems.jira.projects", jira.projects, j.projects);
    set!(m, "workitems.jira.mine_jql", jira.mine_jql, j.mine_jql.as_deref().map(|q| q.trim().to_owned()));
    set!(m, "workitems.jira.fields", jira.fields, j.fields);
    set!(m, "workitems.jira.mcp_tools", jira.mcp_tools, j.mcp_tools);
    let h = &layer.host;
    set!(m, "host.workspaces_dir", host.workspaces_dir, h.workspaces_dir.as_deref().map(|dir| expand_home(dir, home)));
    set!(m, "host.output_retention_total", host.output_retention_total, h.output_retention_total);
    set!(m, "host.seen_versions_per_session", host.seen_versions_per_session, h.seen_versions_per_session);
    set!(m, "host.snapshot_disk", host.snapshot_disk, h.snapshot_disk);
    set!(m, "host.per_account_sessions", host.per_account_sessions, h.per_account_sessions);
    set!(m, "host.max_sessions", host.max_sessions, h.max_sessions);
    set!(m, "host.heavy_commands", host.heavy_commands, h.heavy_commands);
    set!(m, "host.heavy_slot_max_hold_seconds", host.heavy_slot_max_hold_seconds, h.heavy_slot_max_hold_seconds);
    set!(m, "host.prompt_pacing_min_seconds", host.prompt_pacing_min_seconds, h.prompt_pacing_min_seconds);
    set!(m, "host.prompt_pacing_max_seconds", host.prompt_pacing_max_seconds, h.prompt_pacing_max_seconds);
    set!(m, "host.multi_account_enabled", host.multi_account_enabled, h.multi_account_enabled);
    set!(m, "host.multi_account_terms_accepted", host.multi_account_terms_accepted, h.multi_account_terms_accepted);
    set!(m, "host.account_strategy", host.account_strategy, h.account_strategy);
    set!(m, "host.vendor_trace", host.vendor_trace, h.vendor_trace);
    if !h.extra_accounts.is_empty() {
        m.out.host.extra_accounts.clone_from(&h.extra_accounts);
        m.from("host.extra_accounts");
    }
}

/// Merges the global, workspace and session tiers over `base`.
pub(crate) fn merge(
    base: EffectiveConfig,
    global: Option<&Layer>,
    workspace: Option<&Layer>,
    session: Option<&SessionOverride>,
    home: &str,
) -> EffectiveConfig {
    let mut m = Merge { out: base, tier: Tier::Global };
    if let Some(layer) = global {
        apply(&mut m, layer, home);
        apply_global(&mut m, layer, home);
    }
    m.tier = Tier::Workspace;
    if let Some(layer) = workspace {
        apply(&mut m, layer, home);
    }
    m.tier = Tier::Session;
    if let Some(over) = session {
        if !over.model.is_empty() {
            m.out.session.model.clone_from(&over.model);
            m.from("session.model");
        }
        if !over.effort.is_empty() {
            m.out.session.effort.clone_from(&over.effort);
            m.from("session.effort");
        }
    }
    m.out
}
