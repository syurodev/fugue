//! `fugue_db_history` helpers: single-use host-held approval tickets, card specification with
//! visible control/bidi characters, and literal-replacing + masking formatter bounded to 32 KiB.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fugue_database::{Connection, HistoryEntry};
use fugue_interaction::{native_operation_key, Binding, Kind, Outcome, Spec};
use fugue_platform::errcode::Code;
use fugue_platform::ids::{OsRandom, Random};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::agent_format::envelope;
use super::AgentToolRefusal;

pub(crate) const DB_HISTORY_TOOL: &str = "fugue_db_history";
pub(crate) const DEFAULT_HISTORY_LIMIT: usize = 20;
pub(crate) const MAX_HISTORY_LIMIT: usize = 50;
pub(crate) const HISTORY_CARD_LIFETIME: Duration = Duration::from_secs(30 * 60);

pub(crate) const MSG_HISTORY_DENIED: &str = "the user denied reading the full query history of this connection";
pub(crate) const MSG_HISTORY_WITHDRAWN: &str = "the history approval was withdrawn before the user answered";
pub(crate) const MSG_HISTORY_EXPIRED: &str = "the history approval expired before the user answered";
pub(crate) const MSG_HISTORY_UNUSABLE: &str = "the history approval could not be used for this call";
pub(crate) const MSG_HISTORY_BLOCKED: &str =
    "another approval card is already waiting for this session; try again after the user answers it";
pub(crate) const MSG_HISTORY_ALREADY_WAITING: &str = "a full history approval card is already waiting for this run";
pub(crate) const MSG_HISTORY_CONN_CHANGED: &str = "the connection changed while waiting for approval; ask again";

/// Validated arguments of `fugue_db_history`.
#[derive(Clone, Debug)]
pub(crate) struct HistoryArgs {
    pub(crate) connection_id: String,
    pub(crate) search: String,
    pub(crate) limit: usize,
    pub(crate) scope_all: bool,
}

impl HistoryArgs {
    pub(crate) fn canonical_digest(&self) -> String {
        let canonical = json!({
            "connection_id": self.connection_id,
            "search": self.search,
            "limit": self.limit,
            "scope": if self.scope_all { "all" } else { "own" },
        })
        .to_string();
        let mut hex = String::with_capacity(64);
        for b in Sha256::digest(canonical.as_bytes()) {
            let _ = write!(hex, "{b:02x}");
        }
        hex
    }
}

/// Resolution recorded by the approval card watcher (never supplied by a model).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TicketState {
    Pending,
    Approved,
    Denied,
    Withdrawn,
    Expired,
    Blocked,
    Unusable,
}

/// Host-held single-use approval ticket bound to one session, exact args, and connection state.
#[derive(Clone)]
pub(crate) struct HistoryTicket {
    pub(crate) run_key: String,
    pub(crate) session_id: String,
    pub(crate) args: HistoryArgs,
    pub(crate) conn_id: String,
    pub(crate) conn_updated_at: SystemTime,
    pub(crate) conn_name: String,
    pub(crate) conn_host: String,
    pub(crate) conn_port: u16,
    pub(crate) conn_database: String,
    pub(crate) conn_env_label: String,
    pub(crate) conn_sensitive: Vec<String>,
    pub(crate) conn_global: bool,
    pub(crate) state: TicketState,
}

/// Tracks pending history approval cards (at most one per run) and single-use resolved tickets.
#[derive(Default)]
pub(crate) struct HistoryTicketStore {
    inner: Mutex<TicketStateInner>,
}

#[derive(Default)]
struct TicketStateInner {
    tickets: HashMap<String, HistoryTicket>,
    /// Maps `run_key -> ticket_id` so a stale ticket never clears a newer run's slot.
    pending_runs: HashMap<String, String>,
}

fn release_run(pending_runs: &mut HashMap<String, String>, run_key: &str, ticket_id: &str) {
    if pending_runs.get(run_key).map(String::as_str) == Some(ticket_id) {
        pending_runs.remove(run_key);
    }
}

fn new_ticket_id() -> Result<String, AgentToolRefusal> {
    let mut raw = [0u8; 32];
    OsRandom.fill(&mut raw).map_err(|_| AgentToolRefusal { code: Code::Internal, message: "allocate approval ticket".to_owned() })?;
    let mut hex = String::with_capacity(64);
    for b in raw {
        let _ = write!(hex, "{b:02x}");
    }
    Ok(hex)
}

impl HistoryTicketStore {
    /// Creates a pending single-use ticket for `(run_key, session_id, args, conn)`. Refuses if the
    /// run already has a pending history card.
    pub(crate) fn create_pending(
        &self,
        run_key: &str,
        session_id: &str,
        args: HistoryArgs,
        conn: &Connection,
    ) -> Result<String, AgentToolRefusal> {
        let ticket_id = new_ticket_id()?;
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.pending_runs.contains_key(run_key) {
            return Err(AgentToolRefusal { code: Code::DatabaseAgentRefused, message: MSG_HISTORY_ALREADY_WAITING.to_owned() });
        }
        guard.pending_runs.insert(run_key.to_owned(), ticket_id.clone());
        guard.tickets.insert(
            ticket_id.clone(),
            HistoryTicket {
                run_key: run_key.to_owned(),
                session_id: session_id.to_owned(),
                args,
                conn_id: conn.id.clone(),
                conn_updated_at: conn.updated_at,
                conn_name: conn.settings.name.clone(),
                conn_host: conn.settings.host.clone(),
                conn_port: conn.port,
                conn_database: conn.settings.database.clone(),
                conn_env_label: conn.settings.env_label.clone(),
                conn_sensitive: conn.settings.sensitive_columns.clone(),
                conn_global: conn.scope.kind == fugue_database::ScopeKind::Global,
                state: TicketState::Pending,
            },
        );
        Ok(ticket_id)
    }

    /// Marks the ticket with the card's outcome and releases the run's pending-card slot if owned.
    pub(crate) fn resolve(&self, ticket_id: &str, state: TicketState) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let rk = if let Some(t) = guard.tickets.get_mut(ticket_id) {
            if t.state == TicketState::Pending {
                t.state = state;
            }
            Some(t.run_key.clone())
        } else {
            None
        };
        if let Some(rk) = rk {
            release_run(&mut guard.pending_runs, &rk, ticket_id);
        }
    }

    /// Drops a pending ticket and releases its run slot if owned when the caller stops waiting.
    pub(crate) fn cancel_pending(&self, ticket_id: &str) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let rk = guard.tickets.get(ticket_id).filter(|t| t.state == TicketState::Pending).map(|t| t.run_key.clone());
        if let Some(rk) = rk {
            release_run(&mut guard.pending_runs, &rk, ticket_id);
            guard.tickets.remove(ticket_id);
        }
    }

    /// Unconditionally removes a ticket and releases its run slot if owned (used when a call is
    /// dropped before or after the card completes).
    pub(crate) fn drop_ticket(&self, ticket_id: &str) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(t) = guard.tickets.remove(ticket_id) {
            release_run(&mut guard.pending_runs, &t.run_key, ticket_id);
        }
    }

    /// Consumes a ticket exactly once. Returns `None` if unknown, still pending, or bound to a
    /// different session.
    pub(crate) fn consume(&self, ticket_id: &str, session_id: &str) -> Option<HistoryTicket> {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let t = guard.tickets.remove(ticket_id)?;
        release_run(&mut guard.pending_runs, &t.run_key, ticket_id);
        if t.state == TicketState::Pending || t.session_id != session_id {
            return None;
        }
        Some(t)
    }

    #[cfg(test)]
    pub(crate) fn ticket_count(&self) -> usize {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner).tickets.len()
    }

    #[cfg(test)]
    pub(crate) fn approved_count(&self) -> usize {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner).tickets.values().filter(|t| t.state == TicketState::Approved).count()
    }
}

/// Checks whether two connection records match on all fields relevant to history access and masking.
pub(crate) fn conn_snapshot_eq(a: &Connection, b: &Connection) -> bool {
    a.id == b.id
        && a.updated_at == b.updated_at
        && a.settings.name == b.settings.name
        && a.settings.host == b.settings.host
        && a.port == b.port
        && a.settings.database == b.settings.database
        && a.settings.env_label == b.settings.env_label
        && a.settings.sensitive_columns == b.settings.sensitive_columns
        && (a.scope.kind == fugue_database::ScopeKind::Global) == (b.scope.kind == fugue_database::ScopeKind::Global)
}

/// Checks whether a connection still matches the exact snapshot approved on the card.
pub(crate) fn connection_unchanged(ticket: &HistoryTicket, current: &Connection) -> bool {
    current.id == ticket.conn_id
        && current.updated_at == ticket.conn_updated_at
        && current.settings.name == ticket.conn_name
        && current.settings.host == ticket.conn_host
        && current.port == ticket.conn_port
        && current.settings.database == ticket.conn_database
        && current.settings.env_label == ticket.conn_env_label
        && current.settings.sensitive_columns == ticket.conn_sensitive
        && (current.scope.kind == fugue_database::ScopeKind::Global) == ticket.conn_global
}

/// Makes control characters and Unicode bidi/format characters visible as `\u{XXXX}`.
pub(crate) fn visible_control_bidi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let code = u32::from(c);
        let is_bidi_or_fmt = matches!(
            code,
            0x061C
                | 0x180E
                | 0x200B..=0x200F
                | 0x2028..=0x202E
                | 0x2060..=0x2064
                | 0x2066..=0x2069
                | 0xFEFF
                | 0xE0000..=0xE007F
        );
        if c == '\\' {
            out.push_str(r"\\");
        } else if c.is_control() || is_bidi_or_fmt {
            let _ = write!(out, "\\u{{{code:04X}}}");
        } else {
            out.push(c);
        }
    }
    out
}

/// Builds the one-time confirmation card for `fugue_db_history` with `scope: "all"`.
/// Offers `AllowedOnce` only (interaction always appends `Denied`; never `AllowedSession`).
pub(crate) fn build_history_card(
    invocation_id: String,
    session_id: &str,
    workspace_id: &str,
    conn: &Connection,
    args: &HistoryArgs,
    mask: &dyn Fn(&str) -> String,
) -> Result<Spec, AgentToolRefusal> {
    let name = visible_control_bidi(&mask(&conn.settings.name));
    let label = visible_control_bidi(&mask(&conn.settings.env_label));
    let search = visible_control_bidi(&mask(&args.search));
    let is_global = conn.scope.kind == fugue_database::ScopeKind::Global;
    let mut detail = format!(
        "Connection: {name}\nEnvironment: {label}\nSearch: {search}\nLimit: {}\n\n\
         The query statements in history may contain data.",
        args.limit
    );
    if is_global {
        detail.push_str("\nThis is a Global connection: its history may include statements from any workspace.");
    }
    let operation_id = native_operation_key(&invocation_id, &invocation_id, 1)
        .map_err(|_| AgentToolRefusal { code: Code::Internal, message: "key the history approval".to_owned() })?;
    let binding = Binding {
        session_id: session_id.to_owned(),
        workspace_id: workspace_id.to_owned(),
        invocation_id: invocation_id.clone(),
        attempt_id: invocation_id,
        check_generation: 1,
        tool_name: DB_HISTORY_TOOL.to_owned(),
        args_digest: args.canonical_digest(),
        ..Binding::default()
    };
    Ok(Spec {
        operation_id,
        kind: Kind::Confirm,
        summary: format!("Read full query history for \"{name}\""),
        detail,
        risk: "read".to_owned(),
        offers: vec![Outcome::AllowedOnce],
        binding,
        ..Spec::default()
    })
}

fn started_ms(at: SystemTime) -> i64 {
    at.duration_since(UNIX_EPOCH).ok().and_then(|d| i64::try_from(d.as_millis()).ok()).unwrap_or(0)
}

/// Formats already-redacted and masked history entries from `Database::list_history_agent` under
/// the DB-18 envelope, bounding the whole response to `max_bytes`.
pub(crate) fn format_history(entries: Vec<HistoryEntry>, role_note: Option<String>, max_bytes: usize) -> (String, Value) {
    let mut items = Vec::with_capacity(entries.len());
    for entry in entries {
        items.push(json!({
            "started_at_ms": started_ms(entry.started_at),
            "duration_ms": entry.duration_ms,
            "rows": entry.rows,
            "error_code": entry.error_code,
            "source": entry.source,
            "statement": entry.sql,
            "truncated": entry.sql_truncated,
            "redacted": entry.redacted,
        }));
    }
    let base = envelope(json!({
        "entries": [],
        "truncated": false,
        "role_note": role_note.as_deref().unwrap_or(""),
        "note": "Some entries were omitted to fit the 32 KiB limit. Narrow the result with \"search\" or a smaller \"limit\".",
    }))
    .0
    .len();
    let mut kept = Vec::new();
    let mut used = base;
    let mut cut_any = false;
    for item in items {
        let sep = usize::from(!kept.is_empty());
        let len = serde_json::to_vec(&item).map_or(usize::MAX, |b| b.len());
        if used.saturating_add(sep).saturating_add(len) <= max_bytes {
            used = used.saturating_add(sep + len);
            kept.push(item);
        } else {
            cut_any = true;
            break;
        }
    }
    let note = if cut_any {
        "Some entries were omitted to fit the 32 KiB limit. Narrow the result with \"search\" or a smaller \"limit\"."
    } else {
        ""
    };
    envelope(json!({
        "entries": kept,
        "truncated": cut_any,
        "role_note": role_note.unwrap_or_default(),
        "note": note,
    }))
}
