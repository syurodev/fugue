//! The secret list as the slot shows it, ported from `groupSecrets` and `formatUpdated` in
//! `desktop/src/renderer/modules/vault/vaultHelpers.ts`. Names and metadata only; there is no value to group.

use chrono::{Local, TimeZone};
use fugue_store::{Secret, SecretScope};

/// One block of the list: the global secrets, or the current workspace's.
#[derive(Debug, PartialEq, Eq)]
pub struct SecretGroup {
    pub id: &'static str,
    pub title: String,
    pub secrets: Vec<Secret>,
}

/// Global secrets, then the current workspace's. Another workspace's secrets are not shown. Each block is
/// sorted by name.
pub fn group_secrets(secrets: &[Secret], workspace_id: &str, workspace_name: &str) -> Vec<SecretGroup> {
    let pick = |keep: &dyn Fn(&Secret) -> bool| {
        let mut own: Vec<Secret> = secrets.iter().filter(|s| keep(s)).cloned().collect();
        own.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.name.cmp(&b.name)));
        own
    };
    let mut groups = vec![SecretGroup { id: "global", title: "Global".into(), secrets: pick(&|s| s.scope == SecretScope::Global) }];
    if !workspace_id.is_empty() {
        let title = if workspace_name.is_empty() { "Current workspace".to_owned() } else { format!("Workspace · {workspace_name}") };
        groups.push(SecretGroup {
            id: "workspace",
            title,
            secrets: pick(&|s| s.scope == SecretScope::Workspace && s.scope_id == workspace_id),
        });
    }
    groups
}

/// "Dec 18, 2026, 10:30 AM" in the given zone; an em dash when the host sent no time.
pub fn format_updated_in<Tz: TimeZone>(ms: i64, zone: &Tz) -> String
where
    Tz::Offset: std::fmt::Display,
{
    if ms <= 0 {
        return "—".into();
    }
    zone.timestamp_millis_opt(ms).single().map_or_else(|| "—".into(), |t| t.format("%b %-d, %Y, %-I:%M %p").to_string())
}

pub fn format_updated(ms: i64) -> String {
    format_updated_in(ms, &Local)
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;

    fn secret(id: &str, name: &str, scope: SecretScope, scope_id: &str) -> Secret {
        Secret { secret_id: id.into(), name: name.into(), scope, scope_id: scope_id.into(), ..Default::default() }
    }

    #[test]
    fn global_first_then_the_current_workspace_each_sorted_by_name() {
        let all = [
            secret("1", "zeta", SecretScope::Global, ""),
            secret("2", "Alpha", SecretScope::Global, ""),
            secret("3", "db", SecretScope::Workspace, "w1"),
            secret("4", "other", SecretScope::Workspace, "w2"),
            secret("5", "api", SecretScope::Workspace, "w1"),
        ];
        let groups = group_secrets(&all, "w1", "fugue");
        assert_eq!(groups.iter().map(|g| g.id).collect::<Vec<_>>(), ["global", "workspace"]);
        assert_eq!(groups[0].secrets.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Alpha", "zeta"]);
        assert_eq!(groups[1].title, "Workspace · fugue");
        assert_eq!(groups[1].secrets.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["api", "db"]);
    }

    #[test]
    fn without_a_workspace_only_the_global_block_shows() {
        let all = [secret("1", "a", SecretScope::Workspace, "w1")];
        let groups = group_secrets(&all, "", "");
        assert_eq!(groups.len(), 1);
        assert!(groups[0].secrets.is_empty());
        assert_eq!(group_secrets(&all, "w1", "")[1].title, "Current workspace");
    }

    #[test]
    fn the_time_reads_like_electron_and_no_time_is_a_dash() {
        assert_eq!(format_updated_in(0, &Utc), "—");
        assert_eq!(format_updated_in(-5, &Utc), "—");
        assert_eq!(format_updated_in(1_797_589_800_000, &Utc), "Dec 18, 2026, 10:30 AM");
    }
}
