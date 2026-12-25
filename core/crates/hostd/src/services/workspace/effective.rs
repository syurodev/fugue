//! The merged configuration as `GetEffectiveConfig` sends it. The Go host sends its own struct
//! through `json.Marshal`, so the names are those of its fields, and a list it never made is
//! `null`.

use fugue_workspace::config::{EffectiveConfig, Tier};
use serde_json::{json, Value};

/// A list the Go host leaves unset until a file sets it.
fn set_by_a_file<T: serde::Serialize>(config: &EffectiveConfig, key: &str, list: &T) -> Value {
    match config.provenance.get(key) {
        Some(tier) if *tier > Tier::Default => json!(list),
        _ => Value::Null,
    }
}

fn jira(config: &EffectiveConfig) -> Value {
    let jira = &config.jira;
    let tools: Vec<Value> = jira.mcp_tools.iter().map(|tool| json!({ "Match": tool.pattern, "KeyInput": tool.key_input })).collect();
    json!({
        "Sites": set_by_a_file(config, "workitems.jira.sites", &jira.sites),
        "Projects": set_by_a_file(config, "workitems.jira.projects", &jira.projects),
        "MineJQL": jira.mine_jql,
        "Fields": set_by_a_file(config, "workitems.jira.fields", &jira.fields),
        "MCPTools": set_by_a_file(config, "workitems.jira.mcp_tools", &tools),
    })
}

pub(super) fn values(config: &EffectiveConfig) -> Value {
    let roots: Vec<Value> =
        config.roots.iter().map(|root| json!({ "name": root.name, "path": root.path, "access": root.access })).collect();
    let policy = &config.policy;
    let env_tags: Vec<Value> = policy.env_tags.iter().map(|rule| json!({ "Match": rule.pattern, "Tag": rule.tag })).collect();
    let roles: Vec<Value> = config
        .roles
        .iter()
        .map(|role| {
            json!({
                "Name": role.name,
                "Description": role.description,
                "Vendor": role.vendor,
                "Model": role.model,
                "Effort": role.effort,
                "Permission": role.permission,
                "IsLeadEligible": role.is_lead_eligible,
                "CrossReview": role.cross_review,
                "Checks": if role.checks.is_empty() { Value::Null } else { json!(role.checks) },
            })
        })
        .collect();
    let profiles: serde_json::Map<String, Value> = config
        .profiles
        .iter()
        .map(|(name, p)| (name.clone(), json!({ "Vendor": p.vendor, "Model": p.model, "Effort": p.effort })))
        .collect();
    let (session, teams, host) = (&config.session, &config.teams, &config.host);
    let extra_accounts = if host.extra_accounts.is_empty() { Value::Null } else { json!(host.extra_accounts) };
    json!({
        "Name": config.name,
        "Roots": roots,
        "Policy": {
            "ApprovalMode": policy.approval_mode,
            "SandboxProfile": policy.sandbox_profile,
            "ShellAsk": policy.shell_ask,
            "ShellAllow": policy.shell_allow,
            "EnvTags": env_tags,
            "LanguageServers": policy.language_servers,
        },
        "Env": { "Keep": config.env_keep, "KeepAdd": null, "OverrideAllow": config.env_override_allow, "OverrideAllowAdd": null },
        "Redact": { "AllowKeys": config.redact_allow_keys, "AllowPaths": config.redact_allow_paths },
        "Files": { "Exclude": config.files_exclude },
        "Roles": roles,
        "Profiles": profiles,
        "Session": {
            "ScratchDir": session.scratch_dir,
            "Model": session.model,
            "Effort": session.effort,
            "Teams": session.teams,
            "TeamsAutoApprove": session.teams_auto_approve,
        },
        "Teams": {
            "IdleDetachSeconds": teams.idle_detach_seconds,
            "TaskDeadlineSeconds": teams.task_deadline_seconds,
            "TaskMaxTurns": teams.task_max_turns,
            "SilenceTimeoutSeconds": teams.silence_timeout_seconds,
            "TeamDeadlineSeconds": teams.team_deadline_seconds,
            "TeamMaxAgents": teams.team_max_agents,
            "ApproveEveryDiffStep": teams.approve_every_diff_step,
        },
        "Tasks": { "KeyPrefix": config.tasks_key_prefix },
        "Workitems": { "Jira": jira(config) },
        "Host": {
            "WorkspacesDir": host.workspaces_dir,
            "OutputRetentionTotal": host.output_retention_total,
            "SeenVersionsPerSession": host.seen_versions_per_session,
            "SnapshotDisk": host.snapshot_disk,
            "PerAccountSessions": host.per_account_sessions,
            "MaxSessions": host.max_sessions,
            "HeavyCommands": host.heavy_commands,
            "HeavySlotMaxHoldSeconds": host.heavy_slot_max_hold_seconds,
            "PromptPacingMinSeconds": host.prompt_pacing_min_seconds,
            "PromptPacingMaxSeconds": host.prompt_pacing_max_seconds,
            "MultiAccountEnabled": host.multi_account_enabled,
            "MultiAccountTermsAccepted": host.multi_account_terms_accepted,
            "AccountStrategy": host.account_strategy,
            "ExtraAccounts": extra_accounts,
            "VendorTrace": host.vendor_trace,
        },
    })
}
