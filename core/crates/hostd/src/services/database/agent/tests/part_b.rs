//! Unit tests on `DbAgentTools` for FUG-731 part B: `fugue_db_schema`, `fugue_db_test`,
//! `fugue_db_history` (strict args, MySQL refusal, truncation hints, forged/replayed/wrong-session
//! tickets, denied/withdrawn/expired fixed text, connection-changed check, literal replacement,
//! mask-before-4KiB-cut, visible control/bidi and Global notice on card).

use std::time::{Duration, UNIX_EPOCH};

use fugue_database::{
    AgentHistoryReq, AgentSchemaData, AgentSchemaResult, AgentTestResult, AgentTestStep, Column, Ddl, Draft, Engine, HistoryEntry, Ident,
    Index, Object, ObjectKind, ObjectList, Run, SaveInput, ScopeKind, TableDescription, Warning, WARN_TRUNCATED,
};
use fugue_interaction::{Kind, Outcome};
use fugue_platform::errcode::Code;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use super::super::agent_format::{DB_SCHEMA_TOOL, DB_TEST_TOOL};
use super::super::history::{
    build_history_card, format_history, visible_control_bidi, HistoryArgs, TicketState, DB_HISTORY_TOOL, MSG_HISTORY_BLOCKED,
};
use super::super::schema_format::{format_schema, format_test};
use super::{caller, rig, save_draft};

#[path = "part_b_round2.rs"]
mod round2;

fn conn_draft(name: &str, ws: &str, scope: ScopeKind, engine: Engine) -> Draft {
    let mut d = save_draft(name, scope, if scope == ScopeKind::Global { "" } else { ws });
    d.engine = Some(engine);
    d
}

fn history_entry(session_id: &str, sql: &str, truncated: bool, redacted: bool) -> HistoryEntry {
    HistoryEntry {
        id: "h1".to_owned(),
        connection_id: "c1".to_owned(),
        engine: "postgres".to_owned(),
        sql: sql.to_owned(),
        sql_truncated: truncated,
        redacted,
        started_at: UNIX_EPOCH + Duration::from_secs(1_800_000_000),
        duration_ms: 12,
        rows: 1,
        error_code: String::new(),
        source: "agent".to_owned(),
        session_id: session_id.to_owned(),
    }
}

#[tokio::test]
async fn strict_args_and_mysql_refusal_for_part_b_tools() {
    let r = rig("partb-args").await;
    let pg =
        r.db.save(SaveInput { draft: conn_draft("pg-b", "w1", ScopeKind::Workspace, Engine::Postgres), ..Default::default() })
            .await
            .unwrap();
    let my =
        r.db.save(SaveInput { draft: conn_draft("my-b", "w1", ScopeKind::Workspace, Engine::MySql), ..Default::default() }).await.unwrap();
    let c = caller("s1", "w1", "");

    // Unknown/forbidden arguments refused.
    for (tool, bad) in [
        (DB_SCHEMA_TOOL, json!({ "connection_id": pg.id, "database": "other" })),
        (DB_SCHEMA_TOOL, json!({ "connection_id": pg.id, "table": "users" })),
        (DB_TEST_TOOL, json!({ "connection_id": pg.id, "host": "evil.example" })),
        (DB_TEST_TOOL, json!({ "connection_id": pg.id, "pending_id": "p1" })),
        (DB_HISTORY_TOOL, json!({ "connection_id": pg.id, "limit": 0 })),
        (DB_HISTORY_TOOL, json!({ "connection_id": pg.id, "limit": 51 })),
        (DB_HISTORY_TOOL, json!({ "connection_id": pg.id, "scope": "other" })),
        (DB_HISTORY_TOOL, json!({ "connection_id": pg.id, "ticket": "forged" })),
    ] {
        let res = r.tools.call(&c, tool, bad.to_string().as_bytes(), CancellationToken::new()).await;
        assert!(res.is_error, "{tool} must refuse {bad}: {res:?}");
        assert_eq!(res.result_code, Code::InvalidArgument.as_str(), "{tool} {bad}");
    }

    // MySQL returns fixed "not supported yet".
    for tool in [DB_SCHEMA_TOOL, DB_TEST_TOOL, DB_HISTORY_TOOL] {
        let args = json!({ "connection_id": my.id }).to_string();
        let res = r.tools.call(&c, tool, args.as_bytes(), CancellationToken::new()).await;
        assert!(res.is_error && res.content.contains("not supported yet"), "{tool}: {}", res.content);
    }

    // Calling scope=all directly through DbAgentTools::call refuses (requires approval card).
    let direct_all = json!({ "connection_id": pg.id, "scope": "all" }).to_string();
    let res = r.tools.call(&c, DB_HISTORY_TOOL, direct_all.as_bytes(), CancellationToken::new()).await;
    assert!(res.is_error && res.result_code == Code::FailedPrecondition.as_str(), "{res:?}");
}

#[test]
fn schema_truncation_hint_and_test_output_fields() {
    let objs: Vec<Object> = (0..1500)
        .map(|i| Object { name: Ident { name: format!("table_{i:04}"), display: format!("table_{i:04}") }, kind: ObjectKind::Table })
        .collect();
    let schema_res = AgentSchemaResult {
        data: AgentSchemaData::Objects(ObjectList {
            schema: Ident { name: "public".to_owned(), display: "public".to_owned() },
            objects: objs,
            warnings: Vec::new(),
        }),
        role_note: None,
    };
    let (text, val) = format_schema(schema_res, "", 32 * 1024);
    assert!(text.len() <= 32 * 1024);
    assert_eq!(val["data"]["truncated"], true);
    assert!(val["data"]["note"].as_str().unwrap().contains("filter"), "{val}");

    // Item 11: catalog 20,000-object limit says filter only searches the returned subset.
    let cat_objs = AgentSchemaResult {
        data: AgentSchemaData::Objects(ObjectList {
            schema: Ident { name: "public".to_owned(), display: "public".to_owned() },
            objects: vec![Object { name: Ident { name: "t1".to_owned(), display: "t1".to_owned() }, kind: ObjectKind::Table }],
            warnings: vec![Warning { code: WARN_TRUNCATED.to_owned(), schema: "public".to_owned(), object: String::new() }],
        }),
        role_note: None,
    };
    let (_, cval) = format_schema(cat_objs, "t", 32 * 1024);
    assert!(cval["data"]["note"].as_str().unwrap().contains("20,000-object"), "{cval}");

    // Item 11: indexes past 32 KiB explicitly say "filter" only filters columns.
    let long_def = "CREATE INDEX idx ON public.t (a) ".repeat(12);
    let indexes: Vec<Index> = (0..120)
        .map(|i| {
            let mut ix = Index::default();
            ix.name = format!("idx_{i:03}");
            ix.method = "btree".to_owned();
            ix.columns = vec!["a".to_owned()];
            ix.definition = long_def.clone();
            ix
        })
        .collect();
    let mut col = Column::default();
    col.name = Ident { name: "a".to_owned(), display: "a".to_owned() };
    col.ordinal = 1;
    col.col_type = "text".to_owned();
    col.nullable = true;
    let mut desc = TableDescription::default();
    desc.schema = Ident { name: "public".to_owned(), display: "public".to_owned() };
    desc.name = Ident { name: "t".to_owned(), display: "t".to_owned() };
    desc.kind = ObjectKind::Table;
    desc.columns = vec![col];
    desc.indexes = indexes;
    let tbl_res = AgentSchemaResult {
        data: AgentSchemaData::Table {
            description: Box::new(desc),
            ddl: Some(Ddl { text: "CREATE TABLE public.t (a text);".to_owned(), has_hidden_characters: false, warnings: Vec::new() }),
        },
        role_note: None,
    };
    let (ttxt, tdesc_val) = format_schema(tbl_res, "", 32 * 1024);
    assert!(ttxt.len() <= 32 * 1024);
    assert!(tdesc_val["data"]["note"].as_str().unwrap().contains("only filters columns"), "{tdesc_val}");

    let test_res = AgentTestResult {
        ok: true,
        steps: vec![AgentTestStep { name: "query", status: "ok", error_code: None, tunnel_error_code: None }],
        server_version: "17.2".to_owned(),
        role_note: None,
    };
    let (ttext, tval) = format_test(test_res);
    assert!(!ttext.contains("server_message") && !ttext.contains("host") && !ttext.contains("port") && !ttext.contains("user"));
    assert_eq!(tval["data"]["ok"], true);
    assert_eq!(tval["data"]["server_version"], "17.2");
}

#[tokio::test]
async fn history_tickets_card_literal_replacement_and_mask_before_cut() {
    let r = rig("partb-hist").await;
    let mut g = conn_draft("hist-conn", "w1", ScopeKind::Global, Engine::Postgres);
    g.settings.sensitive_columns = vec!["public.users.pin".to_owned()];
    let c = r.db.save(SaveInput { draft: g, ..Default::default() }).await.unwrap();
    let c_caller = caller("sess-me", "w1", "");
    let other_caller = caller("sess-other", "w1", "");

    // Write one history entry to verify denial/forged tickets never leak or read it.
    r.db.record(
        &c,
        Run {
            sql: "SELECT 'top-secret-row'",
            started_at: UNIX_EPOCH + Duration::from_secs(1_800_000_000),
            duration: Duration::from_millis(5),
            rows: 1,
            error_code: "",
            by_agent: false,
            session_id: "",
        },
    )
    .await;

    // Card offers AllowedOnce only (never AllowedSession), escapes control/bidi, notes Global scope.
    let mut c_bidi = c.clone();
    c_bidi.settings.name = "hist\u{202E}\nconn".to_owned();
    let args = HistoryArgs { connection_id: c.id.clone(), search: "find\u{202E}me".to_owned(), limit: 15, scope_all: true };
    let spec = build_history_card("inv-1".to_owned(), "sess-me", "w1", &c_bidi, &args, &|s| s.to_owned()).unwrap();
    assert_eq!(spec.kind, Kind::Confirm);
    assert_eq!(spec.offers, vec![Outcome::AllowedOnce]);
    assert!(spec.detail.contains("\\u{202E}") && spec.detail.contains("\\u{000A}"), "{}", spec.detail);
    assert!(spec.detail.contains("Global connection") && spec.detail.contains("any workspace"), "{}", spec.detail);
    assert!(visible_control_bidi("a\x07b\u{2066}c").contains("\\u{0007}") && visible_control_bidi("a\x07b\u{2066}c").contains("\\u{2066}"));

    // Forged ticket fails.
    let forged = r.tools.execute_history_with_ticket(&c_caller, "deadbeef-forged", CancellationToken::new()).await;
    assert!(forged.is_error && forged.content.contains("could not be used") && !forged.content.contains("top-secret-row"));

    // Pending ticket fails and is consumed (cannot be replayed after approval).
    let raw_all = json!({ "connection_id": c.id, "scope": "all", "limit": 10 }).to_string();
    let (tid_pending, _) = r.tools.prepare_history_card(&c_caller, "run-1", "inv-2".to_owned(), raw_all.as_bytes()).await.unwrap();
    // Second pending card on the same run is refused.
    let dup = r.tools.prepare_history_card(&c_caller, "run-1", "inv-3".to_owned(), raw_all.as_bytes()).await;
    assert!(dup.is_err());
    let pending_use = r.tools.execute_history_with_ticket(&c_caller, &tid_pending, CancellationToken::new()).await;
    assert!(pending_use.is_error);

    // Denied, withdrawn, expired, blocked tickets answer fixed text and never read history.
    for (state, expect) in [
        (TicketState::Denied, "denied"),
        (TicketState::Withdrawn, "withdrawn"),
        (TicketState::Expired, "expired"),
        (TicketState::Blocked, MSG_HISTORY_BLOCKED),
    ] {
        let tid = r.tools.tickets().create_pending("run-s", "sess-me", args.clone(), &c).unwrap();
        r.tools.tickets().resolve(&tid, state);
        let res = r.tools.execute_history_with_ticket(&c_caller, &tid, CancellationToken::new()).await;
        assert!(res.is_error && res.content.contains(expect) && !res.content.contains("top-secret-row"), "{res:?}");
    }

    // drop_ticket releases the run slot unconditionally even while Pending.
    let tid_drop = r.tools.tickets().create_pending("run-drop", "sess-me", args.clone(), &c).unwrap();
    r.tools.tickets().drop_ticket(&tid_drop);
    let tid_re = r.tools.tickets().create_pending("run-drop", "sess-me", args.clone(), &c).unwrap();
    r.tools.tickets().drop_ticket(&tid_re);

    // Wrong-session ticket and replayed ticket both fail.
    let tid_ws = r.tools.tickets().create_pending("run-w", "sess-me", args.clone(), &c).unwrap();
    r.tools.tickets().resolve(&tid_ws, TicketState::Approved);
    let wrong = r.tools.execute_history_with_ticket(&other_caller, &tid_ws, CancellationToken::new()).await;
    assert!(wrong.is_error && wrong.content.contains("could not be used"));
    let replay = r.tools.execute_history_with_ticket(&c_caller, &tid_ws, CancellationToken::new()).await;
    assert!(replay.is_error && replay.content.contains("could not be used"));

    // Connection changed after ticket approval fails before reading.
    let tid_chg = r.tools.tickets().create_pending("run-c", "sess-me", args, &c).unwrap();
    r.tools.tickets().resolve(&tid_chg, TicketState::Approved);
    let mut upd = conn_draft("hist-renamed", "w1", ScopeKind::Global, Engine::Postgres);
    upd.id = c.id.clone();
    upd.settings.sensitive_columns = vec!["public.users.pin".to_owned()];
    r.db.save(SaveInput { draft: upd, ..Default::default() }).await.unwrap();
    let changed = r.tools.execute_history_with_ticket(&c_caller, &tid_chg, CancellationToken::new()).await;
    assert!(changed.is_error && changed.content.contains("connection changed"), "{changed:?}");

    // Literal replacement, double-quoted redaction on failed statements, mask-before-4KiB-cut,
    // and search matching shown text are handled in Database::list_history_agent.
    let straddle = "HIST_STRADDLE_SECRET_4096_XYZ";
    let long_sql = format!("SELECT '{}'{straddle}tail", "a".repeat(4080));
    r.db.record(
        &c,
        Run {
            sql: "SELECT id FROM users WHERE email = 'alice@ex.com' AND pin = 4321",
            started_at: UNIX_EPOCH + Duration::from_secs(1_800_000_001),
            duration: Duration::from_millis(5),
            rows: 1,
            error_code: "",
            by_agent: false,
            session_id: "sess-other",
        },
    )
    .await;
    r.db.record(
        &c,
        Run {
            sql: "SELECT id FROM users WHERE email = 'mine@ex.com' AND pin = 9999",
            started_at: UNIX_EPOCH + Duration::from_secs(1_800_000_002),
            duration: Duration::from_millis(5),
            rows: 1,
            error_code: "",
            by_agent: true,
            session_id: "sess-me",
        },
    )
    .await;
    r.db.record(
        &c,
        Run {
            sql: "SELECT 'unclosed",
            started_at: UNIX_EPOCH + Duration::from_secs(1_800_000_003),
            duration: Duration::from_millis(5),
            rows: 0,
            error_code: "42601",
            by_agent: false,
            session_id: "sess-other",
        },
    )
    .await;
    r.db.record(
        &c,
        Run {
            sql: &long_sql,
            started_at: UNIX_EPOCH + Duration::from_secs(1_800_000_004),
            duration: Duration::from_millis(5),
            rows: 1,
            error_code: "",
            by_agent: true,
            session_id: "sess-me",
        },
    )
    .await;
    let list =
        r.db.list_history_agent(AgentHistoryReq {
            connection_id: &c.id,
            workspace_id: "w1",
            caller_session_id: "sess-me",
            scope_all: true,
            has_sensitive_patterns: true,
            search: "",
            limit: 10,
            mask: Some(std::sync::Arc::new(move |s: &str| s.replace(straddle, "[MASKED]"))),
            cancel: CancellationToken::new(),
        })
        .await
        .unwrap();
    let (_text, val): (String, Value) = format_history(list, None, 32 * 1024);
    let arr = val["data"]["entries"].as_array().unwrap();
    assert_eq!(arr.len(), 5);
    assert!(!arr[3]["statement"].as_str().unwrap().contains("alice@ex.com") && arr[3]["redacted"] == true);
    assert!(arr[2]["statement"].as_str().unwrap().contains("mine@ex.com"));
    assert!(arr[1]["statement"].as_str().unwrap().contains("withheld"));
    let s0 = arr[0]["statement"].as_str().unwrap();
    assert!(!s0.contains("HIST_STRADDLE") && arr[0]["truncated"] == true && s0.len() <= 4096, "len={}", s0.len());
    // Formatter still bounds pre-masked entries verbatim.
    let (_, fv) = format_history(vec![history_entry("sess-me", "SELECT 1", false, false)], None, 32 * 1024);
    assert_eq!(fv["data"]["entries"].as_array().unwrap().len(), 1);
}
