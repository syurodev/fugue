//! Real PostgreSQL 17 integration tests (ignored unless explicitly run with Docker).

use tokio_util::sync::CancellationToken;

use super::{draft, secret, Fixture};
use crate::{Auth, Secrets, SslChoice, SslMode, TestInput};

fn pg_draft(name: &str, port: u16, ssl_mode: SslMode, ca_path: String) -> crate::Draft {
    let mut d = draft(name);
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.settings.user = "postgres".to_owned();
    d.settings.database = "postgres".to_owned();
    d.auth = Some(Auth::UserPassword);
    d.ssl_mode = SslChoice::Mode(ssl_mode);
    d.settings.ssl_ca_path = ca_path;
    d
}

#[tokio::test]
#[ignore = "requires Docker: docker run --rm -d --name fugue-pg17 -e POSTGRES_PASSWORD=testpw -p 15432:5432 postgres:17 && FUGUE_TEST_PG_PORT=15432 cargo test --locked -p fugue-database pg_docker -- --ignored"]
async fn connects_to_real_postgres_17() {
    let port: u16 = std::env::var("FUGUE_TEST_PG_PORT").ok().and_then(|s| s.parse().ok()).unwrap_or(15432);
    let pw = std::env::var("FUGUE_TEST_PG_PASSWORD").unwrap_or_else(|_| "testpw".to_owned());
    let f = Fixture::new().await;
    let d = pg_draft("real-pg17", port, SslMode::Disable, String::new());
    let input = TestInput { draft: d.clone(), secrets: Secrets { password: secret(&pw), ..Secrets::default() }, ..TestInput::default() };
    let res = f.db.test_connection(input, CancellationToken::new(), |_| {}).await.unwrap();
    assert!(res.ok, "expected ok, got: {:?}", res.failed);
    assert!(res.server_version.starts_with("17"), "unexpected version: {}", res.server_version);

    let saved = f.save(d, &pw).await.unwrap();
    let dbs = f.db.list_databases(&saved.id, "").await.unwrap();
    assert!(dbs.iter().any(|n| n == "postgres"), "expected postgres in {dbs:?}");
}

#[tokio::test]
#[ignore = "requires Docker PG17 with ssl=on and scram-sha-256: set FUGUE_TEST_PG_PORT, FUGUE_TEST_PG_PASSWORD, FUGUE_TEST_PG_CA and run cargo test --locked -p fugue-database connects_to_real_postgres_17_tls_scram_plus -- --ignored"]
async fn connects_to_real_postgres_17_tls_scram_plus() {
    let port: u16 = std::env::var("FUGUE_TEST_PG_PORT").ok().and_then(|s| s.parse().ok()).unwrap_or(15433);
    let pw = std::env::var("FUGUE_TEST_PG_PASSWORD").unwrap_or_else(|_| "testpw".to_owned());
    let ca_path = std::env::var("FUGUE_TEST_PG_CA").unwrap();
    let f = Fixture::new().await;
    let d = pg_draft("real-pg17-tls", port, SslMode::VerifyFull, ca_path);
    let input = TestInput { draft: d.clone(), secrets: Secrets { password: secret(&pw), ..Secrets::default() }, ..TestInput::default() };
    let res = f.db.test_connection(input, CancellationToken::new(), |_| {}).await.unwrap();
    assert!(res.ok, "expected ok, got: {:?}", res.failed);
    assert!(res.server_version.starts_with("17"), "unexpected version: {}", res.server_version);

    let saved = f.save(d, &pw).await.unwrap();
    let dbs = f.db.list_databases(&saved.id, "").await.unwrap();
    assert!(dbs.iter().any(|n| n == "postgres"), "expected postgres in {dbs:?}");
}
