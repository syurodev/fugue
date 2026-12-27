//! The vectors the Go tests of `internal/database` write: URLs and draft connections.

use std::collections::BTreeSet;

use base64::prelude::{Engine as _, BASE64_STANDARD};
use serde::Deserialize;

use super::Fixture;
use crate::url;
use crate::validate::normalize;
use crate::{Auth, Draft, Engine, SaveMode, ScopeKind, Settings, SslChoice, SslMode};

#[derive(Deserialize, Default)]
#[serde(default)]
struct Url {
    url: String,
    refused: bool,
    engine: String,
    host: String,
    port: u16,
    database: String,
    user: String,
    password: String,
    mode: String,
    ca: String,
    cert: String,
    key: String,
}

fn mode_text(mode: Option<SslMode>) -> String {
    mode.map(|mode| serde_json::to_value(mode).unwrap().as_str().unwrap().to_owned()).unwrap_or_default()
}

/// Where Go reads nothing said about TLS and the port reads a mode: Go takes an empty first
/// `sslmode` for none and knows no mode word under `ssl`.
const SAID: &[(&str, &str)] = &[
    ("postgres://app@db.example/shop?sslmode=&user=require&sslmode=require", "require"),
    ("postgres://app@db.example/shop?sslmode=&sslmode=require&sslmode=require", "require"),
    ("jdbc:postgresql://app@db.example/shop?sslmode=&sslmode=require&sslmode=require", "require"),
    ("postgres://appdb.example/shop?sslmode=&sslmode=require ", "require"),
    ("postgres://appdb.example/shop?ssl=require", "require"),
    ("postgres://app@db.example/shop?ssl=verify-full", "verify-full"),
];

#[test]
fn reads_every_url_as_go_does() {
    let vectors: Vec<Url> = serde_json::from_str(include_str!("../../testdata/url.json")).unwrap();
    // Each URL Go reads and the port refuses, by name: an `@` behind the authority, or TLS
    // parameters that disagree, are not read, do not decode or have an unknown value.
    let listed: Vec<String> = serde_json::from_str(include_str!("../../testdata/url_refused.json")).unwrap();
    let listed: BTreeSet<&str> = listed.iter().map(String::as_str).collect();
    let (mut read, mut differ, mut refused) = (0, Vec::new(), BTreeSet::new());
    for v in &vectors {
        let Ok(found) = url::parse(&v.url) else {
            if !v.refused {
                refused.insert(v.url.as_str());
            }
            continue;
        };
        read += 1;
        let engine = serde_json::to_value(found.engine).unwrap();
        let same = !v.refused
            && engine.as_str() == Some(&v.engine)
            && (found.host.as_str(), found.port, found.database.as_str(), found.user.as_str()) == (&v.host, v.port, &v.database, &v.user)
            && *found.password == BASE64_STANDARD.decode(&v.password).unwrap()
            && (&found.ssl_ca_path, &found.ssl_cert_path, &found.ssl_key_path) == (&v.ca, &v.cert, &v.key);
        let mode = mode_text(found.ssl_mode);
        if !same {
            differ.push(format!("{:?}: read differently", v.url));
        } else if mode != v.mode && !(v.mode.is_empty() && SAID.contains(&(v.url.as_str(), mode.as_str()))) {
            differ.push(format!("{:?}: mode {mode:?}, Go {:?}", v.url, v.mode));
        }
    }
    assert!(differ.is_empty(), "{} differ, first: {:#?}", differ.len(), differ.iter().take(8).collect::<Vec<_>>());
    let unlisted: Vec<_> = refused.difference(&listed).take(8).collect();
    assert!(unlisted.is_empty(), "refused but not listed: {unlisted:#?}");
    let now_read: Vec<_> = listed.difference(&refused).take(8).collect();
    assert!(now_read.is_empty(), "listed as refused but not: {now_read:#?}");
    assert!(read > 400, "{read} of {}", vectors.len());
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct In {
    name: String,
    engine: String,
    host: String,
    port: u32,
    database: String,
    user: String,
    auth: String,
    save_mode: String,
    mode: String,
    ca: String,
    cert: String,
    key: String,
    env: String,
    color: String,
    comment: String,
    filter: Option<Vec<String>>,
    columns: Option<Vec<String>>,
    scope: String,
    ws: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Rule {
    #[serde(rename = "in")]
    input: In,
    error: String,
    port: u16,
    env: String,
    mode: String,
    ca: String,
}

fn known<T: serde::de::DeserializeOwned>(text: &str) -> Option<T> {
    serde_json::from_value(serde_json::Value::String(text.to_owned())).ok()
}

fn draft_of(v: In) -> Draft {
    let ssl_mode = match v.mode.as_str() {
        "" => SslChoice::Default,
        mode => known::<SslMode>(mode).map_or(SslChoice::Unknown, SslChoice::Mode),
    };
    Draft {
        id: String::new(),
        engine: known::<Engine>(&v.engine),
        port: v.port,
        auth: known::<Auth>(&v.auth),
        save_mode: known::<SaveMode>(&v.save_mode),
        ssl_mode,
        scope_kind: ScopeKind::parse(&v.scope),
        workspace_id: v.ws,
        settings: Settings {
            name: v.name,
            host: v.host,
            database: v.database,
            user: v.user,
            ssl_ca_path: v.ca,
            ssl_cert_path: v.cert,
            ssl_key_path: v.key,
            env_label: v.env,
            color: v.color,
            comment: v.comment,
            schema_filter: v.filter.unwrap_or_default(),
            sensitive_columns: v.columns.unwrap_or_default(),
            ..Settings::default()
        },
    }
}

#[test]
fn judges_every_draft_as_go_does() {
    let vectors: Vec<Rule> = serde_json::from_str(include_str!("../../testdata/rules.json")).unwrap();
    let mut accepted = 0;
    for (i, v) in vectors.into_iter().enumerate() {
        match normalize(&draft_of(v.input)) {
            Ok(c) => {
                accepted += 1;
                assert_eq!(v.error, "", "vector {i} was accepted");
                let got = (c.port, c.settings.env_label, mode_text(Some(c.ssl_mode)), c.settings.ssl_ca_path);
                assert_eq!(got, (v.port, v.env, v.mode, v.ca), "vector {i}");
            }
            Err(e) => assert_eq!(e.message(), v.error, "vector {i}"),
        }
    }
    assert!(accepted > 300, "{accepted}");
}

#[derive(Deserialize)]
struct ConnectionRow {
    id: String,
    scope_kind: String,
    scope_id: String,
    name: String,
    ssh_config_id: String,
    key_id: String,
    sealed_body: String,
    created_at: i64,
    updated_at: i64,
}

#[derive(Deserialize)]
struct HistoryRow {
    id: String,
    connection_id: String,
    started_at: i64,
    key_id: String,
    sealed_body: String,
}

#[derive(Deserialize)]
struct Rows {
    connection: ConnectionRow,
    history: HistoryRow,
}

/// What the Go host sealed is opened here: the record types, the binding and the body's names.
#[tokio::test]
async fn reads_the_rows_go_sealed() {
    let Rows { connection: c, history: h } = serde_json::from_str(include_str!("../../testdata/rows.json")).unwrap();
    let f = Fixture::new().await;
    let id = c.id.clone();
    f.store
        .call(move |conn| {
            let sealed = BASE64_STANDARD.decode(&c.sealed_body).unwrap();
            conn.execute(
                "INSERT INTO database_connections VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                (&c.id, &c.scope_kind, &c.scope_id, &c.name, &c.ssh_config_id, &c.key_id, &sealed, c.created_at, c.updated_at),
            )
            .map_err(|e| fugue_storage::db_error("insert the connection", e))?;
            let sealed = BASE64_STANDARD.decode(&h.sealed_body).unwrap();
            conn.execute(
                "INSERT INTO database_history VALUES (?1, ?2, ?3, ?4, ?5)",
                (&h.id, &h.connection_id, h.started_at, &h.key_id, &sealed),
            )
            .map_err(|e| fugue_storage::db_error("insert the entry", e))
        })
        .await
        .unwrap();
    let got = f.db.get(&id, "").await.unwrap();
    assert_eq!(
        (got.settings.name.as_str(), got.settings.ssh_config_id.as_str(), got.settings.env_label.as_str()),
        ("from go", "ssh-global", "qa")
    );
    assert_eq!((got.save_mode, got.port, got.settings.sensitive_columns), (SaveMode::Never, 5432, vec!["*.token".to_owned()]));
    let entries = f.db.list_history(&id, "", "", 0).await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(
        (entries[0].sql.as_str(), entries[0].source.as_str(), entries[0].rows, entries[0].duration_ms),
        ("SELECT 1 -- from go", "agent", 3, 12)
    );
}
