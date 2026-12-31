//! Additional tests for PR #764 fix round: hostile RSA keys, query-time error steps,
//! RSA round-trip decryption, auth switch ordering, and `CLIENT_DEPRECATE_EOF` termination.

use std::net::SocketAddr;
use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use super::fake_mysql::{FakeMyConfig, FakeMySql, MyAuth, MyQuery};
use super::fake_mysql_rsa::{synthetic_rsa_pem, TestRsaKey};
use super::{draft, secret, Fixture, CANARY};
use crate::{Auth, Draft, Engine, Secrets, SslChoice, SslMode, StepEvent, TestInput, TestResult, TestStep, TestStepStatus};

fn my_draft(port: u16, ssl_mode: SslMode, auth: Auth) -> Draft {
    let mut d = draft("my-more");
    d.engine = Some(Engine::MySql);
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.ssl_mode = SslChoice::Mode(ssl_mode);
    d.auth = Some(auth);
    d
}

async fn run_my(f: &Fixture, d: Draft, pw: &str) -> Result<(Vec<StepEvent>, TestResult), Error> {
    let mut events = Vec::new();
    let input = TestInput {
        draft: d,
        workspace_id: String::new(),
        secrets: Secrets { password: secret(pw), ..Secrets::default() },
        pending_id: String::new(),
    };
    let res = f.db.test_connection(input, CancellationToken::new(), |ev| events.push(ev)).await?;
    Ok((events, res))
}

#[tokio::test]
async fn item1_hostile_server_rsa_keys_are_refused_without_panicking() {
    let f = Fixture::new().await;
    let valid_key = TestRsaKey::generate();
    let cases = [
        ("empty", Vec::new(), CANARY.to_owned()),
        ("empty_pem_body", b"-----BEGIN PUBLIC KEY-----\n-----END PUBLIC KEY-----\n".to_vec(), CANARY.to_owned()),
        ("malformed", b"-----BEGIN PUBLIC KEY-----\nnot-base64!!\n-----END PUBLIC KEY-----\n".to_vec(), CANARY.to_owned()),
        ("over_4kib", vec![b'A'; 4 * 1024 + 1], CANARY.to_owned()),
        ("modulus_1024", synthetic_rsa_pem(128, &[0x01, 0x00, 0x01]), CANARY.to_owned()),
        ("modulus_9000", synthetic_rsa_pem(1125, &[0x01, 0x00, 0x01]), CANARY.to_owned()),
        ("huge_exponent", synthetic_rsa_pem(256, &[0x01, 0x00, 0x00, 0x00, 0x01]), CANARY.to_owned()),
        // k = 256, max plain = 256 - 42 = 214, password + NUL = 215 bytes (k - 41).
        ("password_k_minus_41", valid_key.pub_pem.clone(), "x".repeat(214)),
    ];
    for (label, pem, pw) in cases {
        let srv =
            FakeMySql::start(FakeMyConfig { plugin: "sha256_password".to_owned(), auth: MyAuth::HostileRsaPem(pem), ..Default::default() })
                .await;
        let (_, res) = run_my(&f, my_draft(srv.addr.port(), SslMode::Disable, Auth::UserPassword), &pw).await.unwrap();
        assert!(!res.ok, "case {label} must fail");
        let failed = res.failed.unwrap();
        assert_eq!(failed.step, TestStep::Auth, "case {label}");
        assert_eq!(failed.error_code, Some(Code::DatabaseAuthFailed), "case {label}");
    }
}

#[tokio::test]
async fn item2_query_errors_report_query_step_for_mysql_and_postgres() {
    let f = Fixture::new().await;
    for (errno, expected_code) in [
        (1044, Code::DatabaseAuthFailed),
        (1045, Code::DatabaseAuthFailed),
        (1049, Code::DatabaseDBNotFound),
        (1130, Code::DatabaseAuthFailed),
    ] {
        let srv =
            FakeMySql::start(FakeMyConfig { query: MyQuery::Err { errno, msg: format!("err {errno} {CANARY}") }, ..Default::default() })
                .await;
        let (events, res) = run_my(&f, my_draft(srv.addr.port(), SslMode::Disable, Auth::UserPassword), CANARY).await.unwrap();
        assert!(events.iter().any(|e| e.step == TestStep::Auth && e.status == TestStepStatus::Ok));
        assert!(events.iter().any(|e| e.step == TestStep::Database && e.status == TestStepStatus::Ok));
        let failed = res.failed.unwrap();
        assert_eq!(failed.step, TestStep::Query, "mysql errno {errno} must stay at Query");
        assert_eq!(failed.error_code, Some(expected_code));
        assert!(!res.server_message.contains(CANARY));
    }

    // Minimal fake PG server returning SQLSTATE 28000 or 3D000 during SELECT 1.
    for (sqlstate, expected_code) in [("28000", Code::DatabaseAuthFailed), ("3D000", Code::DatabaseDBNotFound)] {
        let addr = spawn_pg_query_err(sqlstate).await;
        let mut d = draft("pg-qerr");
        d.settings.host = "127.0.0.1".to_owned();
        d.port = u32::from(addr.port());
        d.ssl_mode = SslChoice::Mode(SslMode::Disable);
        d.auth = Some(Auth::None);
        let mut events = Vec::new();
        let input = TestInput { draft: d, ..TestInput::default() };
        let res = f.db.test_connection(input, CancellationToken::new(), |ev| events.push(ev)).await.unwrap();
        assert!(events.iter().any(|e| e.step == TestStep::Auth && e.status == TestStepStatus::Ok));
        assert!(events.iter().any(|e| e.step == TestStep::Database && e.status == TestStepStatus::Ok));
        let failed = res.failed.unwrap();
        assert_eq!(failed.step, TestStep::Query, "pg sqlstate {sqlstate} must stay at Query");
        assert_eq!(failed.error_code, Some(expected_code));
    }
}

async fn spawn_pg_query_err(sqlstate: &'static str) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        if let Ok((mut s, _)) = listener.accept().await {
            let mut hdr = [0u8; 8];
            if s.read_exact(&mut hdr).await.is_err() {
                return;
            }
            let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
            if len > 8 {
                let mut rest = vec![0u8; len - 8];
                let _ = s.read_exact(&mut rest).await;
            }
            let _ = s.write_all(&[b'R', 0, 0, 0, 8, 0, 0, 0, 0]).await;
            let _ = s.write_all(&[b'Z', 0, 0, 0, 5, b'I']).await;
            let _ = s.flush().await;
            let mut qhdr = [0u8; 5];
            if s.read_exact(&mut qhdr).await.is_err() {
                return;
            }
            let qlen = u32::from_be_bytes([qhdr[1], qhdr[2], qhdr[3], qhdr[4]]) as usize;
            let mut qbody = vec![0u8; qlen.saturating_sub(4)];
            let _ = s.read_exact(&mut qbody).await;
            let mut err = Vec::new();
            err.extend_from_slice(b"C");
            err.extend_from_slice(sqlstate.as_bytes());
            err.extend_from_slice(b"\0Mboom\0\0");
            let elen = u32::try_from(err.len() + 4).unwrap();
            let mut frame = vec![b'E'];
            frame.extend_from_slice(&elen.to_be_bytes());
            frame.extend_from_slice(&err);
            let _ = s.write_all(&frame).await;
            let _ = s.write_all(&[b'Z', 0, 0, 0, 5, b'I']).await;
            let _ = s.flush().await;
        }
    });
    addr
}

#[tokio::test]
async fn item4_rsa_round_trip_and_sha256_tls() {
    let f = Fixture::new().await;
    let key = Arc::new(TestRsaKey::generate());

    // caching_sha2_password full auth over direct loopback with real RSA-OAEP SHA-1 round trip.
    let s_cache = FakeMySql::start(FakeMyConfig {
        plugin: "caching_sha2_password".to_owned(),
        auth: MyAuth::CachingSha2FullRsa(Arc::clone(&key)),
        ..Default::default()
    })
    .await;
    let (_, res) = run_my(&f, my_draft(s_cache.addr.port(), SslMode::Disable, Auth::UserPassword), CANARY).await.unwrap();
    assert!(res.ok, "caching_sha2 rsa failed: {:?}", res.failed);
    let obs = s_cache.wait_observed().await;
    assert!(obs.got_rsa_key_request);
    assert_eq!(obs.decrypted_secret.as_deref(), Some(CANARY.as_bytes()));

    // sha256_password over direct loopback with real RSA-OAEP SHA-1 round trip.
    let s_256 =
        FakeMySql::start(FakeMyConfig { plugin: "sha256_password".to_owned(), auth: MyAuth::Sha256Rsa(key), ..Default::default() }).await;
    let (_, res) = run_my(&f, my_draft(s_256.addr.port(), SslMode::Disable, Auth::UserPassword), CANARY).await.unwrap();
    assert!(res.ok, "sha256 rsa failed: {:?}", res.failed);
    let obs = s_256.wait_observed().await;
    assert!(obs.got_rsa_key_request);
    assert_eq!(obs.decrypted_secret.as_deref(), Some(CANARY.as_bytes()));

    // sha256_password over TLS (require without CA) sends password inside TLS.
    let s_tls =
        FakeMySql::start(FakeMyConfig { plugin: "sha256_password".to_owned(), tls: true, auth: MyAuth::Sha256Tls, ..Default::default() })
            .await;
    let (_, res) = run_my(&f, my_draft(s_tls.addr.port(), SslMode::Require, Auth::UserPassword), CANARY).await.unwrap();
    assert!(res.ok, "sha256 tls failed: {:?}", res.failed);
    let obs = s_tls.wait_observed().await;
    assert!(obs.got_ssl_request);
    assert!(!obs.got_rsa_key_request);
    assert_eq!(obs.decrypted_secret.as_deref(), Some(CANARY.as_bytes()));
}

#[tokio::test]
async fn item6_and_item8_switch_order_ed25519_nonce_and_long_deprecate_eof() {
    let f = Fixture::new().await;

    // AuthSwitchRequest after AuthMoreData must be refused.
    let s_sw = FakeMySql::start(FakeMyConfig {
        plugin: "caching_sha2_password".to_owned(),
        auth: MyAuth::SwitchAfterMoreData,
        ..Default::default()
    })
    .await;
    let (_, res) = run_my(&f, my_draft(s_sw.addr.port(), SslMode::Disable, Auth::UserPassword), CANARY).await.unwrap();
    assert_eq!(res.failed.unwrap().error_code, Some(Code::DatabaseAuthFailed));

    // AuthSwitchRequest to client_ed25519 with non-32-byte nonce must be refused without replying.
    let s_ed = FakeMySql::start(FakeMyConfig { auth: MyAuth::Ed25519BadNonceSwitch, ..Default::default() }).await;
    let (_, res) = run_my(&f, my_draft(s_ed.addr.port(), SslMode::Disable, Auth::UserPassword), CANARY).await.unwrap();
    assert_eq!(res.failed.unwrap().error_code, Some(Code::DatabaseAuthFailed));
    assert!(!s_ed.wait_observed().await.got_after_bad_switch);

    // CLIENT_DEPRECATE_EOF accepts a 12-byte 0xFE row terminator.
    let s_eof = FakeMySql::start(FakeMyConfig {
        deprecate_eof: true,
        query: MyQuery::LongDeprecateEof { version: "8.4.0-longeof".to_owned() },
        ..Default::default()
    })
    .await;
    let (_, res) = run_my(&f, my_draft(s_eof.addr.port(), SslMode::Disable, Auth::UserPassword), CANARY).await.unwrap();
    assert!(res.ok, "long deprecate_eof failed: {:?}", res.failed);
    assert_eq!(res.server_version, "8.4.0-longeof");
}
