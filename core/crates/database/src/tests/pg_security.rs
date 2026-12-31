//! Security tests for PostgreSQL `TestConnection` (Rules 1–5 and 7).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use fugue_storage::rusqlite::Connection as Sqlite;
use tokio_util::sync::CancellationToken;

use super::fake_pg::{AuthBehavior, FakePg, FakePgConfig, SslBehavior};
use super::{draft, draft_of, global, secret, Fixture, CANARY};
use crate::{
    Answer, Auth, Draft, SaveInput, SaveMode, Scope, Secrets, SshConfigs, SslChoice, SslMode, TestInput, TestResult, TestStep,
    TestStepStatus, TunnelForward,
};

fn test_draft(port: u16, ssl_mode: SslMode, auth: Auth) -> Draft {
    let mut d = draft("pg-test");
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.ssl_mode = SslChoice::Mode(ssl_mode);
    d.auth = Some(auth);
    d
}

async fn run_test(f: &Fixture, d: Draft, pw: &str) -> Result<TestResult, Error> {
    let input = TestInput {
        draft: d,
        workspace_id: String::new(),
        secrets: Secrets { password: secret(pw), ..Secrets::default() },
        pending_id: String::new(),
    };
    f.db.test_connection(input, CancellationToken::new(), |_| {}).await
}

#[tokio::test]
async fn rule1_refuses_cleartext_gss_sspi_unknown_without_sending_password() {
    let f = Fixture::new().await;
    let hostile = [AuthBehavior::Cleartext, AuthBehavior::Gss, AuthBehavior::Sspi, AuthBehavior::Unknown(42)];
    for auth in hostile {
        let srv = FakePg::start(FakePgConfig { auth, ..Default::default() }).await;
        let res = run_test(&f, test_draft(srv.addr.port(), SslMode::Disable, Auth::UserPassword), CANARY).await.unwrap();
        assert!(!res.ok);
        let failed = res.failed.unwrap();
        assert_eq!(failed.step, TestStep::Auth);
        assert_eq!(failed.error_code, Some(Code::DatabaseAuthFailed));
        assert!(!srv.observed().got_password_message, "password bytes sent to hostile server");
    }
}

#[tokio::test]
async fn rule1_auth_ok_only_and_scram_server_signature_verification() {
    let f = Fixture::new().await;

    // With password, AuthenticationOk without an exchange MUST be refused.
    let ok_srv = FakePg::start(FakePgConfig { auth: AuthBehavior::AuthOkOnly, ..Default::default() }).await;
    let res = run_test(&f, test_draft(ok_srv.addr.port(), SslMode::Disable, Auth::UserPassword), CANARY).await.unwrap();
    assert!(!res.ok);
    assert_eq!(res.failed.unwrap().error_code, Some(Code::DatabaseAuthFailed));

    // Without password, AuthenticationOk IS accepted.
    let res_none = run_test(&f, test_draft(ok_srv.addr.port(), SslMode::Disable, Auth::None), "").await.unwrap();
    assert!(res_none.ok);

    // Without password, MD5 / SCRAM must be refused.
    let md5_srv = FakePg::start(FakePgConfig {
        auth: AuthBehavior::Md5 { user: "app".to_owned(), password: CANARY.to_owned() },
        ..Default::default()
    })
    .await;
    let res_md5_none = run_test(&f, test_draft(md5_srv.addr.port(), SslMode::Disable, Auth::None), "").await.unwrap();
    assert!(!res_md5_none.ok);
    assert_eq!(res_md5_none.failed.unwrap().error_code, Some(Code::DatabaseAuthFailed));

    // With password, valid MD5 succeeds.
    let res_md5 = run_test(&f, test_draft(md5_srv.addr.port(), SslMode::Disable, Auth::UserPassword), CANARY).await.unwrap();
    assert!(res_md5.ok);

    // Valid SCRAM-SHA-256 succeeds; corrupted server signature is refused.
    let scram_ok = FakePg::start(FakePgConfig {
        auth: AuthBehavior::Scram { password: CANARY.to_owned(), offer_plus: false, bad_server_sig: false },
        ..Default::default()
    })
    .await;
    let res_scram = run_test(&f, test_draft(scram_ok.addr.port(), SslMode::Disable, Auth::UserPassword), CANARY).await.unwrap();
    assert!(res_scram.ok);

    let scram_bad = FakePg::start(FakePgConfig {
        auth: AuthBehavior::Scram { password: CANARY.to_owned(), offer_plus: false, bad_server_sig: true },
        ..Default::default()
    })
    .await;
    let res_bad = run_test(&f, test_draft(scram_bad.addr.port(), SslMode::Disable, Auth::UserPassword), CANARY).await.unwrap();
    assert!(!res_bad.ok);
    assert_eq!(res_bad.failed.unwrap().error_code, Some(Code::DatabaseAuthFailed));
}

#[tokio::test]
async fn rule2_no_plaintext_fallback_and_trailing_bytes_after_s_refused() {
    let f = Fixture::new().await;

    let refuse = FakePg::start(FakePgConfig { ssl: SslBehavior::Refuse, ..Default::default() }).await;
    let res = run_test(&f, test_draft(refuse.addr.port(), SslMode::Require, Auth::None), "").await.unwrap();
    assert!(!res.ok);
    let failed = res.failed.as_ref().unwrap();
    assert_eq!(failed.step, TestStep::Ssl);
    assert_eq!(failed.error_code, Some(Code::DatabaseTLSFailed));
    assert!(refuse.observed().startup_params.is_empty());

    let trailing = FakePg::start(FakePgConfig { ssl: SslBehavior::TrailingAfterAccept(b"INJECTED"), ..Default::default() }).await;
    let res2 = run_test(&f, test_draft(trailing.addr.port(), SslMode::Require, Auth::None), "").await.unwrap();
    assert!(!res2.ok);
    let failed2 = res2.failed.as_ref().unwrap();
    assert_eq!(failed2.step, TestStep::Ssl);
    assert_eq!(failed2.error_code, Some(Code::DatabaseTLSFailed));
    assert!(!trailing.observed().got_post_ssl_bytes, "client sent TLS bytes despite trailing data after S");
}

#[tokio::test]
async fn rule3_secret_precedence_and_same_endpoint_enforcement() {
    let f = Fixture::new().await;
    let srv = FakePg::start(FakePgConfig {
        auth: AuthBehavior::Md5 { user: "app".to_owned(), password: CANARY.to_owned() },
        ..Default::default()
    })
    .await;

    // Save with ssl_mode = require (higher rank than disable).
    let saved = f.save(test_draft(srv.addr.port(), SslMode::Require, Auth::UserPassword), CANARY).await.unwrap();
    // Testing the saved connection with a LOWER ssl mode (disable < require) MUST NOT release the stored password.
    let mut lower = draft_of(&saved);
    lower.ssl_mode = SslChoice::Mode(SslMode::Disable);
    let res_lower = run_test(&f, lower, "").await.unwrap();
    assert!(!res_lower.ok);
    assert_eq!(res_lower.failed.unwrap().error_code, Some(Code::DatabasePasswordRequired));

    // Save with disable and test with empty request password -> falls back to stored password and succeeds.
    let mut plain_draft = test_draft(srv.addr.port(), SslMode::Disable, Auth::UserPassword);
    plain_draft.settings.name = "pg-plain".to_owned();
    plain_draft.save_mode = Some(SaveMode::Forever);
    let saved_plain = f.save(plain_draft, CANARY).await.unwrap();
    let res_fallback = run_test(&f, draft_of(&saved_plain), "").await.unwrap();
    assert!(res_fallback.ok);

    // Pending URL password is peeked (not consumed) so TestConnection succeeds and SaveConnection still gets it.
    let parsed = f.db.parse_url(&format!("postgres://app:{CANARY}@127.0.0.1:{}/shop?sslmode=disable", srv.addr.port())).await.unwrap();
    let mut d = parsed.draft;
    d.settings.name = "from-url".to_owned();
    d.settings.env_label = "dev".to_owned();
    d.auth = Some(Auth::UserPassword);
    d.save_mode = Some(SaveMode::Forever);
    d.scope_kind = Some(crate::ScopeKind::Global);
    let input =
        TestInput { draft: d.clone(), workspace_id: String::new(), secrets: Secrets::default(), pending_id: parsed.pending_id.clone() };
    let res_pending = f.db.test_connection(input, CancellationToken::new(), |_| {}).await.unwrap();
    assert!(res_pending.ok);
    let saved_from_url = f.db.save(SaveInput { draft: d, pending_id: parsed.pending_id, ..SaveInput::default() }).await.unwrap();
    assert!(saved_from_url.has_password);
}

struct DropFlag(Arc<AtomicBool>);
impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

struct ReleaseSsh {
    addr: std::net::SocketAddr,
    dropped: Arc<AtomicBool>,
}

impl SshConfigs for ReleaseSsh {
    fn scope(&self, _conn: &Sqlite, _config_id: &str, _workspace_id: &str) -> Result<Scope, Error> {
        Ok(global())
    }

    fn forward<'a>(&'a self, _id: &'a str, _ws: &'a str, _host: &'a str, _port: u16) -> Answer<'a, Result<TunnelForward, Error>> {
        let addr = self.addr;
        let dropped = Arc::clone(&self.dropped);
        Box::pin(async move { Ok(TunnelForward::new(addr, DropFlag(dropped))) })
    }
}

#[tokio::test]
async fn rule4_vault_lock_refuses_and_cancels_inflight_test_and_releases_forward() {
    let locked_f = Fixture::locked(None);
    let err = run_test(&locked_f, test_draft(5432, SslMode::Disable, Auth::None), "").await.err().unwrap();
    assert_eq!(err.code(), Code::FailedPrecondition);
    assert!(err.to_string().contains("vault is locked"), "{err}");

    let hang_srv = FakePg::start(FakePgConfig { hang_before_auth: true, ..Default::default() }).await;
    let dropped = Arc::new(AtomicBool::new(false));
    let f = Fixture::locked(Some(Arc::new(ReleaseSsh { addr: hang_srv.addr, dropped: Arc::clone(&dropped) })));
    f.unlock().await;
    let mut d = test_draft(hang_srv.addr.port(), SslMode::Disable, Auth::None);
    d.settings.ssh_config_id = "ssh-hang".to_owned();
    let db = Arc::clone(&f.db);
    let vault = f.vault.clone();
    let task = tokio::spawn(async move {
        let input = TestInput { draft: d, ..TestInput::default() };
        db.test_connection(input, CancellationToken::new(), |_| {}).await
    });
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    vault.lock();
    let outcome = task.await.unwrap().err().unwrap();
    assert_eq!(outcome.code(), Code::FailedPrecondition);
    assert!(outcome.to_string().contains("vault is locked"), "{outcome}");
    assert!(dropped.load(Ordering::SeqCst), "tunnel forward was not released on vault lock");
}

#[tokio::test]
async fn rule5_scrub_caps_oversized_frame_and_no_secret_leak() {
    let f = Fixture::new().await;
    let long_msg = format!("bad pw {CANARY} \u{202e}\x07 {}", "x".repeat(3000));
    let err_srv =
        FakePg::start(FakePgConfig { auth: AuthBehavior::Error { sqlstate: "28P01".to_owned(), message: long_msg }, ..Default::default() })
            .await;
    let res = run_test(&f, test_draft(err_srv.addr.port(), SslMode::Disable, Auth::UserPassword), CANARY).await.unwrap();
    assert!(!res.ok);
    assert!(!res.server_message.contains(CANARY));
    assert!(!res.server_message.contains('\u{202e}'));
    assert!(!res.server_message.contains('\x07'));
    assert!(res.server_message.contains("\u{2039}password\u{203a}"));
    assert!(res.server_message.len() <= 2048);

    // Oversized message (> 1 MiB) is rejected before allocation.
    let big_srv = FakePg::start(FakePgConfig { oversized_after_auth: true, ..Default::default() }).await;
    let res_big = run_test(&f, test_draft(big_srv.addr.port(), SslMode::Disable, Auth::None), "").await.unwrap();
    assert!(!res_big.ok);
    assert_eq!(res_big.failed.unwrap().status, TestStepStatus::Failed);

    // Version string cleaned and capped at 256 bytes.
    let ver_srv = FakePg::start(FakePgConfig { server_version: format!("17.2\u{202e}{}", "v".repeat(400)), ..Default::default() }).await;
    let res_ver = run_test(&f, test_draft(ver_srv.addr.port(), SslMode::Disable, Auth::None), "").await.unwrap();
    assert!(res_ver.ok);
    assert!(!res_ver.server_version.contains('\u{202e}'));
    assert!(res_ver.server_version.len() <= 256);
}

#[tokio::test]
async fn rule7_startup_parameters_are_fixed_and_ignore_env() {
    let f = Fixture::new().await;
    std::env::set_var("PGAPPNAME", "from-env");
    std::env::set_var("PGCLIENTENCODING", "LATIN1");
    let srv = FakePg::start(FakePgConfig::default()).await;
    let mut d = test_draft(srv.addr.port(), SslMode::Disable, Auth::None);
    d.settings.database = "shop".to_owned();
    let res = run_test(&f, d, "").await.unwrap();
    assert!(res.ok);
    let params = srv.observed().startup_params;
    assert_eq!(
        params,
        vec![
            ("user".to_owned(), "app".to_owned()),
            ("database".to_owned(), "shop".to_owned()),
            ("application_name".to_owned(), "fugue".to_owned()),
            ("client_encoding".to_owned(), "UTF8".to_owned()),
        ]
    );
}

#[tokio::test]
async fn ready_for_query_without_auth_ok_is_refused() {
    let f = Fixture::new().await;
    let srv = FakePg::start(FakePgConfig { auth: AuthBehavior::ReadyWithoutAuthOk, ..Default::default() }).await;

    let res_none = run_test(&f, test_draft(srv.addr.port(), SslMode::Disable, Auth::None), "").await.unwrap();
    assert!(!res_none.ok);
    assert_eq!(res_none.failed.as_ref().unwrap().step, TestStep::Auth);
    assert_eq!(res_none.failed.as_ref().unwrap().error_code, Some(Code::DatabaseAuthFailed));

    let res_pw = run_test(&f, test_draft(srv.addr.port(), SslMode::Disable, Auth::UserPassword), CANARY).await.unwrap();
    assert!(!res_pw.ok);
    assert_eq!(res_pw.failed.as_ref().unwrap().step, TestStep::Auth);
    assert_eq!(res_pw.failed.as_ref().unwrap().error_code, Some(Code::DatabaseAuthFailed));
}

#[tokio::test]
async fn auth_timeout_reports_auth_step() {
    let f = Fixture::new().await;
    let srv = FakePg::start(FakePgConfig { hang_before_auth: true, ..Default::default() }).await;
    let input = TestInput { draft: test_draft(srv.addr.port(), SslMode::Disable, Auth::None), ..TestInput::default() };
    let res =
        f.db.test_connection(input, CancellationToken::new(), |ev| {
            if ev.step == TestStep::Tcp && ev.status == TestStepStatus::Ok {
                tokio::time::pause();
            }
        })
        .await
        .unwrap();
    tokio::time::resume();
    assert!(!res.ok);
    let failed = res.failed.as_ref().unwrap();
    assert_eq!(failed.step, TestStep::Auth);
    assert_eq!(failed.error_code, Some(Code::DatabaseTimeout));
}
