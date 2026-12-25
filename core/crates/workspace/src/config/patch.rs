//! Field patches to `fugue.toml` that keep its comments and key order.

use toml::{Table, Value};

use super::locate;
use super::patch_scan;
use super::table::invalid;
use super::types::EnvTagRule;
use super::CONFIG_MAX_BYTES;
use crate::{validate_root_name, Result};

/// The value a patch sets.
#[derive(Clone)]
pub enum PatchValue {
    String(String),
    Bool(bool),
    Int(i64),
    Strings(Vec<String>),
    EnvTags(Vec<EnvTagRule>),
    /// A value no field takes, refused as a wrong type when the patch is applied.
    Unusable,
}

/// One field to set, or to delete when `value` is `None`.
#[derive(Clone)]
pub struct Patch {
    pub key: String,
    pub value: Option<PatchValue>,
}

const MAX_PATCHES: usize = 64;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    String,
    Bool,
    Int,
    Strings,
    EnvTags,
}

fn kind_of(key: &str) -> Option<Kind> {
    Some(match key {
        "name"
        | "policy.approval_mode"
        | "policy.language_servers"
        | "policy.sandbox_profile"
        | "session.scratch_dir"
        | "tasks.key_prefix" => Kind::String,
        "session.teams" | "session.teams_auto_approve" | "teams.approve_every_diff_step" => Kind::Bool,
        "teams.idle_detach_seconds"
        | "teams.task_deadline_seconds"
        | "teams.task_max_turns"
        | "teams.silence_timeout_seconds"
        | "teams.team_deadline_seconds"
        | "teams.team_max_agents" => Kind::Int,
        "policy.shell_ask"
        | "policy.shell_ask_add"
        | "policy.shell_allow"
        | "policy.shell_allow_add"
        | "env.keep"
        | "env.keep_add"
        | "env.override_allow"
        | "env.override_allow_add"
        | "redact.allow_keys"
        | "redact.allow_keys_add"
        | "redact.allow_paths"
        | "redact.allow_paths_add"
        | "files.exclude"
        | "files.exclude_add" => Kind::Strings,
        "policy.env_tags" => Kind::EnvTags,
        _ => match key.split('.').collect::<Vec<_>>()[..] {
            ["profiles", name, "vendor" | "model" | "effort"] if validate_root_name(name).is_ok() => Kind::String,
            _ => return None,
        },
    })
}

fn quoted(key: &str, text: &str) -> Result<String> {
    if text.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err(invalid(key, "expected a single-line string"));
    }
    Ok(format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"")))
}

/// The value as written in the file.
fn encode(key: &str, kind: Kind, value: &PatchValue) -> Result<String> {
    match (kind, value) {
        (Kind::String, PatchValue::String(text)) => quoted(key, text),
        (Kind::Bool, PatchValue::Bool(flag)) => Ok(flag.to_string()),
        (Kind::Int, PatchValue::Int(number)) => Ok(number.to_string()),
        (Kind::Strings, PatchValue::Strings(items)) => {
            let parts: Vec<String> = items.iter().map(|item| quoted(key, item)).collect::<Result<_>>()?;
            Ok(format!("[{}]", parts.join(", ")))
        }
        // A list of nothing is a list of either.
        (Kind::EnvTags, PatchValue::Strings(items)) if items.is_empty() => Ok("[]".to_owned()),
        (Kind::EnvTags, PatchValue::EnvTags(rules)) => {
            let parts: Vec<String> = rules
                .iter()
                .map(|rule| Ok(format!("{{ match = {}, tag = {} }}", quoted(key, &rule.pattern)?, quoted(key, &rule.tag)?)))
                .collect::<Result<_>>()?;
            Ok(format!("[{}]", parts.join(", ")))
        }
        _ => Err(invalid(key, "wrong value type")),
    }
}

/// What the patch means for the parsed document.
fn apply(table: &mut Table, path: &[&str], value: Option<Value>) {
    match path {
        [] => {}
        [last] => match value {
            Some(value) => drop(table.insert((*last).to_owned(), value)),
            None => drop(table.remove(*last)),
        },
        [head, rest @ ..] => {
            if value.is_some() && !table.contains_key(*head) {
                table.insert((*head).to_owned(), Value::Table(Table::new()));
            }
            if let Some(Value::Table(inner)) = table.get_mut(*head) {
                apply(inner, rest, value);
            }
        }
    }
}

/// Without the tables a delete left empty or a set did not need.
fn pruned(mut table: Table) -> Table {
    table.retain(|_, value| match value {
        Value::Table(inner) => {
            *inner = pruned(std::mem::take(inner));
            !inner.is_empty()
        }
        _ => true,
    });
    table
}

fn parse(raw: &str) -> Result<Table> {
    raw.parse().map_err(|_| locate::syntax(raw, invalid("", "invalid TOML syntax")))
}

/// Applies `patches` to `raw`. The result is refused unless it means exactly the old document with
/// those fields changed: a line-based edit can otherwise hit text inside a multi-line string.
pub fn patch_toml(raw: &[u8], patches: &[Patch]) -> Result<Vec<u8>> {
    if patches.is_empty() || patches.len() > MAX_PATCHES {
        return Err(invalid("", "config patch count must be between 1 and 64"));
    }
    if raw.len() > CONFIG_MAX_BYTES {
        return Err(invalid("", "the configuration file exceeds 1 MiB"));
    }
    let text = std::str::from_utf8(raw).map_err(|_| invalid("", "invalid TOML syntax"))?;
    let mut expected = parse(text)?;
    let mut lines: Vec<String> = match text {
        "" => Vec::new(),
        _ => {
            let unix = text.replace("\r\n", "\n");
            unix.strip_suffix('\n').unwrap_or(&unix).split('\n').map(str::to_owned).collect()
        }
    };
    for patch in patches {
        let key = patch.key.as_str();
        let kind = kind_of(key).ok_or_else(|| invalid(key, "unknown or unsupported configuration key"))?;
        let encoded = patch.value.as_ref().map(|value| encode(key, kind, value)).transpose()?;
        let value = encoded.as_ref().map(|encoded| parse(&format!("v = {encoded}")).map(|mut t| t.remove("v"))).transpose()?.flatten();
        apply(&mut expected, &key.split('.').collect::<Vec<_>>(), value);
        patch_scan::apply(&mut lines, key, encoded.as_deref());
    }
    let out = match lines.is_empty() {
        true => String::new(),
        false => lines.join("\n") + "\n",
    };
    if pruned(parse(&out)?) != pruned(expected) {
        return Err(invalid("", "the file cannot be patched in place"));
    }
    Ok(out.into_bytes())
}
