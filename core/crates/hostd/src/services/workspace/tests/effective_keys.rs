//! The settings `GetEffectiveConfig` sends, against the list the desktop app's test reads. The app
//! matches each to the key its provenance names it by, so a new setting cannot fall out silently.

use std::collections::{BTreeMap, BTreeSet};

use fugue_workspace::config::{EffectiveConfig, Profile};
use serde_json::Value;

use super::*;

const LIST: &str = include_str!("../../../../../../../desktop-gpui/crates/fugue-hostlink/testdata/effective_config_keys.tsv");

fn leaves(prefix: &str, value: &Value, out: &mut BTreeSet<String>) {
    match value {
        Value::Object(fields) => {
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
    config.profiles.insert("Night_Run".to_owned(), Profile::default());
    config.host.extra_accounts.insert("claude".to_owned(), Vec::new());
    let mut sent = BTreeSet::new();
    leaves("", &super::super::effective::values(&config), &mut sent);
    let named: BTreeSet<String> = listed().keys().map(|&key| key.to_owned()).collect();
    assert_eq!(sent, named);
}

#[tokio::test]
async fn every_key_of_the_provenance_is_listed() {
    let fx = Fixture::new("keys");
    let caller = fx.connect(1);
    let created = fx.create(caller).await;
    let request = pb::GetEffectiveConfigRequest { id: created.id.clone(), ..Default::default() };
    let response = Arc::clone(&fx.host).effective(caller, request).await.unwrap();
    let named: BTreeSet<&str> = listed().values().copied().collect();
    // A map has one source for all of itself where no layer wrote into it: the client takes that.
    let found = |key: &str| named.iter().any(|&path| path == key || path.strip_prefix(key).is_some_and(|rest| rest.starts_with('.')));
    let unlisted: Vec<_> = response.provenance.keys().filter(|key| !found(key)).collect();
    assert!(unlisted.is_empty(), "{unlisted:?}");
}
