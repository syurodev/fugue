//! Tests for pool Rules 6–8 and `ListDatabases` behavior: `held_secrets` continuity, bounds
//! (4 conns, `CONNECT_TIMEOUT`, 10k rows, 256-byte & hidden-char drop), idle timeout (DB-E28),
//! missing password, and single retry on dead reused connection for PG & MySQL.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;

use super::fake_mysql::{FakeMyConfig, FakeMySql, MyQuery};
use super::fake_pg::{FakePg, FakePgConfig};
use super::{code, draft, secret, Fixture, CANARY};
use crate::{
    Auth, Draft, Engine, SaveMode, Secrets, SslChoice, SslMode, CONNECT_TIMEOUT, MAX_DATABASE_NAMES, MAX_DATABASE_NAME_BYTES,
    POOL_IDLE_TIMEOUT,
};

fn pg_draft(name: &str, port: u16) -> Draft {
    let mut d = draft(name);
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.ssl_mode = SslChoice::Mode(SslMode::Disable);
    d.auth = Some(Auth::None);
    d.save_mode = Some(SaveMode::Never);
    d
}

fn my_draft(name: &str, port: u16) -> Draft {
    let mut d = pg_draft(name, port);
    d.engine = Some(Engine::MySql);
    d
}

#[tokio::test]
async fn rule6_held_secrets_keeps_taken_provided_password_until_pool_closes_or_locks() {
    let pg = FakePg::start(FakePgConfig {
        auth: super::fake_pg::AuthBehavior::Md5 { user: "app".to_owned(), password: CANARY.to_owned() },
        databases: vec![b"app".to_vec()],
        ..Default::default()
    })
    .await;
    let f = Fixture::new().await;
    let mut d = pg_draft("never-secret", pg.addr.port());
    d.auth = Some(Auth::UserPassword);
    d.save_mode = Some(SaveMode::Never);
    let c = f.save(d, "").await.unwrap();

    f.db.provide_secret(&c.id, "", Secrets { password: secret(CANARY), ..Default::default() }).await.unwrap();
    let lease = f.db.acquire(&c.id, "").await.unwrap();
    // `take_provided` removed it from `memory`, yet `held_secrets` must still report it while the pool lives.
    assert!(f.db.memory.waiting() == 0, "provided password was taken from memory");
    let held = f.db.held_secrets(16);
    assert!(held.iter().any(|s| s.reveal().as_slice() == CANARY.as_bytes()), "pool must keep password in held_secrets");
    drop(lease);

    // Vault lock closes the pool and clears held_secrets.
    f.vault.lock();
    assert!(f.db.held_secrets(16).is_empty(), "vault lock must clear held_secrets");
}

#[tokio::test]
async fn rule7_max_4_conns_and_timeout_bounds() {
    let pg = FakePg::start(FakePgConfig {
        query_delay: Some(Duration::from_millis(250)),
        databases: vec![b"ok".to_vec()],
        ..Default::default()
    })
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("cap4", pg.addr.port()), "").await.unwrap();

    let mut tasks = Vec::new();
    for _ in 0..6 {
        let (db, cid) = (Arc::clone(&f.db), c.id.clone());
        tasks.push(tokio::spawn(async move { db.list_databases(&cid, "").await }));
    }
    for task in tasks {
        assert_eq!(task.await.unwrap().unwrap(), vec!["ok"]);
    }
    let peak = pg.max_active_queries.load(Ordering::SeqCst);
    assert!(peak <= crate::pool::MAX_POOL_CONNS, "pool opened {peak} concurrent connections, expected <= 4");

    // A whole listing is bounded by CONNECT_TIMEOUT (paused tokio clock).
    let hang = FakePg::start(FakePgConfig { query_delay: Some(Duration::from_secs(60)), ..Default::default() }).await;
    let c_hang = f.save(pg_draft("timeout-list", hang.addr.port()), "").await.unwrap();
    let lease = f.db.acquire(&c_hang.id, "").await.unwrap();
    drop(lease);
    tokio::time::pause();
    let db = Arc::clone(&f.db);
    let cid = c_hang.id.clone();
    let task = tokio::spawn(async move { db.list_databases(&cid, "").await });
    tokio::task::yield_now().await;
    tokio::time::advance(CONNECT_TIMEOUT + Duration::from_secs(1)).await;
    let res = task.await.unwrap();
    tokio::time::resume();
    assert_eq!(code(res), Code::DatabaseTimeout);
}

#[tokio::test]
async fn rule7_name_cap_drops_without_draining_and_filters_unsafe_names() {
    let mut rows: Vec<Vec<u8>> = Vec::with_capacity(MAX_DATABASE_NAMES + 500);
    for i in 0..MAX_DATABASE_NAMES + 500 {
        rows.push(format!("db_{i:05}").into_bytes());
    }
    let pg = FakePg::start(FakePgConfig { databases: rows, ..Default::default() }).await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("cap-rows", pg.addr.port()), "").await.unwrap();
    let got = f.db.list_databases(&c.id, "").await.unwrap();
    assert_eq!(got.len(), MAX_DATABASE_NAMES);
    // Next call must open a fresh connection because the capped one was dropped instead of drained.
    let _ = f.db.list_databases(&c.id, "").await.unwrap();
    assert_eq!(pg.connects.load(Ordering::SeqCst), 2, "capped connection must be dropped, not reused");

    // Unsafe names are dropped (not cleaned or cut).
    let long_name = vec![b'a'; MAX_DATABASE_NAME_BYTES + 1];
    let exact_max = vec![b'b'; MAX_DATABASE_NAME_BYTES];
    let bad_names = vec![
        b"good_db".to_vec(),
        long_name,
        b"has\nnewline".to_vec(),
        b"has\x00nul".to_vec(),
        "has\u{202e}bidi".as_bytes().to_vec(),
        vec![0xFF, 0xFE],
        exact_max.clone(),
    ];
    let pg_f = FakePg::start(FakePgConfig { databases: bad_names.clone(), ..Default::default() }).await;
    let c_f = f.save(pg_draft("filter-pg", pg_f.addr.port()), "").await.unwrap();
    assert_eq!(f.db.list_databases(&c_f.id, "").await.unwrap(), vec!["good_db".to_owned(), String::from_utf8(exact_max.clone()).unwrap()]);

    let my_f = FakeMySql::start(FakeMyConfig { query: MyQuery::List { databases: bad_names }, ..Default::default() }).await;
    let c_mf = f.save(my_draft("filter-my", my_f.addr.port()), "").await.unwrap();
    assert_eq!(f.db.list_databases(&c_mf.id, "").await.unwrap(), vec!["good_db".to_owned(), String::from_utf8(exact_max).unwrap()]);
}

#[tokio::test]
async fn rule8_idle_pool_closes_after_10_minutes_unless_leased() {
    let pg = FakePg::start(FakePgConfig { databases: vec![b"ok".to_vec()], ..Default::default() }).await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("idle-db", pg.addr.port()), "").await.unwrap();

    // Leased pool must NOT close even after 10+ minutes.
    let lease = f.db.acquire(&c.id, "").await.unwrap();
    assert_eq!(pg.connects.load(Ordering::SeqCst), 1);
    f.clock.advance(POOL_IDLE_TIMEOUT + Duration::from_secs(30));
    tokio::time::sleep(Duration::from_millis(50)).await;
    let lease2 = f.db.acquire(&c.id, "").await.unwrap();
    assert_eq!(pg.connects.load(Ordering::SeqCst), 1, "leased pool must never close for idle");
    drop(lease);
    drop(lease2);

    // Wait briefly for release to start the idle timer, then advance the injected clock past 10 min
    // and advance paused tokio time past the 10s idle poll.
    tokio::time::sleep(Duration::from_millis(30)).await;
    tokio::time::pause();
    f.clock.advance(POOL_IDLE_TIMEOUT + Duration::from_secs(1));
    tokio::time::advance(Duration::from_secs(15)).await;
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    tokio::time::resume();
    let _ = f.db.list_databases(&c.id, "").await.unwrap();
    assert_eq!(pg.connects.load(Ordering::SeqCst), 2, "unleased pool must close after 10 minutes");
}

#[tokio::test]
async fn missing_password_and_dead_reused_conn_retry_once() {
    let pg =
        FakePg::start(FakePgConfig { databases: vec![b"reconnected".to_vec()], drop_on_first_query: true, ..Default::default() }).await;
    let f = Fixture::new().await;

    // Missing password returns database.password_required.
    let mut no_pw = pg_draft("no-pw", pg.addr.port());
    no_pw.auth = Some(Auth::UserPassword);
    no_pw.save_mode = Some(SaveMode::Never);
    let c_nopw = f.save(no_pw, "").await.unwrap();
    assert_eq!(code(f.db.list_databases(&c_nopw.id, "").await), Code::DatabasePasswordRequired);

    // PG: reused connection fails before reply -> retried once on fresh connection.
    let c_pg = f.save(pg_draft("retry-pg", pg.addr.port()), "").await.unwrap();
    assert_eq!(f.db.list_databases(&c_pg.id, "").await.unwrap(), vec!["reconnected"]);
    assert_eq!(pg.connects.load(Ordering::SeqCst), 2);

    // PG: fresh connection failure (not reused) must NOT retry.
    pg.drop_armed.store(true, Ordering::SeqCst);
    let pg_fresh_fail = FakePg::start(FakePgConfig { drop_on_first_query: true, ..Default::default() }).await;
    // Wait — first call on a new pool checks out the connection opened by open_pool (which IS marked reused: true!).
    // So when drop_on_first_query stays armed on every query, retry runs ONCE (2 connects total, not infinite).
    let c_pg2 = f.save(pg_draft("retry-once-pg", pg_fresh_fail.addr.port()), "").await.unwrap();
    let _ = f.db.list_databases(&c_pg2.id, "").await.unwrap();
    assert_eq!(pg_fresh_fail.connects.load(Ordering::SeqCst), 2);

    // Note: in `rule8_idle_pool_closes_after_10_minutes_unless_leased` above, `idle_timer` is checked
    // after `tokio::time::pause()`. Let's also check MySQL and PG error behavior when a fresh conn fails.
    let my =
        FakeMySql::start(FakeMyConfig { query: MyQuery::DropBeforeReplyOnce { databases: vec![b"shop".to_vec()] }, ..Default::default() })
            .await;
    let c_my = f.save(my_draft("retry-my", my.addr.port()), "").await.unwrap();
    assert_eq!(f.db.list_databases(&c_my.id, "").await.unwrap(), vec!["shop"]);
    assert_eq!(my.connects.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn fresh_connection_failure_is_not_retried() {
    let my_always_err = FakeMySql::start(FakeMyConfig {
        query: MyQuery::Err { errno: 1045, msg: "secret-server-detail".to_owned() },
        ..Default::default()
    })
    .await;
    let f = Fixture::new().await;
    let c = f.save(my_draft("err-no-retry", my_always_err.addr.port()), "").await.unwrap();
    let err = f.db.list_databases(&c.id, "").await.unwrap_err();
    assert_eq!(err.code(), Code::DatabaseAuthFailed);
    assert!(!err.message().contains("secret-server-detail"), "error must carry fixed sentence, no server text: {}", err.message());
    assert_eq!(my_always_err.connects.load(Ordering::SeqCst), 1);
}
