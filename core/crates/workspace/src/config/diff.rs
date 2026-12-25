//! The policy keys an edit made outside Fugue changes: each waits for the user's confirmation.

use super::types::{EffectiveConfig, Role};

/// One changed key, shown to the user.
#[derive(Clone, PartialEq, Eq)]
pub struct PolicyDiff {
    pub key: &'static str,
    pub old: String,
    pub new: String,
}

/// Quoted, so that two lists never read the same.
fn list(items: &[String]) -> String {
    format!("{items:?}")
}

/// Every text is quoted: two different catalogs never render the same.
fn roles(roles: &[Role]) -> String {
    let each: Vec<String> = roles
        .iter()
        .map(|r| {
            let checks: Vec<String> = r.checks.iter().map(|check| format!("{check:?}")).collect();
            format!(
                "{{name:{} vendor:{} model:{} effort:{} permission:{} lead:{} cross_review:{} checks:[{}] desc:{:?}}}",
                r.name,
                r.vendor,
                r.model,
                r.effort,
                r.permission,
                r.is_lead_eligible,
                r.cross_review,
                checks.join(", "),
                r.description
            )
        })
        .collect();
    format!("[{}]", each.join("; "))
}

fn values(config: &EffectiveConfig) -> [(&'static str, String); 16] {
    let tags: Vec<String> = config.policy.env_tags.iter().map(|t| format!("{{{:?} {}}}", t.pattern, t.tag)).collect();
    let roots: Vec<String> = config.roots.iter().map(|r| format!("{{{} {:?} {}}}", r.name, r.path, r.access)).collect();
    [
        ("policy.approval_mode", config.policy.approval_mode.clone()),
        ("policy.sandbox_profile", config.policy.sandbox_profile.clone()),
        ("policy.shell_ask", list(&config.policy.shell_ask)),
        ("policy.shell_allow", list(&config.policy.shell_allow)),
        ("policy.env_tags", format!("[{}]", tags.join(" "))),
        ("policy.language_servers", config.policy.language_servers.clone()),
        ("env.keep", list(&config.env_keep)),
        ("env.override_allow", list(&config.env_override_allow)),
        ("redact.allow_keys", list(&config.redact_allow_keys)),
        ("redact.allow_paths", list(&config.redact_allow_paths)),
        ("roots", format!("[{}]", roots.join(" "))),
        ("roles", roles(&config.roles)),
        ("session.teams", config.session.teams.to_string()),
        ("session.teams_auto_approve", config.session.teams_auto_approve.to_string()),
        ("teams.approve_every_diff_step", config.teams.approve_every_diff_step.to_string()),
        // Where a session may write; the Go host does not ask about it.
        ("session.scratch_dir", config.session.scratch_dir.clone()),
    ]
}

/// The changed keys. Values are compared before they are rendered, so that an entry holding the
/// separator of the rendering still counts.
pub(crate) fn diff_policy(accepted: &EffectiveConfig, candidate: &EffectiveConfig) -> Vec<PolicyDiff> {
    let same = |key: &str| match key {
        "policy.approval_mode" => accepted.policy.approval_mode == candidate.policy.approval_mode,
        "policy.sandbox_profile" => accepted.policy.sandbox_profile == candidate.policy.sandbox_profile,
        "policy.shell_ask" => accepted.policy.shell_ask == candidate.policy.shell_ask,
        "policy.shell_allow" => accepted.policy.shell_allow == candidate.policy.shell_allow,
        "policy.env_tags" => accepted.policy.env_tags == candidate.policy.env_tags,
        "policy.language_servers" => accepted.policy.language_servers == candidate.policy.language_servers,
        "env.keep" => accepted.env_keep == candidate.env_keep,
        "env.override_allow" => accepted.env_override_allow == candidate.env_override_allow,
        "redact.allow_keys" => accepted.redact_allow_keys == candidate.redact_allow_keys,
        "redact.allow_paths" => accepted.redact_allow_paths == candidate.redact_allow_paths,
        "roots" => accepted.roots == candidate.roots,
        "roles" => accepted.roles == candidate.roles,
        "session.teams" => accepted.session.teams == candidate.session.teams,
        "session.teams_auto_approve" => accepted.session.teams_auto_approve == candidate.session.teams_auto_approve,
        "teams.approve_every_diff_step" => accepted.teams.approve_every_diff_step == candidate.teams.approve_every_diff_step,
        _ => accepted.session.scratch_dir == candidate.session.scratch_dir,
    };
    values(accepted)
        .into_iter()
        .zip(values(candidate))
        .filter(|((key, _), _)| !same(key))
        .map(|((key, old), (_, new))| PolicyDiff { key, old, new })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_entry_with_a_separator_does_not_read_as_two() {
        assert_ne!(list(&["echo, printf".to_owned()]), list(&["echo".to_owned(), "printf".to_owned()]));
    }
}
