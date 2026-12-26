//! The settings `GetEffectiveConfig` sends, against the list the desktop app's test reads. The app
//! matches each to the key its provenance names it by, so a new setting cannot fall out silently.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;

use fugue_workspace::config::{EffectiveConfig, Profile, SessionOverride, Tier};
use serde_json::Value;

use super::*;

const LIST: &str = include_str!("../../../../../../../desktop-gpui/crates/fugue-hostlink/testdata/effective_config_keys.tsv");

fn leaves(prefix: &str, value: &Value, out: &mut BTreeSet<String>) {
    match value {
        Value::Object(fields) if !fields.is_empty() => {
            for (name, value) in fields {
                let key = if prefix.is_empty() { name.clone() } else { format!("{prefix}.{name}") };
                leaves(&key, value, out);
            }
        }
        _ => {
            out.insert(prefix.to_owned());
        }
    }
}

/// The key of each listed setting to the key of its provenance.
fn listed() -> BTreeMap<&'static str, &'static str> {
    LIST.lines().filter_map(|line| line.split_once('\t')).collect()
}

#[test]
fn every_setting_sent_is_listed() {
    let mut config = EffectiveConfig::default();
    config.profiles.insert("night-run".to_owned(), Profile::default());
    config.host.extra_accounts.insert("claude".to_owned(), Vec::new());
    let mut sent = BTreeSet::new();
    leaves("", &super::super::effective::values(&config), &mut sent);
    let named: BTreeSet<String> = listed().keys().map(|&key| key.to_owned()).collect();
    assert_eq!(sent, named);
}

/// Every setting a `config.toml` may hold.
const GLOBAL: &str = r#"
[[roles]]
name = "reviewer"
vendor = "claude"
permission = "read"
[profiles.night-run]
vendor = "claude"
model = "opus"
effort = "high"
[session]
scratch_dir = "/tmp/fugue-keys"
teams = false
teams_auto_approve = true
[teams]
idle_detach_seconds = 1
task_deadline_seconds = 2
task_max_turns = 3
silence_timeout_seconds = 4
team_deadline_seconds = 5
team_max_agents = 6
approve_every_diff_step = true
[tasks]
key_prefix = "ABC"
[workitems.jira]
sites = ["jira.example"]
projects = ["ABC"]
mine_jql = "order by created"
fields = ["summary"]
mcp_tools = [{ match = "jira_get", key_input = "key" }]
[host]
workspaces_dir = "/tmp/fugue-keys-workspaces"
output_retention_total = "1 MiB"
seen_versions_per_session = "1 MiB"
snapshot_disk = "1 GiB"
per_account_sessions = 2
max_sessions = 3
heavy_commands = 1
heavy_slot_max_hold_seconds = 4
prompt_pacing_min_seconds = 1
prompt_pacing_max_seconds = 2
multi_account_enabled = true
multi_account_terms_accepted = true
account_strategy = "best"
vendor_trace = true
[host.extra_accounts]
claude = ["second"]
"#;

/// Every setting only a `fugue.toml` may hold.
const WORKSPACE: &str = r#"
[policy]
approval_mode = "ask"
sandbox_profile = "read-only"
language_servers = "deny"
shell_ask = ["rm *"]
shell_allow = ["ls"]
env_tags = [{ match = "*.prod", tag = "prod" }]
[env]
keep = ["LANG"]
override_allow = ["EDITOR"]
[redact]
allow_keys = ["build"]
allow_paths = ["docs/*"]
[files]
exclude = ["target"]
"#;

#[tokio::test]
async fn every_listed_setting_has_the_source_the_app_looks_it_up_by() {
    let fx = Fixture::new("keys");
    let caller = fx.connect(1);
    // `name` and `roots` are in the file of every workspace with a root.
    let created = fx.with_repo(caller).await;
    let global = fx.host.model.paths().fugue_home.join("config.toml");
    fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&global).unwrap().write_all(GLOBAL.as_bytes()).unwrap();
    let file = fx.config_path(&created.id);
    let text = fs::read_to_string(&file).unwrap();
    fs::write(&file, format!("{text}\n{WORKSPACE}")).unwrap();
    let waiting = fx.get(caller, &created.id).await.unwrap();
    fx.confirm(caller, &created.id, &waiting.config_hash).await.unwrap();

    let session = SessionOverride { model: "opus".to_owned(), effort: "max".to_owned() };
    let config = Arc::clone(&fx.host)
        .on_workspace(created.id, move |host, table, id| host.model.load(table, id, Some(&session)).unwrap().config)
        .await
        .unwrap();

    let listed = listed();
    let named: BTreeSet<&str> = listed.values().copied().filter(|&key| key != "-").collect();
    let unset: Vec<_> = named.iter().filter(|&&key| config.provenance.get(key).is_none_or(|tier| *tier == Tier::Default)).collect();
    assert!(unset.is_empty(), "no file or session is said to set {unset:?}");
    // A map is named as a whole too.
    let found = |key: &str| named.iter().any(|&path| path == key || path.strip_prefix(key).is_some_and(|rest| rest.starts_with('.')));
    let unlisted: Vec<_> = config.provenance.keys().filter(|key| !found(key)).collect();
    assert!(unlisted.is_empty(), "{unlisted:?}");
}
