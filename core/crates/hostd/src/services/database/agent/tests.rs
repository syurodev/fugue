//! Table-driven tests directly on `DbAgentTools` (DBA-E08, no MCP bridge) and DBA-E04
//! schema/secret/audit-log checks.

use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, UNIX_EPOCH};

use fugue_database::{
    AgentLimits, Auth, Database, Draft, Engine, Host, Parts, SaveInput, SaveMode, ScopeKind, Secrets, Settings, SslChoice, SslMode,
};
use fugue_platform::clock::{Clock, FakeClock, SystemClock};
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::{OsRandom, Sequence};
use fugue_platform::redact::Secret;
use fugue_secretstore::SecretStore;
use fugue_storage::Store;
use fugue_vault::{KeyringStore, Vault};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::{AgentCaller, AuditSink, DbAgentTools, DB_CONNECTIONS_TOOL, DB_EXPLAIN_TOOL, DB_QUERY_TOOL};
use crate::services::transcript::Protected;

const KEYRING: &str = include_str!("../../../../../../../internal/vault/testdata/keyring-cheap.json");
const PW_CANARY: &str = "super-secret-db-password-z9q1";

struct CheapKeyring;
impl KeyringStore for CheapKeyring {
    fn load(&self) -> Result<Option<Vec<u8>>, Error> {
        Ok(Some(KEYRING.as_bytes().to_vec()))
    }
    fn create(&self, _: &[u8], _: &Weak<()>) -> Result<(), Error> {
        Err(Error::new(Code::Internal, "read only"))
    }
}

struct NoHost;
impl Host for NoHost {
    fn secrets_changed(&self) -> fugue_database::Answer<'_, ()> {
        Box::pin(async {})
    }
    fn secrets_held(&self, _: Vec<Secret<Vec<u8>>>) -> fugue_database::Answer<'_, ()> {
        Box::pin(async {})
    }
    fn warn(&self, _: &'static str, _: Code) {}
}

#[derive(Default)]
struct CaptureAudit(Mutex<Vec<String>>);
impl AuditSink for CaptureAudit {
    fn record(&self, session_id: &str, tool: &str, result_code: &str, duration_ms: u64) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(format!("session_id={session_id} tool={tool} result={result_code} duration_ms={duration_ms}"));
    }
}

struct Rig {
    dir: PathBuf,
    vault: Vault,
    clock: Arc<FakeClock>,
    db: Arc<Database>,
    audit: Arc<CaptureAudit>,
    tools: DbAgentTools,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn rig(name: &str) -> Rig {
    let dir = std::env::temp_dir().join(format!("fugue-db-agent-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let store = Arc::new(Store::open(&dir, &SystemClock, &Sequence::new("host")).unwrap());
    let clock = Arc::new(FakeClock::new(UNIX_EPOCH + Duration::from_secs(1_800_000_000)));
    let vault = Vault::new(CheapKeyring, &Sequence::new("vault"), Arc::new(OsRandom), clock.clone()).unwrap();
    vault.unlock(Secret::new(b"master-pw".to_vec())).await.unwrap();
    let secrets = SecretStore::new(Arc::clone(&store), vault.clone(), clock.clone(), Arc::new(Sequence::new("sec")));
    let mask = Arc::new(Protected::new(secrets.clone()));
    let db = Database::new(Parts {
        store,
        vault: vault.clone(),
        secrets,
        clock: clock.clone(),
        ids: Arc::new(Sequence::new("db")),
        ssh: None,
        host: Arc::new(NoHost),
        home: PathBuf::new(),
    });
    let audit = Arc::new(CaptureAudit::default());
    let tools = DbAgentTools::with_audit(Arc::clone(&db), vault.clone(), mask, clock.clone(), audit.clone(), AgentLimits::default());
    Rig { dir, vault, clock, db, audit, tools }
}

fn save_draft(name: &str, scope: ScopeKind, ws: &str) -> Draft {
    Draft {
        settings: Settings {
            name: name.to_owned(),
            host: "secret-host.internal".to_owned(),
            user: "secret-user".to_owned(),
            database: "secret-db".to_owned(),
            env_label: "dev".to_owned(),
            comment: "secret-comment".to_owned(),
            ..Settings::default()
        },
        engine: Some(Engine::Postgres),
        port: 5432,
        auth: Some(Auth::UserPassword),
        save_mode: Some(SaveMode::Forever),
        ssl_mode: SslChoice::Mode(SslMode::Disable),
        scope_kind: Some(scope),
        workspace_id: ws.to_owned(),
        ..Draft::default()
    }
}

fn caller(session_id: &str, ws: &str, team: &str) -> AgentCaller {
    AgentCaller { session_id: session_id.to_owned(), workspace_id: ws.to_owned(), team_id: team.to_owned() }
}

#[test]
fn descriptors_have_no_secret_fields_and_declare_read_contract() {
    let descs = DbAgentTools::descriptors();
    assert_eq!(descs.len(), 3);
    for d in descs {
        assert_eq!((d.risk, d.confirm, d.group), ("read", "never", "db"));
        assert!(d.version >= 1 && d.result_limit_bytes == 32 * 1024 && d.timeout_secs == 30);
        let input: Value = serde_json::from_str(d.input_schema).unwrap();
        let output: Value = serde_json::from_str(d.output_schema).unwrap();
        assert_eq!(output["type"], "object");
        let lower = input.to_string().to_ascii_lowercase();
        for forbidden in ["password", "secret", "token", "dsn", "key_path"] {
            assert!(!lower.contains(forbidden), "{} schema must not have {forbidden}", d.name);
        }
    }
}

#[tokio::test]
async fn prepare_visibility_connections_redaction_and_audit_lines() {
    let r = rig("vis").await;
    let c_w1 =
        r.db.save(SaveInput {
            draft: save_draft("shared", ScopeKind::Workspace, "w1"),
            secrets: Secrets { password: Secret::new(PW_CANARY.as_bytes().to_vec()), ..Secrets::default() },
            ..SaveInput::default()
        })
        .await
        .unwrap();
    let _c_w2 = r
        .db
        .save(SaveInput { draft: save_draft("other-ws", ScopeKind::Workspace, "w2"), secrets: Secrets::default(), ..SaveInput::default() })
        .await
        .unwrap();
    let _c_dup =
        r.db.save(SaveInput { draft: save_draft("shared", ScopeKind::Global, ""), secrets: Secrets::default(), ..SaveInput::default() })
            .await
            .unwrap();

    // No workspace -> refused.
    let no_ws = r.tools.call(&caller("s1", "", ""), DB_CONNECTIONS_TOOL, b"{}", CancellationToken::new()).await;
    assert!(no_ws.is_error);

    // Connections list omits host, port, user, database, SSH, comment, and password.
    let ok = r.tools.call(&caller("s1", "w1", ""), DB_CONNECTIONS_TOOL, b"{}", CancellationToken::new()).await;
    assert!(!ok.is_error);
    for forbidden in ["secret-host.internal", "secret-user", "secret-db", "secret-comment", PW_CANARY, "other-ws"] {
        assert!(!ok.content.contains(forbidden), "leaked {forbidden}: {}", ok.content);
    }
    assert_eq!(ok.structured["data"]["connections"].as_array().unwrap().len(), 2);

    // Invisible vs nonexistent vs ambiguous name all share one refusal.
    let inv =
        r.tools.prepare(&caller("s1", "w1", ""), DB_QUERY_TOOL, br#"{"connection":"other-ws","sql":"SELECT 1"}"#).await.err().unwrap();
    let miss = r.tools.prepare(&caller("s1", "w1", ""), DB_QUERY_TOOL, br#"{"connection":"nope","sql":"SELECT 1"}"#).await.err().unwrap();
    let amb = r.tools.prepare(&caller("s1", "w1", ""), DB_QUERY_TOOL, br#"{"connection":"shared","sql":"SELECT 1"}"#).await.err().unwrap();
    assert_eq!(inv.message, miss.message);
    assert_eq!(miss.message, amb.message);

    // Unique id resolves and rejects write in pure prepare.
    let write_args = format!(r#"{{"connection":"{}","sql":"DELETE FROM t"}}"#, c_w1.id);
    let refused = r.tools.prepare(&caller("s1", "w1", ""), DB_QUERY_TOOL, write_args.as_bytes()).await.err().unwrap();
    assert_eq!(refused.code, Code::DatabaseAgentRefused);

    // Malformed / unknown field refused and never quotes SQL or password.
    let bad = format!(r#"{{"connection":"{}","sql":"SELECT 1","extra":"{PW_CANARY}"}}"#, c_w1.id);
    let bad_res = r.tools.call(&caller("s1", "w1", ""), DB_QUERY_TOOL, bad.as_bytes(), CancellationToken::new()).await;
    assert!(bad_res.is_error);
    assert!(!bad_res.content.contains(PW_CANARY));

    // Locked vault refuses.
    r.vault.lock();
    let locked = r.tools.call(&caller("s1", "w1", ""), DB_CONNECTIONS_TOOL, b"{}", CancellationToken::new()).await;
    assert!(locked.is_error);

    // Audit log lines never contain SQL, password, or server text.
    let logs = r.audit.0.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(logs.len(), 4);
    for line in logs.iter() {
        assert!(!line.contains(PW_CANARY) && !line.contains("SELECT") && !line.contains("DELETE"), "{line}");
    }
    let _ = r.clock.now();
}

#[tokio::test]
async fn rate_limit_counts_all_tools_shares_team_and_resets_with_clock() {
    let r = rig("rate").await;
    let lead = caller("lead", "w1", "team-alpha");
    let worker = caller("worker", "w1", "team-alpha");
    let other = caller("solo", "w1", "");

    // 30 calls across tools (including malformed) succeed/count against team-alpha.
    for i in 0..30 {
        let c = if i % 2 == 0 { &lead } else { &worker };
        let (tool, args): (&str, &[u8]) = if i % 3 == 0 { (DB_CONNECTIONS_TOOL, b"{}") } else { (DB_EXPLAIN_TOOL, b"{bad") };
        let res = r.tools.call(c, tool, args, CancellationToken::new()).await;
        assert_ne!(res.result_code, Code::DatabaseAgentRateLimited.as_str(), "call {i}");
    }
    // 31st call on team-alpha is rate limited.
    let limited = r.tools.call(&lead, DB_CONNECTIONS_TOOL, b"{}", CancellationToken::new()).await;
    assert_eq!(limited.result_code, Code::DatabaseAgentRateLimited.as_str());
    assert!(limited.structured["retry_after_seconds"].as_u64().unwrap() >= 1);

    // Separate session/team is unaffected.
    let solo = r.tools.call(&other, DB_CONNECTIONS_TOOL, b"{}", CancellationToken::new()).await;
    assert!(!solo.is_error);

    // Advancing clock past 60s window resets team-alpha.
    r.clock.advance(Duration::from_secs(61));
    let after = r.tools.call(&worker, DB_CONNECTIONS_TOOL, b"{}", CancellationToken::new()).await;
    assert!(!after.is_error);
}
