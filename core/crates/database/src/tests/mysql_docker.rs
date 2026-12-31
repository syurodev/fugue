//! Real MySQL 8 and MariaDB 11 integration tests (ignored unless explicitly run with Docker).

use tokio_util::sync::CancellationToken;

use super::{draft, secret, Fixture};
use crate::{Auth, Engine, Secrets, SslChoice, SslMode, TestInput};

fn mysql_draft(name: &str, port: u16, user: &str, ssl_mode: SslMode, ca_path: String) -> crate::Draft {
    let mut d = draft(name);
    d.engine = Some(Engine::MySql);
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.settings.user = user.to_owned();
    d.settings.database = String::new();
    d.auth = Some(Auth::UserPassword);
    d.ssl_mode = SslChoice::Mode(ssl_mode);
    d.settings.ssl_ca_path = ca_path;
    d
}

#[tokio::test]
#[ignore = "requires Docker MySQL 8 with TLS: set FUGUE_TEST_MYSQL_PORT, FUGUE_TEST_MYSQL_PASSWORD, FUGUE_TEST_MYSQL_CA and run cargo test --locked -p fugue-database mysql8_caching_sha2_full_tls -- --ignored"]
async fn mysql8_caching_sha2_full_tls() {
    let port: u16 = std::env::var("FUGUE_TEST_MYSQL_PORT").ok().and_then(|s| s.parse().ok()).unwrap_or(13306);
    let pw = std::env::var("FUGUE_TEST_MYSQL_PASSWORD").unwrap_or_else(|_| "testpw".to_owned());
    let ca = std::env::var("FUGUE_TEST_MYSQL_CA").unwrap();
    let f = Fixture::new().await;
    let d = mysql_draft("real-mysql8-tls", port, "root", SslMode::VerifyFull, ca);
    let input = TestInput { draft: d.clone(), secrets: Secrets { password: secret(&pw), ..Secrets::default() }, ..TestInput::default() };
    let res = f.db.test_connection(input, CancellationToken::new(), |_| {}).await.unwrap();
    assert!(res.ok, "expected ok, got: {:?}", res.failed);
    assert!(res.server_version.starts_with('8'), "unexpected version: {}", res.server_version);

    let saved = f.save(d, &pw).await.unwrap();
    let dbs = f.db.list_databases(&saved.id, "").await.unwrap();
    assert!(dbs.iter().any(|n| n == "information_schema"), "expected information_schema in {dbs:?}");
}

#[tokio::test]
#[ignore = "requires Docker MySQL 8 on loopback: set FUGUE_TEST_MYSQL_PORT, FUGUE_TEST_MYSQL_PASSWORD and run cargo test --locked -p fugue-database mysql8_caching_sha2_rsa_loopback -- --ignored"]
async fn mysql8_caching_sha2_rsa_loopback() {
    let port: u16 = std::env::var("FUGUE_TEST_MYSQL_PORT").ok().and_then(|s| s.parse().ok()).unwrap_or(13306);
    let pw = std::env::var("FUGUE_TEST_MYSQL_PASSWORD").unwrap_or_else(|_| "testpw".to_owned());
    let f = Fixture::new().await;
    let d = mysql_draft("real-mysql8-rsa", port, "root", SslMode::Disable, String::new());
    let input = TestInput { draft: d.clone(), secrets: Secrets { password: secret(&pw), ..Secrets::default() }, ..TestInput::default() };
    let res = f.db.test_connection(input, CancellationToken::new(), |_| {}).await.unwrap();
    assert!(res.ok, "expected ok, got: {:?}", res.failed);
    assert!(res.server_version.starts_with('8'), "unexpected version: {}", res.server_version);

    let saved = f.save(d, &pw).await.unwrap();
    let dbs = f.db.list_databases(&saved.id, "").await.unwrap();
    assert!(dbs.iter().any(|n| n == "information_schema"), "expected information_schema in {dbs:?}");
}

#[tokio::test]
#[ignore = "requires Docker MariaDB 11: set FUGUE_TEST_MARIADB_PORT, FUGUE_TEST_MARIADB_PASSWORD and run cargo test --locked -p fugue-database mariadb11_native_password -- --ignored"]
async fn mariadb11_native_password() {
    let port: u16 = std::env::var("FUGUE_TEST_MARIADB_PORT").ok().and_then(|s| s.parse().ok()).unwrap_or(13307);
    let pw = std::env::var("FUGUE_TEST_MARIADB_PASSWORD").unwrap_or_else(|_| "testpw".to_owned());
    let f = Fixture::new().await;
    let d = mysql_draft("real-mariadb-native", port, "root", SslMode::Disable, String::new());
    let input = TestInput { draft: d, secrets: Secrets { password: secret(&pw), ..Secrets::default() }, ..TestInput::default() };
    let res = f.db.test_connection(input, CancellationToken::new(), |_| {}).await.unwrap();
    assert!(res.ok, "expected ok, got: {:?}", res.failed);
    assert!(res.server_version.contains("MariaDB"), "unexpected version: {}", res.server_version);
}

#[tokio::test]
#[ignore = "requires Docker MariaDB 11 with ed25519 user: set FUGUE_TEST_MARIADB_PORT, FUGUE_TEST_MARIADB_ED_USER, FUGUE_TEST_MARIADB_ED_PASSWORD and run cargo test --locked -p fugue-database mariadb11_client_ed25519 -- --ignored"]
async fn mariadb11_client_ed25519() {
    let port: u16 = std::env::var("FUGUE_TEST_MARIADB_PORT").ok().and_then(|s| s.parse().ok()).unwrap_or(13307);
    let user = std::env::var("FUGUE_TEST_MARIADB_ED_USER").unwrap_or_else(|_| "eduser".to_owned());
    let pw = std::env::var("FUGUE_TEST_MARIADB_ED_PASSWORD").unwrap_or_else(|_| "testpw".to_owned());
    let f = Fixture::new().await;
    let d = mysql_draft("real-mariadb-ed25519", port, &user, SslMode::Disable, String::new());
    let input = TestInput { draft: d, secrets: Secrets { password: secret(&pw), ..Secrets::default() }, ..TestInput::default() };
    let res = f.db.test_connection(input, CancellationToken::new(), |_| {}).await.unwrap();
    assert!(res.ok, "expected ok, got: {:?}", res.failed);
    assert!(res.server_version.contains("MariaDB"), "unexpected version: {}", res.server_version);
}
