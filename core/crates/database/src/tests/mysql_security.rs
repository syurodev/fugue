//! Security, error mapping, timeout, and leftover tests for MySQL/MariaDB `TestConnection`.

use std::net::SocketAddr;
use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use fugue_storage::rusqlite::Connection as Sqlite;
use mysql_common::constants::CapabilityFlags;
use rcgen::{CertificateParams, KeyPair};
use tokio_util::sync::CancellationToken;

use super::fake_mysql::{FakeMyConfig, FakeMySql, MyAuth, MyGreeting, MyQuery};
use super::{draft, global, secret, Fixture, CANARY};
use crate::{
    Answer, Auth, Draft, Engine, SaveInput, SaveMode, Scope, Secrets, SshConfigs, SslChoice, SslMode, StepEvent, TestInput, TestResult,
    TestStep, TestStepStatus, TunnelForward,
};

const NEEDS_TLS_MSG: &str = "this server's authentication needs SSL mode require or stronger";

fn my_draft(port: u16, ssl_mode: SslMode, auth: Auth) -> Draft {
    let mut d = draft("my-test");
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

struct LoopbackTunnelSsh(SocketAddr);

impl SshConfigs for LoopbackTunnelSsh {
    fn scope(&self, _conn: &Sqlite, _config_id: &str, _workspace_id: &str) -> Result<Scope, Error> {
        Ok(global())
    }

    fn forward<'a>(
        &'a self,
        _config_id: &'a str,
        _workspace_id: &'a str,
        _host: &'a str,
        _port: u16,
    ) -> Answer<'a, Result<TunnelForward, Error>> {
        let addr = self.0;
        Box::pin(async move { Ok(TunnelForward::new(addr, ())) })
    }
}

#[tokio::test]
async fn rule1_forbidden_caps_and_local_infile_refused() {
    let f = Fixture::new().await;
    let srv = FakeMySql::start(FakeMyConfig { query: MyQuery::LocalInfile, ..Default::default() }).await;
    let (_, res) = run_my(&f, my_draft(srv.addr.port(), SslMode::Disable, Auth::UserPassword), CANARY).await.unwrap();
    assert!(!res.ok);
    assert_eq!(res.failed.unwrap().step, TestStep::Query);
    let obs = srv.wait_observed().await;
    let forbidden = CapabilityFlags::CLIENT_LOCAL_FILES
        | CapabilityFlags::CLIENT_MULTI_STATEMENTS
        | CapabilityFlags::CLIENT_MULTI_RESULTS
        | CapabilityFlags::CLIENT_PS_MULTI_RESULTS
        | CapabilityFlags::CLIENT_COMPRESS
        | CapabilityFlags::CLIENT_ZSTD_COMPRESSION_ALGORITHM;
    assert_eq!(obs.client_caps & forbidden.bits(), 0, "client announced forbidden caps: {:#x}", obs.client_caps);
    assert!(!obs.got_packet_after_local_infile, "client replied to LOCAL INFILE");
}

#[tokio::test]
async fn rule2_refuses_hostile_plugins_without_sending_password() {
    let f = Fixture::new().await;
    for plugin in ["mysql_clear_password", "mysql_old_password", "dialog", "parsec", "evil_plugin"] {
        let srv = FakeMySql::start(FakeMyConfig { plugin: plugin.to_owned(), ..Default::default() }).await;
        let (_, res) = run_my(&f, my_draft(srv.addr.port(), SslMode::Disable, Auth::UserPassword), CANARY).await.unwrap();
        assert!(!res.ok, "plugin {plugin} must be refused");
        assert_eq!(res.failed.unwrap().error_code, Some(Code::DatabaseAuthFailed));
        assert!(!srv.wait_observed().await.saw_auth_payload, "sent password bytes for {plugin}");

        let sw = FakeMySql::start(FakeMyConfig { auth: MyAuth::HostilePlugin(plugin), ..Default::default() }).await;
        let (_, res) = run_my(&f, my_draft(sw.addr.port(), SslMode::Disable, Auth::None), "").await.unwrap();
        assert!(!res.ok, "switch to {plugin} must be refused");
        assert_eq!(res.failed.unwrap().error_code, Some(Code::DatabaseAuthFailed));
        assert!(!sw.wait_observed().await.saw_auth_payload, "sent password bytes on switch to {plugin}");
    }
}

#[tokio::test]
async fn rule2_refuses_second_switch_old_switch_and_out_of_order_more_data() {
    let f = Fixture::new().await;
    let cases = [
        ("mysql_native_password", MyAuth::DoubleSwitch),
        ("mysql_native_password", MyAuth::OldAuthSwitch),
        ("mysql_native_password", MyAuth::OutOfOrderMoreData),
        ("caching_sha2_password", MyAuth::RepeatedFullAuth),
        ("caching_sha2_password", MyAuth::MoreDataAfterFastAuth),
    ];
    for (plugin, auth) in cases {
        let srv = FakeMySql::start(FakeMyConfig { plugin: plugin.to_owned(), auth, ..Default::default() }).await;
        let (_, res) = run_my(&f, my_draft(srv.addr.port(), SslMode::Disable, Auth::UserPassword), CANARY).await.unwrap();
        assert!(!res.ok, "expected failure for {plugin}");
        let failed = res.failed.unwrap();
        assert_eq!(failed.step, TestStep::Auth);
        assert_eq!(failed.error_code, Some(Code::DatabaseAuthFailed));
    }
}

#[tokio::test]
async fn rule3_no_cleartext_outside_tls_and_rsa_only_on_direct_loopback() {
    // 1. Direct loopback without TLS asks for RSA key (does NOT fail with needs-TLS).
    let f = Fixture::new().await;
    let srv_sha2 = FakeMySql::start(FakeMyConfig {
        plugin: "caching_sha2_password".to_owned(),
        auth: MyAuth::CachingSha2Full { send_rsa_key: false },
        ..Default::default()
    })
    .await;
    let _ = run_my(&f, my_draft(srv_sha2.addr.port(), SslMode::Disable, Auth::UserPassword), CANARY).await.unwrap();
    assert!(srv_sha2.wait_observed().await.got_rsa_key_request, "direct loopback should request RSA key");

    // 2. Through an SSH tunnel without TLS, MUST refuse with needs-TLS message and NOT request RSA key.
    let srv_tun = FakeMySql::start(FakeMyConfig {
        plugin: "caching_sha2_password".to_owned(),
        auth: MyAuth::CachingSha2Full { send_rsa_key: false },
        ..Default::default()
    })
    .await;
    let ft = Fixture::locked(Some(Arc::new(LoopbackTunnelSsh(srv_tun.addr))));
    ft.unlock().await;
    let mut d = my_draft(srv_tun.addr.port(), SslMode::Disable, Auth::UserPassword);
    d.settings.ssh_config_id = "ssh-global".to_owned();
    let (_, res) = run_my(&ft, d, CANARY).await.unwrap();
    assert!(!res.ok);
    let failed = res.failed.unwrap();
    assert_eq!(failed.step, TestStep::Auth);
    assert_eq!(failed.error_code, Some(Code::DatabaseAuthFailed));
    assert_eq!(res.server_message, NEEDS_TLS_MSG);
    assert!(!srv_tun.wait_observed().await.got_rsa_key_request, "tunnelled connection must not request RSA key");

    // 3. sha256_password without TLS through tunnel also refuses without sending a byte.
    let srv_256 = FakeMySql::start(FakeMyConfig {
        plugin: "sha256_password".to_owned(),
        auth: MyAuth::Sha256 { send_rsa_key: true },
        ..Default::default()
    })
    .await;
    let mut d256 = my_draft(srv_256.addr.port(), SslMode::Disable, Auth::UserPassword);
    d256.settings.ssh_config_id = "ssh-global".to_owned();
    let (_, res256) = run_my(&ft, d256, CANARY).await.unwrap();
    assert!(!res256.ok);
    assert_eq!(res256.server_message, NEEDS_TLS_MSG);
    assert!(!srv_256.wait_observed().await.got_rsa_key_request);

    // 4. Over TLS (require without CA), caching_sha2 full auth sends password inside TLS.
    let tls_srv = FakeMySql::start(FakeMyConfig {
        plugin: "caching_sha2_password".to_owned(),
        tls: true,
        auth: MyAuth::CachingSha2Full { send_rsa_key: false },
        ..Default::default()
    })
    .await;
    let (_, res_tls) = run_my(&f, my_draft(tls_srv.addr.port(), SslMode::Require, Auth::UserPassword), CANARY).await.unwrap();
    assert!(res_tls.ok, "expected ok over TLS: {:?}", res_tls.failed);
    assert!(tls_srv.wait_observed().await.got_ssl_request);
    assert!(!tls_srv.wait_observed().await.got_rsa_key_request);
}

#[tokio::test]
async fn rule4_missing_client_ssl_fails_tls_and_sends_nothing() {
    let f = Fixture::new().await;
    let srv = FakeMySql::start(FakeMyConfig { greeting: MyGreeting::NoSsl, ..Default::default() }).await;
    let (_, res) = run_my(&f, my_draft(srv.addr.port(), SslMode::Require, Auth::UserPassword), CANARY).await.unwrap();
    assert!(!res.ok);
    let failed = res.failed.unwrap();
    assert_eq!(failed.step, TestStep::Ssl);
    assert_eq!(failed.error_code, Some(Code::DatabaseTLSFailed));
    assert!(!srv.wait_observed().await.got_auth_response_after_no_ssl, "sent data after missing CLIENT_SSL");
}

#[tokio::test]
async fn rule5_packet_bounds_split_and_sequence_checked() {
    let f = Fixture::new().await;
    for cfg in [
        FakeMyConfig { greeting: MyGreeting::Oversized, ..Default::default() },
        FakeMyConfig { greeting: MyGreeting::SplitPacket, ..Default::default() },
        FakeMyConfig { query: MyQuery::Oversized, ..Default::default() },
        FakeMyConfig { query: MyQuery::SplitPacket, ..Default::default() },
        FakeMyConfig { query: MyQuery::BadSeq, ..Default::default() },
    ] {
        let srv = FakeMySql::start(cfg).await;
        let (_, res) = run_my(&f, my_draft(srv.addr.port(), SslMode::Disable, Auth::UserPassword), CANARY).await.unwrap();
        assert!(!res.ok);
        assert_eq!(res.failed.unwrap().error_code, Some(Code::DatabaseUnreachable));
    }
}

#[tokio::test]
async fn server_error_mapping_and_canary_scrub() {
    let f = Fixture::new().await;

    // 1130 in place of greeting -> Auth failed, password scrubbed.
    let s1130 = FakeMySql::start(FakeMyConfig { greeting: MyGreeting::Err1130(format!("bad host {CANARY}")), ..Default::default() }).await;
    let (_, res) = run_my(&f, my_draft(s1130.addr.port(), SslMode::Disable, Auth::UserPassword), CANARY).await.unwrap();
    assert_eq!(res.failed.as_ref().unwrap().step, TestStep::Auth);
    assert_eq!(res.failed.as_ref().unwrap().error_code, Some(Code::DatabaseAuthFailed));
    assert!(!res.server_message.contains(CANARY));

    // 1049 on auth -> Auth OK emitted, Database failed with db_not_found.
    let s1049 =
        FakeMySql::start(FakeMyConfig { auth: MyAuth::ErrOnAuth { errno: 1049, msg: "unknown db".to_owned() }, ..Default::default() })
            .await;
    let (events, res) = run_my(&f, my_draft(s1049.addr.port(), SslMode::Disable, Auth::UserPassword), CANARY).await.unwrap();
    assert!(events.iter().any(|e| e.step == TestStep::Auth && e.status == TestStepStatus::Ok));
    assert_eq!(res.failed.as_ref().unwrap().step, TestStep::Database);
    assert_eq!(res.failed.as_ref().unwrap().error_code, Some(Code::DatabaseDBNotFound));

    // 1044 and 1045 -> Auth failed.
    for errno in [1044, 1045] {
        let s = FakeMySql::start(FakeMyConfig { auth: MyAuth::ErrOnAuth { errno, msg: "denied".to_owned() }, ..Default::default() }).await;
        let (_, res) = run_my(&f, my_draft(s.addr.port(), SslMode::Disable, Auth::UserPassword), CANARY).await.unwrap();
        assert_eq!(res.failed.as_ref().unwrap().step, TestStep::Auth);
        assert_eq!(res.failed.as_ref().unwrap().error_code, Some(Code::DatabaseAuthFailed));
    }

    // Generic error during query -> Unreachable, canary scrubbed.
    let sq =
        FakeMySql::start(FakeMyConfig { query: MyQuery::Err { errno: 1146, msg: format!("boom {CANARY}") }, ..Default::default() }).await;
    let (_, res) = run_my(&f, my_draft(sq.addr.port(), SslMode::Disable, Auth::UserPassword), CANARY).await.unwrap();
    assert_eq!(res.failed.as_ref().unwrap().step, TestStep::Query);
    assert_eq!(res.failed.as_ref().unwrap().error_code, Some(Code::DatabaseUnreachable));
    assert!(!res.server_message.contains(CANARY));
}

#[tokio::test]
async fn greeting_and_auth_timeouts_report_current_step() {
    let f = Fixture::new().await;
    let run_paused_after_tcp = |d: Draft| async {
        let input = TestInput {
            draft: d,
            workspace_id: String::new(),
            secrets: Secrets { password: secret(CANARY), ..Secrets::default() },
            pending_id: String::new(),
        };
        let res =
            f.db.test_connection(input, CancellationToken::new(), |ev| {
                if ev.step == TestStep::Tcp && ev.status == TestStepStatus::Ok {
                    tokio::time::pause();
                }
            })
            .await
            .unwrap();
        tokio::time::resume();
        res
    };

    // Greeting stall with SSL enabled -> Ssl timeout.
    let s_ssl = FakeMySql::start(FakeMyConfig { greeting: MyGreeting::Stall, ..Default::default() }).await;
    let res_ssl = run_paused_after_tcp(my_draft(s_ssl.addr.port(), SslMode::Require, Auth::UserPassword)).await;
    assert_eq!(res_ssl.failed.as_ref().unwrap().step, TestStep::Ssl);
    assert_eq!(res_ssl.failed.as_ref().unwrap().error_code, Some(Code::DatabaseTimeout));

    // Greeting stall with SSL disabled -> Auth timeout.
    let s_plain = FakeMySql::start(FakeMyConfig { greeting: MyGreeting::Stall, ..Default::default() }).await;
    let res_plain = run_paused_after_tcp(my_draft(s_plain.addr.port(), SslMode::Disable, Auth::UserPassword)).await;
    assert_eq!(res_plain.failed.as_ref().unwrap().step, TestStep::Auth);
    assert_eq!(res_plain.failed.as_ref().unwrap().error_code, Some(Code::DatabaseTimeout));

    // Auth stall -> Auth timeout.
    let s_auth = FakeMySql::start(FakeMyConfig { auth: MyAuth::StallOnAuth, ..Default::default() }).await;
    let res_auth = run_paused_after_tcp(my_draft(s_auth.addr.port(), SslMode::Disable, Auth::UserPassword)).await;
    assert_eq!(res_auth.failed.as_ref().unwrap().step, TestStep::Auth);
    assert_eq!(res_auth.failed.as_ref().unwrap().error_code, Some(Code::DatabaseTimeout));
}

#[tokio::test]
async fn leftover_unencrypted_key_ignores_key_password_and_test_keeps_provided_password() {
    let f = Fixture::new().await;
    let srv = FakeMySql::start(FakeMyConfig::default()).await;

    // 1. ProvidePassword is NOT consumed by test_connection.
    let mut d = my_draft(srv.addr.port(), SslMode::Disable, Auth::UserPassword);
    d.save_mode = Some(SaveMode::Never);
    let saved = f.db.save(SaveInput { draft: d.clone(), secrets: Secrets::default(), ..SaveInput::default() }).await.unwrap();
    f.db.provide_secret(&saved.id, "", Secrets { password: secret(CANARY), ..Secrets::default() }, None).await.unwrap();
    d.id = saved.id.clone();

    let (_, res1) = run_my(&f, d.clone(), "").await.unwrap();
    assert!(res1.ok, "first test should use provided password: {:?}", res1.failed);
    let (_, res2) = run_my(&f, d, "").await.unwrap();
    assert!(res2.ok, "second test must still find provided password: {:?}", res2.failed);
    assert!(srv.wait_observed().await.got_com_quit);

    // 2. Unencrypted client key with a non-empty key_password is accepted (key_password ignored).
    let dir = std::env::temp_dir().join(format!("fugue-db-key-leftover-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let kp = KeyPair::generate().unwrap();
    let cert = CertificateParams::new(vec!["127.0.0.1".to_owned()]).unwrap().self_signed(&kp).unwrap();
    let b64 = |der: &[u8]| base64::Engine::encode(&base64::engine::general_purpose::STANDARD, der);
    let cert_path = dir.join("client.crt");
    let key_path = dir.join("client.key");
    std::fs::write(&cert_path, format!("-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n", b64(cert.der().as_ref()))).unwrap();
    std::fs::write(&key_path, format!("-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n", b64(&kp.serialize_der()))).unwrap();
    let mut c = crate::validate::normalize(&my_draft(3306, SslMode::Require, Auth::UserPassword)).unwrap();
    c.settings.ssl_cert_path = cert_path.to_str().unwrap().to_owned();
    c.settings.ssl_key_path = key_path.to_str().unwrap().to_owned();
    let built = crate::tls::build_config_blocking(&c, &dir, b"ignored-key-password");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(built.is_ok(), "unencrypted key should ignore key_password: {built:?}");
}

#[tokio::test]
async fn ed25519_fast_auth_and_legacy_eof_succeed() {
    let f = Fixture::new().await;
    let srv = FakeMySql::start(FakeMyConfig { deprecate_eof: false, auth: MyAuth::Ed25519, ..Default::default() }).await;
    let (_, res) = run_my(&f, my_draft(srv.addr.port(), SslMode::Disable, Auth::UserPassword), CANARY).await.unwrap();
    assert!(res.ok, "ed25519 + legacy EOF failed: {:?}", res.failed);
    assert_eq!(res.server_version, "8.4.0-fake");
    assert!(srv.wait_observed().await.saw_auth_payload);

    let fast =
        FakeMySql::start(FakeMyConfig { plugin: "caching_sha2_password".to_owned(), auth: MyAuth::CachingSha2Fast, ..Default::default() })
            .await;
    let (_, res_fast) = run_my(&f, my_draft(fast.addr.port(), SslMode::Disable, Auth::UserPassword), CANARY).await.unwrap();
    assert!(res_fast.ok, "caching_sha2 fast auth failed: {:?}", res_fast.failed);
}
