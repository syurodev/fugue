//! Additional rule tests for FUG-672 part 3a: running-never-idle, save cancels running session,
//! lock cancels opening session, 16-session cap while opening, TLS CancelRequest, and multi-statement
//! 24 MiB response cap.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use rcgen::{CertificateParams, KeyPair, SanType};
use rustls::pki_types::PrivateKeyDer;
use tokio::sync::Notify;

use super::fake_pg_ext::{ExtAction, ExtConfig, ExtSsl, FakePgExt};
use super::{code, draft, Fixture};
use crate::{Auth, Draft, RunInput, SaveMode, SslChoice, SslMode, MAX_SESSIONS_PER_CONNECTION, SESSION_IDLE_TIMEOUT};

fn pg_draft(name: &str, port: u16, label: &str) -> Draft {
    let mut d = draft(name);
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.settings.env_label = label.to_owned();
    d.ssl_mode = SslChoice::Mode(SslMode::Disable);
    d.auth = Some(Auth::None);
    d.save_mode = Some(SaveMode::Never);
    d
}

fn run_in(session_id: &str, sql: &str) -> RunInput {
    RunInput {
        session_id: session_id.to_owned(),
        workspace_id: String::new(),
        sql: sql.to_owned(),
        page_rows: 500,
        acknowledged_warning: false,
    }
}

#[tokio::test]
async fn rule2_running_session_is_never_idle_and_save_sends_cancel() {
    let started = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        query_started: Some(Arc::clone(&started)),
        ..ExtConfig::new(|sql| {
            if sql.starts_with("WAIT") {
                ExtAction::WaitCancel
            } else {
                ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "SELECT 1".to_owned() }
            }
        })
    })
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("r2-more", pg.addr.port(), "dev"), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    // Advance injected clock > 30 min while a statement is running; it must NOT close for idle.
    let (db_c, sid) = (Arc::clone(&f.db), sess.session_id.clone());
    let q = tokio::spawn(async move { db_c.run_query(run_in(&sid, "WAIT")).await });
    started.notified().await;
    f.clock.advance(SESSION_IDLE_TIMEOUT + Duration::from_secs(60));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(f.db.sessions.live_count(), 1, "running statement must never close for idle");

    // Saving the connection closes the running session and sends CancelRequest.
    let mut updated = pg_draft("r2-more", pg.addr.port(), "dev");
    updated.id = c.id.clone();
    updated.settings.comment = "edited".to_owned();
    f.save(updated, "").await.unwrap();
    let _ = q.await.unwrap();
    assert!(!pg.cancels().is_empty(), "save must cancel a running session");
    assert_eq!(f.db.sessions.live_count(), 0);
    f.db.close().await;
}

#[tokio::test]
async fn rule2_and_rule10_opening_sessions_count_and_cancel_on_lock() {
    let seen = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        // First connection opens the pool; subsequent connections wait in startup.
        hang_after_n_conns: Some(1),
        startup_seen: Some(Arc::clone(&seen)),
        release_startup: Some(Arc::clone(&release)),
        ..ExtConfig::new(|_| ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "SELECT 1".to_owned() })
    })
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("r10-open", pg.addr.port(), "dev"), "").await.unwrap();
    // Warm the pool first so all 16 opening sessions hang on `open_dedicated`.
    let _lease = f.db.acquire(&c.id, "").await.unwrap();

    let mut tasks = Vec::new();
    for _ in 0..MAX_SESSIONS_PER_CONNECTION {
        let (db_c, cid) = (Arc::clone(&f.db), c.id.clone());
        tasks.push(tokio::spawn(async move { db_c.open_session(&cid, "", "").await }));
    }
    seen.notified().await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(code(f.db.open_session(&c.id, "", "").await), Code::DatabaseSessionLimit);

    // Vault lock cancels all opening sessions cleanly.
    f.vault.lock();
    release.notify_waiters();
    for t in tasks {
        let res = t.await.unwrap();
        assert!(res.is_err(), "opening session must fail after vault lock");
    }
    assert_eq!(f.db.sessions.live_count(), 0);
    f.db.close().await;
}

#[tokio::test]
async fn rule5_tls_cancel_request_uses_tls() {
    let key = KeyPair::generate().unwrap();
    let mut params = CertificateParams::new(vec![]).unwrap();
    params.subject_alt_names = vec![SanType::IpAddress("127.0.0.1".parse().unwrap())];
    let cert = params.self_signed(&key).unwrap();
    let cert_der = cert.der().clone();
    let key_der = PrivateKeyDer::Pkcs8(key.serialize_der().into());
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let server_cfg = Arc::new(
        rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert_der.clone()], key_der)
            .unwrap(),
    );
    let dir = std::env::temp_dir().join(format!("fugue-pg-ext-ca-{}.pem", std::process::id()));
    let b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, cert_der.as_ref());
    std::fs::write(&dir, format!("-----BEGIN CERTIFICATE-----\n{b64}\n-----END CERTIFICATE-----\n")).unwrap();

    let started = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        ssl: ExtSsl::Accept { config: server_cfg },
        query_started: Some(Arc::clone(&started)),
        ..ExtConfig::new(|_| ExtAction::WaitCancel)
    })
    .await;
    let f = Fixture::new().await;
    let mut d = pg_draft("r5-tls", pg.addr.port(), "dev");
    d.ssl_mode = SslChoice::Mode(SslMode::VerifyFull);
    d.settings.ssl_ca_path = dir.to_string_lossy().into_owned();
    let c = f.save(d, "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let (db_c, sid) = (Arc::clone(&f.db), sess.session_id.clone());
    let q = tokio::spawn(async move { db_c.run_query(run_in(&sid, "WAIT")).await });
    started.notified().await;
    assert!(f.db.cancel_query(&sess.session_id, "").await.unwrap());
    let out = q.await.unwrap().unwrap();
    assert_eq!(out.results[0].error.as_ref().unwrap().error_code, Code::Canceled);
    assert_eq!(pg.obs.lock().unwrap().cancel_was_tls, vec![true]);

    f.db.close().await;
    let _ = std::fs::remove_file(&dir);
}

#[tokio::test]
async fn rule11_multi_statement_run_stays_under_24mb_with_all_outcomes() {
    let pg = FakePgExt::start(ExtConfig::new(|_| ExtAction::ManyRows { oid: 25, count: 160, cell_len: 64 * 1024, fill: b'q' })).await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("r11-multi", pg.addr.port(), "dev"), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let out = f.db.run_query(run_in(&sess.session_id, "SELECT 1; SELECT 2; SELECT 3")).await.unwrap();
    assert_eq!(out.results.len(), 3, "every statement that ran must keep its outcome");
    assert!(out.results.iter().all(|r| r.error.is_none()));
    assert!(out.results[2].has_more && !out.results[2].cut, "last Read statement pages cleanly under 24 MiB");
    let total_text: usize = out.results.iter().flat_map(|r| &r.rows).flat_map(|r| r.iter()).map(|v| v.text.len()).sum();
    assert!(total_text < 24 * 1024 * 1024);
    f.db.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn rule4_cancel_between_statements_stops_second_statement() {
    let pg = FakePgExt::start(ExtConfig::new(|_| ExtAction::Rows {
        cols: Vec::new(),
        rows: Vec::new(),
        notices: Vec::new(),
        tag: "SELECT 1".to_owned(),
    }))
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("r4-between", pg.addr.port(), "dev"), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let (reached_tx, reached_rx) = tokio::sync::oneshot::channel();
    let (resume_tx, resume_rx) = tokio::sync::oneshot::channel();
    let (db_c, sid) = (Arc::clone(&f.db), sess.session_id.clone());
    f.db.sessions.set_between_stmt_hook(move || {
        let _ = reached_tx.send(());
        let _ = futures_block_wait(resume_rx);
    });
    let q = tokio::spawn(async move { db_c.run_query(run_in(&sid, "SELECT 1; SELECT 2")).await });
    reached_rx.await.unwrap();
    let enqueued = f.db.sessions.cancel_enqueued.notified();
    tokio::pin!(enqueued);
    enqueued.as_mut().enable();
    let (db_cancel, sid_cancel) = (Arc::clone(&f.db), sess.session_id.clone());
    let cancel_task = tokio::spawn(async move { db_cancel.cancel_query(&sid_cancel, "").await });
    tokio::time::timeout(Duration::from_secs(5), enqueued).await.unwrap();
    let _ = resume_tx.send(());
    assert!(cancel_task.await.unwrap().unwrap());
    let out = q.await.unwrap().unwrap();
    assert_eq!(out.results.len(), 2);
    assert!(out.results[0].error.is_none());
    assert_eq!(out.results[1].error.as_ref().unwrap().error_code, Code::Canceled);
    assert_eq!(pg.queries().len(), 1, "second statement must never start when canceled between statements");
    f.db.close().await;
}

fn futures_block_wait(rx: tokio::sync::oneshot::Receiver<()>) -> Result<(), ()> {
    tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(rx)).map_err(|_| ())
}
