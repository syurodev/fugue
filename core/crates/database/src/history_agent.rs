//! Agent history paging: transforms each entry into its shown form (engine check, literal and
//! double-quoted token replacement for other sessions' entries on sensitive connections, masking
//! before the 4 KiB cut) BEFORE matching `search`, and stops promptly on cancellation.

use fugue_platform::errcode::{Code, Error};
use fugue_sqlclassify::{redact_literals_with, Dialect};
use fugue_storage::db_error;
use fugue_storage::rusqlite::{params, Connection as Sqlite};
use fugue_vault::{State, Vault};
use tokio_util::sync::CancellationToken;

use crate::agent::{mask_agent_text, unescape_sql_backslash, unescape_sql_single, AgentTextMask, AGENT_MAX_CELL_BYTES};
use crate::history::{open_entry, prune, Cursor, HistoryEntry, HISTORY_PAGE, MAX_HISTORY_LIST};
use crate::records;
use crate::service::{locked, Database};
use crate::validate::lower;

const WITHHELD_ENGINE: &str = "-- statement withheld: engine mismatch or unknown";
const CANCELLED_MSG: &str = "the history read was cancelled";

/// Request for [`Database::list_history_agent`].
pub struct AgentHistoryReq<'a> {
    pub connection_id: &'a str,
    pub workspace_id: &'a str,
    pub caller_session_id: &'a str,
    pub scope_all: bool,
    pub has_sensitive_patterns: bool,
    pub search: &'a str,
    pub limit: usize,
    pub mask: Option<AgentTextMask>,
    pub cancel: CancellationToken,
}

fn cut_utf8(s: &str, limit: usize) -> (&str, bool) {
    if s.len() <= limit {
        return (s, false);
    }
    let mut end = limit;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    (&s[..end], true)
}

fn to_shown(mut entry: HistoryEntry, caller_session_id: &str, has_patterns: bool, mask: Option<&AgentTextMask>) -> HistoryEntry {
    let is_own = !caller_session_id.is_empty() && entry.session_id == caller_session_id;
    let (lit_text, lit_changed) = if has_patterns && !is_own {
        if entry.engine != "postgres" {
            (WITHHELD_ENGINE.to_owned(), true)
        } else {
            redact_literals_with(&entry.sql, Dialect::Postgres, !entry.error_code.is_empty())
        }
    } else {
        (entry.sql, false)
    };
    let mut masked = mask_agent_text(&lit_text, mask);
    let mut mask_changed = masked != lit_text;
    for unescape in [unescape_sql_single, unescape_sql_backslash] {
        if let Some(form) = unescape(&masked) {
            let re_masked = mask_agent_text(&form, mask);
            if re_masked != form {
                masked = re_masked;
                mask_changed = true;
            }
        }
    }
    let (cut, was_cut) = cut_utf8(&masked, AGENT_MAX_CELL_BYTES);
    entry.sql = cut.to_owned();
    entry.sql_truncated |= was_cut;
    entry.redacted |= lit_changed || mask_changed;
    entry
}

struct AgentPage {
    found: Vec<HistoryEntry>,
    damaged: bool,
    next: Option<Cursor>,
}

struct PageFilter<'a> {
    connection_id: &'a str,
    caller_session_id: &'a str,
    scope_all: bool,
    has_patterns: bool,
    needle: &'a str,
    mask: Option<&'a AgentTextMask>,
}

fn read_agent_page(conn: &Sqlite, vault: &Vault, f: &PageFilter<'_>, before: Option<Cursor>, wanted: usize) -> Result<AgentPage, Error> {
    let failed = |e| db_error("list database history", e);
    let sql = "SELECT history_id, started_at, sealed_body FROM database_history WHERE connection_id = ?1 \
               AND (?2 IS NULL OR (started_at, history_id) < (?2, ?3)) ORDER BY started_at DESC, history_id DESC LIMIT ?4";
    let (before_ms, before_id) = before.unzip();
    let mut statement = conn.prepare(sql).map_err(failed)?;
    let mut rows =
        statement.query(params![f.connection_id, before_ms, before_id, i64::try_from(HISTORY_PAGE).unwrap_or(i64::MAX)]).map_err(failed)?;
    let mut page = AgentPage { found: Vec::new(), damaged: false, next: None };
    let mut read = 0;
    while page.found.len() < wanted {
        let Some(row) = rows.next().map_err(failed)? else { break };
        let (id, started): (String, i64) = (row.get(0).map_err(failed)?, row.get(1).map_err(failed)?);
        let sealed: Vec<u8> = row.get(2).map_err(failed)?;
        read += 1;
        page.next = (read == HISTORY_PAGE).then(|| (started, id.clone()));
        match open_entry(vault, f.connection_id, id, started, &sealed) {
            Ok(entry) => {
                if !f.scope_all && (f.caller_session_id.is_empty() || entry.session_id != f.caller_session_id) {
                    continue;
                }
                let shown = to_shown(entry, f.caller_session_id, f.has_patterns, f.mask);
                if f.needle.is_empty() || lower(&shown.sql).contains(f.needle) {
                    page.found.push(shown);
                }
            }
            Err(_) if vault.snapshot().state == State::Unlocked => page.damaged = true,
            Err(error) => return Err(error),
        }
    }
    Ok(page)
}

impl Database {
    /// Lists history entries for an agent: transforms each entry to its shown form (including
    /// engine check, literal replacement, double-quoted replacement on failed entries, masking, and
    /// 4 KiB cut) BEFORE matching `search`, and checks `cancel` between pages.
    pub async fn list_history_agent(&self, req: AgentHistoryReq<'_>) -> Result<Vec<HistoryEntry>, Error> {
        if !req.scope_all && req.caller_session_id.is_empty() {
            return Err(Error::new(Code::InvalidArgument, "session id is required"));
        }
        let epoch = self.require_unlocked()?;
        let limit = if req.limit == 0 || req.limit > MAX_HISTORY_LIST { MAX_HISTORY_LIST } else { req.limit };
        let now = self.parts.clock.now();
        let (id, workspace_id, needle) = (req.connection_id.to_owned(), req.workspace_id.to_owned(), lower(req.search));
        let first = id.clone();
        self.db(move |conn| {
            records::load_visible(conn, &first, &workspace_id)?;
            prune(conn, &first, now)
        })
        .await?;
        let (mut found, mut damaged, mut before) = (Vec::new(), false, None);
        let caller_sid = req.caller_session_id.to_owned();
        while found.len() < limit {
            if req.cancel.is_cancelled() {
                return Err(Error::new(Code::DatabaseAgentRefused, CANCELLED_MSG));
            }
            let (vault, id, needle, caller_sid) = (self.parts.vault.clone(), id.clone(), needle.clone(), caller_sid.clone());
            let (scope_all, has_patterns, mask) = (req.scope_all, req.has_sensitive_patterns, req.mask.clone());
            let wanted = limit - found.len();
            let page = self
                .db(move |conn| {
                    let f = PageFilter {
                        connection_id: &id,
                        caller_session_id: &caller_sid,
                        scope_all,
                        has_patterns,
                        needle: &needle,
                        mask: mask.as_ref(),
                    };
                    read_agent_page(conn, &vault, &f, before, wanted)
                })
                .await?;
            found.extend(page.found);
            damaged |= page.damaged;
            let Some(next) = page.next else { break };
            before = Some(next);
        }
        if req.cancel.is_cancelled() {
            return Err(Error::new(Code::DatabaseAgentRefused, CANCELLED_MSG));
        }
        if damaged {
            self.parts.host.warn("open database history", Code::Internal);
        }
        self.parts.vault.with_unlocked(&epoch, || Ok(found)).map_err(|_| locked())
    }
}
