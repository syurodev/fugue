//! Strict JSON argument parsing for the agent database read tools.

use fugue_platform::errcode::Code;
use serde_json::{Map, Value};

use super::agent_format::{max_args_bytes, DB_CONNECTIONS_TOOL, DB_EXPLAIN_TOOL, DB_QUERY_TOOL, DB_SCHEMA_TOOL, DB_TEST_TOOL};
use super::history::{HistoryArgs, DB_HISTORY_TOOL, DEFAULT_HISTORY_LIMIT, MAX_HISTORY_LIMIT};
use super::AgentToolRefusal;

pub(super) fn parse_strict_object(raw: &[u8], tool: &str) -> Result<Map<String, Value>, AgentToolRefusal> {
    let known: &[&str] = match tool {
        DB_CONNECTIONS_TOOL => &[],
        DB_SCHEMA_TOOL => &["connection_id", "schema", "table", "filter", "ddl", "refresh"],
        DB_QUERY_TOOL | DB_EXPLAIN_TOOL => &["connection", "sql"],
        DB_TEST_TOOL => &["connection_id"],
        DB_HISTORY_TOOL => &["connection_id", "search", "limit", "scope"],
        _ => return Err(AgentToolRefusal { code: Code::NotFound, message: "the tool is not available".to_owned() }),
    };
    if raw.len() > max_args_bytes() {
        return Err(AgentToolRefusal { code: Code::InvalidArgument, message: "the tool arguments are too large".to_owned() });
    }
    let slice = if raw.is_empty() { b"{}" } else { raw };
    let val: Value = serde_json::from_slice(slice)
        .map_err(|_| AgentToolRefusal { code: Code::InvalidArgument, message: "the tool arguments are not valid JSON".to_owned() })?;
    let Value::Object(map) = val else {
        return Err(AgentToolRefusal { code: Code::InvalidArgument, message: "the tool arguments are not valid".to_owned() });
    };
    if !map.keys().all(|k| known.contains(&k.as_str())) {
        return Err(AgentToolRefusal { code: Code::InvalidArgument, message: "the tool arguments contain an unknown field".to_owned() });
    }
    Ok(map)
}

fn bad_schema() -> AgentToolRefusal {
    AgentToolRefusal { code: Code::InvalidArgument, message: "the tool arguments do not match the schema".to_owned() }
}

pub(super) fn required_str<'a>(map: &'a Map<String, Value>, key: &str) -> Result<&'a str, AgentToolRefusal> {
    match map.get(key) {
        Some(Value::String(s)) => Ok(s.as_str()),
        _ => Err(bad_schema()),
    }
}

pub(super) fn optional_str(map: &Map<String, Value>, key: &str) -> Result<Option<String>, AgentToolRefusal> {
    match map.get(key) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        _ => Err(bad_schema()),
    }
}

pub(super) fn optional_bool(map: &Map<String, Value>, key: &str) -> Result<bool, AgentToolRefusal> {
    match map.get(key) {
        None => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        _ => Err(bad_schema()),
    }
}

pub(super) fn parse_history_args(map: &Map<String, Value>) -> Result<HistoryArgs, AgentToolRefusal> {
    let connection_id = required_str(map, "connection_id")?.to_owned();
    let search = optional_str(map, "search")?.unwrap_or_default();
    let limit = match map.get("limit") {
        None => DEFAULT_HISTORY_LIMIT,
        Some(Value::Number(n)) => {
            let v = n.as_u64().ok_or_else(bad_schema)?;
            let v = usize::try_from(v).map_err(|_| bad_schema())?;
            if v == 0 || v > MAX_HISTORY_LIMIT {
                return Err(bad_schema());
            }
            v
        }
        _ => return Err(bad_schema()),
    };
    let scope_all = match map.get("scope") {
        None => false,
        Some(Value::String(s)) if s == "own" => false,
        Some(Value::String(s)) if s == "all" => true,
        _ => return Err(bad_schema()),
    };
    Ok(HistoryArgs { connection_id, search, limit, scope_all })
}
