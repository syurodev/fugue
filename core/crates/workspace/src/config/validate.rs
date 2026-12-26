//! The values a file may hold.

use super::decode::{Layer, ListPair};
use super::glob;
use super::secret::contains_secret;
use super::table::invalid;
use super::types::Tier;
use crate::paths::{clean, expand_home};
use crate::{validate_root_name, Result};

const EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];
const VENDORS: &[&str] = &["claude", "codex", "agy"];
const EFFORT_MESSAGE: &str = "effort must be low, medium, high, xhigh, or max";

fn require(ok: bool, key: &str, message: &'static str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(invalid(key, message))
    }
}

fn one_of(value: Option<&str>, set: &[&str], key: &str, message: &'static str) -> Result<()> {
    require(value.is_none_or(|value| set.contains(&value)), key, message)
}

/// The bound and the characters of a workspace name; the empty name is left to the caller.
pub(crate) fn is_printable_name(name: &str) -> bool {
    name.len() <= 200 && !name.chars().any(|c| c.is_control() || c == '`')
}

pub(super) fn is_effort(effort: &str) -> bool {
    EFFORTS.contains(&effort)
}

/// Refuses a value that holds a secret, alone or as the value of its key.
pub(super) fn no_secret(key: &str, value: &str) -> Result<()> {
    let found = !value.is_empty() && (contains_secret(value) || contains_secret(&format!("{key} = {value}")));
    require(!found, key, "secret detected in a configuration value")
}

fn pair(pair: &ListPair, key: &str, item: impl Fn(&str, &str) -> Result<()>) -> Result<()> {
    let add_key = format!("{key}_add");
    require(pair.replace.is_none() || pair.add.is_none(), &add_key, "a list and its _add form cannot both be set")?;
    pair.replace.iter().flatten().try_for_each(|value| item(key, value))?;
    pair.add.iter().flatten().try_for_each(|value| item(&add_key, value))
}

fn entry(key: &str, value: &str) -> Result<()> {
    require(!value.trim().is_empty(), key, "empty entry")?;
    no_secret(key, value)
}

fn glob_entry(key: &str, value: &str) -> Result<()> {
    require(!value.trim().is_empty() && glob::is_valid(value), key, "empty or invalid pattern")?;
    no_secret(key, value)
}

fn env_name(key: &str, name: &str) -> Result<()> {
    let valid =
        !name.is_empty() && name.bytes().enumerate().all(|(i, b)| b.is_ascii_uppercase() || b == b'_' || (i > 0 && b.is_ascii_digit()));
    let denied = name.starts_with("AWS_")
        || name.ends_with("_KEY")
        || ["TOKEN", "SECRET", "PASSWORD", "PASSWD", "CREDENTIAL", "PRIVATE"].iter().any(|part| name.contains(part));
    require(valid && !denied, key, "invalid or denylisted environment variable name")
}

fn model_id(model: &str) -> bool {
    model.is_empty()
        || (model.len() <= 128 && !model.starts_with('-') && model.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:/@".contains(&b)))
}

fn path_field(key: &str, value: Option<&str>, home: &str) -> Result<()> {
    let Some(value) = value else {
        return Ok(());
    };
    no_secret(key, value)?;
    let path = expand_home(value.trim(), home);
    require(!path.is_empty(), key, "the path cannot be empty")?;
    require(path.starts_with('~') || (path.starts_with('/') && clean(&path) != "/"), key, "the path must be a non-root absolute path")
}

fn byte_size(key: &str, value: Option<&str>) -> Result<()> {
    let Some(value) = value else {
        return Ok(());
    };
    no_secret(key, value)?;
    let fields: Vec<&str> = value.split_whitespace().collect();
    let valid = fields.len() == 2
        && fields[0].parse::<i64>().is_ok_and(|n| n > 0)
        && ["B", "KB", "MB", "GB", "KiB", "MiB", "GiB"].contains(&fields[1]);
    require(valid, key, "invalid byte size")
}

fn range(key: &str, value: Option<i64>, min: i64, max: i64) -> Result<()> {
    require(value.is_none_or(|value| (min..=max).contains(&value)), key, "the value is out of range")
}

fn policy(layer: &Layer) -> Result<()> {
    let policy = &layer.policy;
    one_of(
        policy.approval_mode.as_deref(),
        &["plan", "ask", "auto", "full"],
        "policy.approval_mode",
        "approval_mode must be plan, ask, auto, or full",
    )?;
    one_of(
        policy.sandbox_profile.as_deref(),
        &["read-only", "workspace-write", "full-access"],
        "policy.sandbox_profile",
        "sandbox_profile must be read-only, workspace-write, or full-access",
    )?;
    let list = |replace: &Option<Vec<String>>, add: &Option<Vec<String>>| ListPair { replace: replace.clone(), add: add.clone() };
    pair(&list(&policy.shell_ask, &policy.shell_ask_add), "policy.shell_ask", entry)?;
    pair(&list(&policy.shell_allow, &policy.shell_allow_add), "policy.shell_allow", entry)?;
    for rule in policy.env_tags.iter().flatten() {
        require(!rule.pattern.trim().is_empty() && glob::is_valid(&rule.pattern), "policy.env_tags.match", "invalid pattern")?;
        require(validate_root_name(&rule.tag).is_ok(), "policy.env_tags.tag", "invalid tag")?;
        no_secret("policy.env_tags.match", &rule.pattern)?;
        no_secret("policy.env_tags.tag", &rule.tag)?;
    }
    one_of(
        policy.language_servers.as_deref(),
        &["ask", "allow", "deny"],
        "policy.language_servers",
        "language_servers must be ask, allow, or deny",
    )
}

fn roles(layer: &Layer) -> Result<()> {
    let roles = layer.roles.as_deref().unwrap_or_default();
    for (i, role) in roles.iter().enumerate() {
        require(validate_root_name(&role.name).is_ok(), "roles.name", "invalid role name")?;
        require(roles[..i].iter().all(|other| other.name != role.name), "roles.name", "duplicate role name")?;
        require(VENDORS.contains(&role.vendor.as_str()), "roles.vendor", "role vendor must be claude, codex, or agy")?;
        require(role.effort.is_empty() || is_effort(&role.effort), "roles.effort", EFFORT_MESSAGE)?;
        require(matches!(role.permission.as_str(), "read" | "write"), "roles.permission", "role permission must be read or write")?;
        no_secret("roles.description", &role.description)?;
        no_secret("roles.model", &role.model)?;
        require(model_id(&role.model), "roles.model", "invalid model identifier")?;
        role.checks.iter().try_for_each(|check| entry("roles.checks", check))?;
    }
    for (name, profile) in &layer.profiles {
        require(validate_root_name(name).is_ok(), &format!("profiles.{name}"), "invalid profile name")?;
        let at = |field: &str| format!("profiles.{name}.{field}");
        require(
            profile.vendor.is_empty() || VENDORS.contains(&profile.vendor.as_str()),
            &at("vendor"),
            "profile vendor must be claude, codex, or agy",
        )?;
        require(profile.effort.is_empty() || is_effort(&profile.effort), &at("effort"), EFFORT_MESSAGE)?;
        no_secret(&at("model"), &profile.model)?;
    }
    Ok(())
}

fn numbers(layer: &Layer) -> Result<()> {
    let teams = &layer.teams;
    range("teams.idle_detach_seconds", teams.idle_detach_seconds, 0, 86_400)?;
    range("teams.task_deadline_seconds", teams.task_deadline_seconds, 1, 7 * 86_400)?;
    range("teams.task_max_turns", teams.task_max_turns, 1, 1000)?;
    range("teams.silence_timeout_seconds", teams.silence_timeout_seconds, 0, 86_400)?;
    range("teams.team_deadline_seconds", teams.team_deadline_seconds, 1, 7 * 86_400)?;
    range("teams.team_max_agents", teams.team_max_agents, 1, 64)?;
    let prefix = layer.key_prefix.as_deref().is_none_or(|p| {
        p.len() <= 6
            && p.bytes().next().is_some_and(|b| b.is_ascii_uppercase())
            && p.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    });
    require(prefix, "tasks.key_prefix", "tasks.key_prefix must match [A-Z][A-Z0-9]{0,5}")
}

fn jira(layer: &Layer) -> Result<()> {
    let jira = &layer.jira;
    for site in jira.sites.iter().flatten() {
        // A bare host name: nothing a URL reads as anything else.
        let host = !site.is_empty()
            && !site.starts_with('.')
            && !site.ends_with('.')
            && site.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_');
        require(host, "workitems.jira.sites", "a site must be a bare host")?;
    }
    for project in jira.projects.iter().flatten() {
        let valid = (2..=10).contains(&project.len())
            && project.bytes().next().is_some_and(|b| b.is_ascii_uppercase())
            && project.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
        require(valid, "workitems.jira.projects", "a project must match [A-Z][A-Z0-9_]{1,9}")?;
    }
    require(jira.mine_jql.as_deref().is_none_or(|q| !q.trim().is_empty()), "workitems.jira.mine_jql", "mine_jql must not be empty")?;
    for tool in jira.mcp_tools.iter().flatten() {
        require(!tool.pattern.trim().is_empty(), "workitems.jira.mcp_tools.match", "match must not be empty")?;
        require(!tool.key_input.trim().is_empty(), "workitems.jira.mcp_tools.key_input", "key_input must not be empty")?;
    }
    Ok(())
}

fn host(layer: &Layer, home: &str) -> Result<()> {
    let host = &layer.host;
    // The resolver takes the text as written, so a blank around it is refused here.
    let dir = host.workspaces_dir.as_deref();
    require(dir.is_none_or(|dir| dir == dir.trim()), "host.workspaces_dir", "the path cannot begin or end with a blank")?;
    path_field("host.workspaces_dir", dir, home)?;
    byte_size("host.output_retention_total", host.output_retention_total.as_deref())?;
    byte_size("host.seen_versions_per_session", host.seen_versions_per_session.as_deref())?;
    byte_size("host.snapshot_disk", host.snapshot_disk.as_deref())?;
    range("host.per_account_sessions", host.per_account_sessions, 1, i64::MAX)?;
    range("host.max_sessions", host.max_sessions, 1, i64::MAX)?;
    range("host.heavy_commands", host.heavy_commands, 1, i64::MAX)?;
    range("host.heavy_slot_max_hold_seconds", host.heavy_slot_max_hold_seconds, 0, 86_400)?;
    range("host.prompt_pacing_min_seconds", host.prompt_pacing_min_seconds, 0, 300)?;
    range("host.prompt_pacing_max_seconds", host.prompt_pacing_max_seconds, 0, 300)?;
    let (low, high) = (host.prompt_pacing_min_seconds, host.prompt_pacing_max_seconds);
    require(
        (low.is_none() && high.is_none()) || low.unwrap_or(10) <= high.unwrap_or(15),
        "host.prompt_pacing_min_seconds",
        "prompt_pacing_min_seconds must not exceed prompt_pacing_max_seconds",
    )?;
    one_of(
        host.account_strategy.as_deref(),
        &["", "order", "best", "consumeFirst"],
        "host.account_strategy",
        "account_strategy must be order, best or consumeFirst",
    )?;
    for (vendor, ids) in &host.extra_accounts {
        let key = format!("host.extra_accounts.{vendor}");
        require(VENDORS.contains(&vendor.as_str()), &key, "unknown vendor")?;
        let valid = |id: &String| {
            !id.is_empty()
                && id.len() <= 64
                && id != "default"
                && !id.contains("..")
                && id.bytes().enumerate().all(|(i, b)| b.is_ascii_alphanumeric() || (i > 0 && b"._-".contains(&b)))
        };
        require(ids.iter().all(valid), &key, "invalid extra account ID")?;
    }
    Ok(())
}

/// The home of an extra account is a directory named for it, and a file system that ignores
/// letter case gives two such ids one directory, and so one sign-in. A stored file that holds
/// such ids still loads, so that the host starts: the accounts themselves are refused at use.
/// The Go host accepts them.
pub(super) fn accounts_apart(layer: &Layer) -> Result<()> {
    for (vendor, ids) in &layer.host.extra_accounts {
        let apart = |(at, id): (usize, &String)| ids[..at].iter().all(|other| other == id || !other.eq_ignore_ascii_case(id));
        require(
            ids.iter().enumerate().all(apart),
            &format!("host.extra_accounts.{vendor}"),
            "extra account IDs must differ in more than letter case",
        )?;
    }
    Ok(())
}

pub(super) fn validate(tier: Tier, layer: &Layer, home: &str) -> Result<()> {
    if tier == Tier::Session {
        require(layer.model.as_deref().is_none_or(|m| !m.trim().is_empty()), "model", "session model override cannot be empty")?;
        require(layer.effort.as_deref().is_none_or(is_effort), "effort", EFFORT_MESSAGE)?;
        return no_secret("model", layer.model.as_deref().unwrap_or_default());
    }
    let name = layer.name.as_deref().unwrap_or_default();
    // It is written into WORKSPACE.md, which a model reads.
    require(is_printable_name(name), "name", "a name has at most 200 printable characters and no '`'")?;
    no_secret("name", name)?;
    for root in layer.roots.iter().flatten() {
        no_secret("roots.name", &root.name)?;
        no_secret("roots.path", &root.path)?;
    }
    policy(layer)?;
    pair(&layer.env_keep, "env.keep", env_name)?;
    pair(&layer.env_override_allow, "env.override_allow", env_name)?;
    pair(&layer.redact_allow_keys, "redact.allow_keys", entry)?;
    pair(&layer.redact_allow_paths, "redact.allow_paths", glob_entry)?;
    pair(&layer.files_exclude, "files.exclude", entry)?;
    roles(layer)?;
    path_field("session.scratch_dir", layer.session.scratch_dir.as_deref(), home)?;
    numbers(layer)?;
    if tier == Tier::Global {
        require(
            layer.roles.iter().flatten().all(|role| role.permission == "read"),
            "roles.permission",
            "global roles may only have permission read",
        )?;
        jira(layer)?;
        host(layer, home)?;
    }
    Ok(())
}
