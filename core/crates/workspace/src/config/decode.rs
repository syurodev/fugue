//! The keys of one file. The global file has no `policy`, `env` or `redact`: it has no accepted
//! copy, so an edit of it must never widen what a workspace allows.

use std::collections::BTreeMap;

use super::locate;
use super::table::{invalid, Reader};
use super::types::{EnvTagRule, McpTool, Profile, Role, Tier};
use crate::{Result, Root};

#[derive(Default)]
pub(crate) struct RawPolicy {
    pub approval_mode: Option<String>,
    pub sandbox_profile: Option<String>,
    pub shell_ask: Option<Vec<String>>,
    pub shell_ask_add: Option<Vec<String>>,
    pub shell_allow: Option<Vec<String>>,
    pub shell_allow_add: Option<Vec<String>>,
    pub env_tags: Option<Vec<EnvTagRule>>,
    pub language_servers: Option<String>,
}

/// A list and its `_add` form; a tier sets at most one.
#[derive(Default)]
pub(crate) struct ListPair {
    pub replace: Option<Vec<String>>,
    pub add: Option<Vec<String>>,
}

#[derive(Default)]
pub(crate) struct RawSession {
    pub scratch_dir: Option<String>,
    pub teams: Option<bool>,
    pub teams_auto_approve: Option<bool>,
}

#[derive(Default)]
pub(crate) struct RawTeams {
    pub idle_detach_seconds: Option<i64>,
    pub task_deadline_seconds: Option<i64>,
    pub task_max_turns: Option<i64>,
    pub silence_timeout_seconds: Option<i64>,
    pub team_deadline_seconds: Option<i64>,
    pub team_max_agents: Option<i64>,
    pub approve_every_diff_step: Option<bool>,
}

#[derive(Default)]
pub(crate) struct RawJira {
    pub sites: Option<Vec<String>>,
    pub projects: Option<Vec<String>>,
    pub mine_jql: Option<String>,
    pub fields: Option<Vec<String>>,
    pub mcp_tools: Option<Vec<McpTool>>,
}

#[derive(Default)]
pub(crate) struct RawHost {
    pub workspaces_dir: Option<String>,
    pub output_retention_total: Option<String>,
    pub seen_versions_per_session: Option<String>,
    pub snapshot_disk: Option<String>,
    pub per_account_sessions: Option<i64>,
    pub max_sessions: Option<i64>,
    pub heavy_commands: Option<i64>,
    pub heavy_slot_max_hold_seconds: Option<i64>,
    pub prompt_pacing_min_seconds: Option<i64>,
    pub prompt_pacing_max_seconds: Option<i64>,
    pub multi_account_enabled: Option<bool>,
    pub multi_account_terms_accepted: Option<bool>,
    pub account_strategy: Option<String>,
    pub extra_accounts: BTreeMap<String, Vec<String>>,
    pub vendor_trace: Option<bool>,
}

/// One file as written.
#[derive(Default)]
pub(crate) struct Layer {
    pub name: Option<String>,
    pub roots: Option<Vec<Root>>,
    pub policy: RawPolicy,
    pub env_keep: ListPair,
    pub env_override_allow: ListPair,
    pub redact_allow_keys: ListPair,
    pub redact_allow_paths: ListPair,
    pub files_exclude: ListPair,
    pub roles: Option<Vec<Role>>,
    pub profiles: BTreeMap<String, Profile>,
    pub session: RawSession,
    pub teams: RawTeams,
    pub key_prefix: Option<String>,
    pub jira: RawJira,
    pub host: RawHost,
    /// The session file's own two keys.
    pub model: Option<String>,
    pub effort: Option<String>,
}

fn pair(reader: &mut Reader, key: &str) -> Result<ListPair> {
    Ok(ListPair { replace: reader.strings(key)?, add: reader.strings(&format!("{key}_add"))? })
}

fn root(r: &mut Reader) -> Result<Root> {
    Ok(Root { name: r.text("name")?, path: r.text("path")?, access: r.text("access")? })
}

fn role(r: &mut Reader) -> Result<Role> {
    Ok(Role {
        name: r.text("name")?,
        description: r.text("description")?,
        vendor: r.text("vendor")?,
        model: r.text("model")?,
        effort: r.text("effort")?,
        permission: r.text("permission")?,
        is_lead_eligible: r.boolean("is_lead_eligible")?.unwrap_or_default(),
        cross_review: r.boolean("cross_review")?.unwrap_or_default(),
        checks: r.strings("checks")?.unwrap_or_default(),
    })
}

fn policy(r: &mut Reader) -> Result<RawPolicy> {
    Ok(RawPolicy {
        approval_mode: r.string("approval_mode")?,
        sandbox_profile: r.string("sandbox_profile")?,
        shell_ask: r.strings("shell_ask")?,
        shell_ask_add: r.strings("shell_ask_add")?,
        shell_allow: r.strings("shell_allow")?,
        shell_allow_add: r.strings("shell_allow_add")?,
        env_tags: r.tables("env_tags", |t| Ok(EnvTagRule { pattern: t.text("match")?, tag: t.text("tag")? }))?,
        language_servers: r.string("language_servers")?,
    })
}

fn teams(r: &mut Reader) -> Result<RawTeams> {
    Ok(RawTeams {
        idle_detach_seconds: r.integer("idle_detach_seconds")?,
        task_deadline_seconds: r.integer("task_deadline_seconds")?,
        task_max_turns: r.integer("task_max_turns")?,
        silence_timeout_seconds: r.integer("silence_timeout_seconds")?,
        team_deadline_seconds: r.integer("team_deadline_seconds")?,
        team_max_agents: r.integer("team_max_agents")?,
        approve_every_diff_step: r.boolean("approve_every_diff_step")?,
    })
}

fn jira(r: &mut Reader) -> Result<RawJira> {
    Ok(RawJira {
        sites: r.strings("sites")?,
        projects: r.strings("projects")?,
        mine_jql: r.string("mine_jql")?,
        fields: r.strings("fields")?,
        mcp_tools: r.tables("mcp_tools", |t| Ok(McpTool { pattern: t.text("match")?, key_input: t.text("key_input")? }))?,
    })
}

fn host(r: &mut Reader) -> Result<RawHost> {
    let extra = r.table("extra_accounts", |t| {
        let mut out = BTreeMap::new();
        for vendor in t.keys() {
            let ids = t.strings(&vendor)?.unwrap_or_default();
            out.insert(vendor, ids);
        }
        Ok(out)
    })?;
    Ok(RawHost {
        workspaces_dir: r.string("workspaces_dir")?,
        output_retention_total: r.string("output_retention_total")?,
        seen_versions_per_session: r.string("seen_versions_per_session")?,
        snapshot_disk: r.string("snapshot_disk")?,
        per_account_sessions: r.integer("per_account_sessions")?,
        max_sessions: r.integer("max_sessions")?,
        heavy_commands: r.integer("heavy_commands")?,
        heavy_slot_max_hold_seconds: r.integer("heavy_slot_max_hold_seconds")?,
        prompt_pacing_min_seconds: r.integer("prompt_pacing_min_seconds")?,
        prompt_pacing_max_seconds: r.integer("prompt_pacing_max_seconds")?,
        multi_account_enabled: r.boolean("multi_account_enabled")?,
        multi_account_terms_accepted: r.boolean("multi_account_terms_accepted")?,
        account_strategy: r.string("account_strategy")?,
        extra_accounts: extra.unwrap_or_default(),
        vendor_trace: r.boolean("vendor_trace")?,
    })
}

fn profiles(r: &mut Reader) -> Result<BTreeMap<String, Profile>> {
    let mut out = BTreeMap::new();
    for name in r.keys() {
        let profile = r.table(&name, |p| Ok(Profile { vendor: p.text("vendor")?, model: p.text("model")?, effort: p.text("effort")? }))?;
        out.insert(name, profile.unwrap_or_default());
    }
    Ok(out)
}

pub(super) fn decode(tier: Tier, raw: &[u8]) -> Result<Layer> {
    let syntax = || invalid("", "invalid TOML syntax");
    let text = std::str::from_utf8(raw).map_err(|_| syntax())?;
    let table: toml::Table = text.parse().map_err(|_| locate::syntax(text, syntax()))?;
    layer(tier, table).map_err(|error| match error.unknown {
        true => locate::place_key(text, error),
        false => locate::place(text, error),
    })
}

fn layer(tier: Tier, table: toml::Table) -> Result<Layer> {
    let mut r = Reader::root(table);
    let mut layer = Layer::default();
    if tier == Tier::Session {
        layer.model = r.string("model")?;
        layer.effort = r.string("effort")?;
        r.finish()?;
        return Ok(layer);
    }
    layer.roles = r.tables("roles", role)?;
    layer.profiles = r.table("profiles", profiles)?.unwrap_or_default();
    layer.session = r
        .table("session", |s| {
            Ok(RawSession {
                scratch_dir: s.string("scratch_dir")?,
                teams: s.boolean("teams")?,
                teams_auto_approve: s.boolean("teams_auto_approve")?,
            })
        })?
        .unwrap_or_default();
    layer.teams = r.table("teams", teams)?.unwrap_or_default();
    layer.key_prefix = r.table("tasks", |t| t.string("key_prefix"))?.flatten();
    if tier == Tier::Global {
        layer.jira = r.table("workitems", |w| w.table("jira", jira))?.flatten().unwrap_or_default();
        layer.host = r.table("host", host)?.unwrap_or_default();
    } else {
        layer.name = r.string("name")?;
        layer.roots = r.tables("roots", root)?;
        layer.policy = r.table("policy", policy)?.unwrap_or_default();
        (layer.env_keep, layer.env_override_allow) =
            r.table("env", |e| Ok((pair(e, "keep")?, pair(e, "override_allow")?)))?.unwrap_or_default();
        (layer.redact_allow_keys, layer.redact_allow_paths) =
            r.table("redact", |e| Ok((pair(e, "allow_keys")?, pair(e, "allow_paths")?)))?.unwrap_or_default();
        layer.files_exclude = r.table("files", |f| pair(f, "exclude"))?.unwrap_or_default();
    }
    r.finish()?;
    Ok(layer)
}
