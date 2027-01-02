//! End-to-end `fugue_db_history` tests through the real `SessionTools::call_tool` path:
//! - `scope: "own"` runs without asking and excludes other sessions' entries (even without patterns).
//! - `scope: "all"` asks every time in `full` and `plan` modes, offers `AllowedOnce` and `Denied`
//!   only (never `AllowedSession`), holds no run place while waiting, escapes control/bidi chars,
//!   and warns on Global connections.
//! - Denied does not read history; 3 denials in a row stop asking until `user_spoke()` resets;
//!   allowing a memory write does not reset history denials.
//! - One pending history card per run; a memory card blocking a history card reports a clear message;
//!   dropping a call clears the pending ticket.
//! - Role check runs before history (`own` and `all`); session end, vault lock, and connection save
//!   while the card waits never read history.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use fugue_database::{Auth, Database, Draft, Host as DbHost, Parts, Run, SaveInput, SaveMode, ScopeKind, Settings, SslChoice, SslMode};
use fugue_interaction::{Outcome as IxOutcome, Ticket};
use fugue_platform::clock::SystemClock;
use fugue_platform::errcode::Code;
use fugue_platform::redact::Secret;
use fugue_proto::generated::fugue::sessiontools::v1 as pb;
use fugue_secretstore::SecretStore;
use serde_json::{json, Value};
use tokio::task::JoinHandle;

use super::approvals::reply;
use super::session_heavy::until;
use super::session_tools::{started, Served, PID};
use super::*;
use crate::services::database::agent::{DbAgentTools, DB_HISTORY_TOOL};
use crate::services::sessiontools::{DbTools, RUNNING};

#[path = "session_db_history_audit.rs"]
mod audit_cases;
#[path = "session_db_history_pg.rs"]
mod role_pg;
use role_pg::start_role_pg_stall;

struct NoDbHost;
impl DbHost for NoDbHost {
    fn secrets_changed(&self) -> fugue_database::Answer<'_, ()> {
        Box::pin(async {})
    }
    fn secrets_held(&self, _: Vec<Secret<Vec<u8>>>) -> fugue_database::Answer<'_, ()> {
        Box::pin(async {})
    }
    fn warn(&self, _: &'static str, _: Code) {}
}

struct HistRig {
    host: Host,
    served: Served,
    db: Arc<Database>,
    db_agent: Arc<DbAgentTools>,
    db_tools: Arc<DbTools>,
    conn: fugue_database::Connection,
    session_id: String,
    token: Secret<String>,
    powerful: Arc<AtomicBool>,
    stall_role: Arc<AtomicBool>,
    role_started: Arc<tokio::sync::Notify>,
    pg_task: JoinHandle<()>,
}

impl HistRig {
    async fn start(mode: &str, global: bool) -> Self {
        Self::start_with_patterns(mode, global, "dev", vec!["public.u.pin".to_owned()]).await
    }

    async fn start_with_patterns(mode: &str, global: bool, env_label: &str, patterns: Vec<String>) -> Self {
        let powerful = Arc::new(AtomicBool::new(false));
        let stall_role = Arc::new(AtomicBool::new(false));
        let role_started = Arc::new(tokio::sync::Notify::new());
        let (port, pg_task) = start_role_pg_stall(Arc::clone(&powerful), Arc::clone(&stall_role), Arc::clone(&role_started)).await;
        let host = Host::start().await;
        let secrets =
            SecretStore::new(Arc::clone(&host.data.store), host.data.vault.clone(), Arc::new(SystemClock), Arc::new(Sequence::new("dsec")));
        let db = Database::new(Parts {
            store: Arc::clone(&host.data.store),
            vault: host.data.vault.clone(),
            secrets,
            ssh: None,
            clock: Arc::new(SystemClock),
            ids: Arc::new(Sequence::new("db")),
            random: Arc::new(fugue_platform::ids::OsRandom),
            home: host.data.dir.clone(),
            host: Arc::new(NoDbHost),
        });
        let served = Served::over(&host);
        let db_agent = Arc::new(DbAgentTools::new(
            Arc::clone(&db),
            host.data.vault.clone(),
            host.transcripts.mask(),
            Arc::new(SystemClock),
            Arc::clone(&host.logger),
        ));
        let db_tools = Arc::new(DbTools::new(
            Arc::clone(&db_agent),
            Arc::clone(&host.transcripts),
            Arc::clone(&served.approvals),
            host.data.vault.clone(),
            Arc::downgrade(host.service.tokens()),
        ));
        host.service.tokens().groups().add(Arc::clone(&db_tools) as Arc<dyn crate::services::sessiontools::ToolGroup>);
        let (session_id, token) = started(&host, "start-1", PID).await;
        served.attach(1, &token, Some(PID)).await.unwrap();
        let records = host.transcripts.records();
        let rec = records.snapshot(&session_id).await.unwrap();
        records.update_policy(&session_id, rec.policy_revision, mode).await.unwrap();
        let scope_kind = if global { ScopeKind::Global } else { ScopeKind::Workspace };
        let draft = Draft {
            settings: Settings {
                name: "hist-db".to_owned(),
                host: "127.0.0.1".to_owned(),
                user: "app".to_owned(),
                env_label: env_label.to_owned(),
                sensitive_columns: patterns,
                ..Settings::default()
            },
            engine: Some(fugue_database::Engine::Postgres),
            port: u32::from(port),
            auth: Some(Auth::None),
            save_mode: Some(SaveMode::Forever),
            ssl_mode: SslChoice::Mode(SslMode::Disable),
            scope_kind: Some(scope_kind),
            workspace_id: if global { String::new() } else { rec.workspace_id },
            ..Draft::default()
        };
        let conn = db.save(SaveInput { draft, ..Default::default() }).await.unwrap();
        db.record(
            &conn,
            Run {
                sql: "SELECT 'own-val'",
                started_at: UNIX_EPOCH + Duration::from_secs(1_800_000_000),
                duration: Duration::from_millis(2),
                rows: 1,
                error_code: "",
                by_agent: true,
                session_id: &session_id,
            },
        )
        .await;
        db.record(
            &conn,
            Run {
                sql: "SELECT 'other-secret', 777",
                started_at: UNIX_EPOCH + Duration::from_secs(1_800_000_001),
                duration: Duration::from_millis(3),
                rows: 1,
                error_code: "",
                by_agent: false,
                session_id: "",
            },
        )
        .await;
        Self { host, served, db, db_agent, db_tools, conn, session_id, token, powerful, stall_role, role_started, pg_task }
    }

    async fn wait_card(&self) -> Ticket {
        assert!(
            tokio::time::timeout(
                Duration::from_secs(5),
                until("history card appears", || {
                    self.served.approvals.pending().iter().any(|t| t.request.binding.session_id == self.session_id)
                }),
            )
            .await
            .is_ok(),
            "timed out waiting for history card"
        );
        self.served.approvals.pending().into_iter().find(|t| t.request.binding.session_id == self.session_id).unwrap()
    }

    async fn answer(&self, ticket: &Ticket, outcome: IxOutcome) {
        let raw = match outcome {
            IxOutcome::AllowedOnce => "allowed_once",
            IxOutcome::Denied => "denied",
            _ => panic!("unexpected"),
        };
        let key = format!("{}-{raw}", ticket.request_id);
        self.served.approvals.answer(reply(ticket, &key, raw, "")).await.unwrap();
    }

    fn call_req(&self, scope: &str) -> pb::CallToolRequest {
        self.call_req_search(scope, "")
    }

    fn call_req_search(&self, scope: &str, search: &str) -> pb::CallToolRequest {
        pb::CallToolRequest {
            name: DB_HISTORY_TOOL.to_owned(),
            arguments: json!({ "connection_id": self.conn.id, "scope": scope, "search": search, "limit": 10 }).to_string().into_bytes(),
            ..Default::default()
        }
    }

    async fn stop(self) {
        self.pg_task.abort();
        self.db.close().await;
        self.host.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn history_all_asks_in_full_and_plan_offers_once_only_and_holds_no_slot() {
    for mode in ["full", "plan"] {
        let rig = HistRig::start(mode, true).await;
        let ctx = rig.served.connection(1, Some(PID));
        let binding = rig.host.service.tokens().verify(&rig.token).unwrap();
        let limits = rig.host.service.tokens().limits(&binding).unwrap();

        // own runs without asking, returns exactly 1 entry, and hides other session's entry.
        let own = rig.served.tools.call_tool(ctx, rig.call_req("own")).await.unwrap();
        assert!(!own.is_error && own.text.contains("own-val") && !own.text.contains("other-secret"), "{}", own.text);
        let own_json: Value = serde_json::from_str(&own.text).unwrap();
        assert_eq!(own_json["data"]["entries"].as_array().unwrap().len(), 1);

        // all asks every time, holds no run place, offers AllowedOnce only, shows bidi & Global note.
        let call = tokio::spawn({
            let (tools, req) = (Arc::clone(&rig.served.tools), rig.call_req("all"));
            async move { tools.call_tool(ctx, req).await }
        });
        let ticket = rig.wait_card().await;
        assert_eq!(limits.free(), RUNNING, "card wait must hold no run slot");
        assert_eq!(ticket.request.offers, vec![IxOutcome::AllowedOnce]);
        assert!(ticket.request.detail.contains("Global connection"));

        // Second concurrent request while card waits is refused.
        let dup = rig.served.tools.call_tool(ctx, rig.call_req("all")).await.unwrap();
        assert!(dup.is_error && dup.text.contains("already waiting"), "{}", dup.text);

        rig.answer(&ticket, IxOutcome::AllowedOnce).await;
        let out = call.await.unwrap().unwrap();
        assert!(!out.is_error, "{}", out.text);
        let parsed: Value = serde_json::from_str(&out.text).unwrap();
        let entries = parsed["data"]["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 2);
        assert!(out.text.contains("own-val") && !out.text.contains("other-secret") && !out.text.contains("777"), "{}", out.text);

        // Calling all again with bidi search asks again (never grants) and escapes bidi on the card.
        let call2 = tokio::spawn({
            let (tools, req) = (Arc::clone(&rig.served.tools), rig.call_req_search("all", "q\u{202E}bidi"));
            async move { tools.call_tool(ctx, req).await }
        });
        let t2 = rig.wait_card().await;
        assert!(t2.request.detail.contains("\\u{202E}"), "{}", t2.request.detail);
        rig.answer(&t2, IxOutcome::Denied).await;
        let denied = call2.await.unwrap().unwrap();
        assert!(denied.is_error && denied.text.contains("denied") && !denied.text.contains("own-val"), "{}", denied.text);
        rig.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn three_denials_stop_asking_and_lock_or_session_end_withdraw_without_reading() {
    let rig = HistRig::start("full", false).await;
    let ctx = rig.served.connection(1, Some(PID));
    for _ in 0..3 {
        let call = tokio::spawn({
            let (tools, req) = (Arc::clone(&rig.served.tools), rig.call_req("all"));
            async move { tools.call_tool(ctx, req).await }
        });
        let t = rig.wait_card().await;
        rig.answer(&t, IxOutcome::Denied).await;
        let r = call.await.unwrap().unwrap();
        assert!(r.is_error && r.text.contains("denied"));
    }
    // 4th call does not ask.
    let closed = rig.served.tools.call_tool(ctx, rig.call_req("all")).await.unwrap();
    assert!(closed.is_error && closed.text.contains("last full history reads"), "{}", closed.text);

    // Item 9: allowing a memory write does NOT reset the history denial counter.
    let binding = rig.host.service.tokens().verify(&rig.token).unwrap();
    rig.host.service.tokens().limits(&binding).unwrap().write_allowed();
    let still_closed = rig.served.tools.call_tool(ctx, rig.call_req("all")).await.unwrap();
    assert!(still_closed.is_error && still_closed.text.contains("last full history reads"), "{}", still_closed.text);

    // User sending a message resets the denial counter.
    rig.host.service.tokens().limits(&binding).unwrap().user_spoke();

    // Vault lock while card waits stops without reading.
    let call_l = tokio::spawn({
        let (tools, req) = (Arc::clone(&rig.served.tools), rig.call_req("all"));
        async move { tools.call_tool(ctx, req).await }
    });
    let _tl = rig.wait_card().await;
    rig.host.data.vault.lock();
    let locked_res = call_l.await.unwrap();
    assert!(locked_res.is_err(), "vault lock while waiting must fail");
    rig.host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();

    // Connection save while card waits stops without reading.
    let call_sv = tokio::spawn({
        let (tools, req) = (Arc::clone(&rig.served.tools), rig.call_req("all"));
        async move { tools.call_tool(ctx, req).await }
    });
    let tsv = rig.wait_card().await;
    let mut upd = rig.conn.settings.clone();
    upd.comment = "saved-mid-wait".to_owned();
    let d_upd = Draft {
        id: rig.conn.id.clone(),
        settings: upd,
        engine: Some(rig.conn.engine),
        port: u32::from(rig.conn.port),
        auth: Some(rig.conn.auth),
        save_mode: Some(rig.conn.save_mode),
        ssl_mode: SslChoice::Mode(rig.conn.ssl_mode),
        scope_kind: Some(rig.conn.scope.kind),
        workspace_id: rig.conn.scope.workspace_id.clone(),
    };
    rig.db.save(SaveInput { draft: d_upd, ..Default::default() }).await.unwrap();
    rig.answer(&tsv, IxOutcome::AllowedOnce).await;
    let saved_out = call_sv.await.unwrap().unwrap();
    assert!(saved_out.is_error && saved_out.text.contains("connection changed"), "{}", saved_out.text);

    // Session end while card waits stops without reading.
    let call_e = tokio::spawn({
        let (tools, req) = (Arc::clone(&rig.served.tools), rig.call_req("all"));
        async move { tools.call_tool(ctx, req).await }
    });
    let _te = rig.wait_card().await;
    rig.host.service.tokens().revoke_all();
    let ended_res = call_e.await.unwrap();
    assert!(ended_res.is_err(), "session end while waiting must fail");
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn own_without_patterns_role_check_memory_card_conflict_and_dropped_call_ticket() {
    // Item 6: on a connection WITHOUT sensitive patterns, scope=own must exclude other-secret.
    let rig_no = HistRig::start_with_patterns("full", false, "prod", vec![]).await;
    let ctx_no = rig_no.served.connection(1, Some(PID));
    let own_no = rig_no.served.tools.call_tool(ctx_no, rig_no.call_req("own")).await.unwrap();
    assert!(!own_no.is_error && own_no.text.contains("own-val") && !own_no.text.contains("other-secret"), "{}", own_no.text);
    let own_no_json: Value = serde_json::from_str(&own_no.text).unwrap();
    assert_eq!(own_no_json["data"]["entries"].as_array().unwrap().len(), 1);

    // Role check runs before history on both own and all.
    rig_no.powerful.store(true, Ordering::SeqCst);
    let own_refused = rig_no.served.tools.call_tool(ctx_no, rig_no.call_req("own")).await.unwrap();
    assert!(own_refused.is_error && !own_refused.text.contains("own-val"), "{}", own_refused.text);
    let call_all_r = tokio::spawn({
        let (tools, req) = (Arc::clone(&rig_no.served.tools), rig_no.call_req("all"));
        async move { tools.call_tool(ctx_no, req).await }
    });
    let t_r = rig_no.wait_card().await;
    rig_no.answer(&t_r, IxOutcome::AllowedOnce).await;
    let all_refused = call_all_r.await.unwrap().unwrap();
    assert!(all_refused.is_error && !all_refused.text.contains("own-val"), "{}", all_refused.text);
    rig_no.powerful.store(false, Ordering::SeqCst);

    // Item 2: dropping a call while waiting clears the pending ticket so a subsequent call succeeds.
    let call_drop = tokio::spawn({
        let (tools, req) = (Arc::clone(&rig_no.served.tools), rig_no.call_req("all"));
        async move { tools.call_tool(ctx_no, req).await }
    });
    let _td = rig_no.wait_card().await;
    call_drop.abort();
    let _ = call_drop.await;
    let call_after = tokio::spawn({
        let (tools, req) = (Arc::clone(&rig_no.served.tools), rig_no.call_req("all"));
        async move { tools.call_tool(ctx_no, req).await }
    });
    let ta = rig_no.wait_card().await;
    rig_no.answer(&ta, IxOutcome::Denied).await;
    let after = call_after.await.unwrap().unwrap();
    assert!(after.is_error && after.text.contains("denied"), "{}", after.text);

    // Item 9: a memory card waiting on the same session gives a true "another approval card" message.
    let spec = fugue_interaction::Spec {
        operation_id: fugue_interaction::native_operation_key("mem-1", "mem-1", 1).unwrap(),
        kind: fugue_interaction::Kind::Confirm,
        summary: "Memory write".to_owned(),
        detail: "memory card".to_owned(),
        risk: "write".to_owned(),
        offers: vec![IxOutcome::AllowedOnce],
        binding: fugue_interaction::Binding {
            session_id: rig_no.session_id.clone(),
            workspace_id: rig_no.conn.scope.workspace_id.clone(),
            invocation_id: "mem-1".to_owned(),
            attempt_id: "mem-1".to_owned(),
            check_generation: 1,
            tool_name: "fugue_memory_write".to_owned(),
            args_digest: "d".to_owned(),
            ..fugue_interaction::Binding::default()
        },
        ..fugue_interaction::Spec::default()
    };
    let mem_wait = tokio::spawn({
        let approvals = Arc::clone(&rig_no.served.approvals);
        async move { approvals.confirm(spec, Duration::from_secs(30)).await }
    });
    let _tm = rig_no.wait_card().await;
    let blocked = rig_no.served.tools.call_tool(ctx_no, rig_no.call_req("all")).await.unwrap();
    assert!(blocked.is_error && blocked.text.contains("another approval card is already waiting"), "{}", blocked.text);
    mem_wait.abort();
    rig_no.stop().await;
}
