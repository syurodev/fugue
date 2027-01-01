//! The Database values: what an unknown value becomes, what a log could show and what is overwritten (FUG-528).

use std::cell::Cell;
use std::rc::Rc;

use prost::Message as _;

use super::super::allowlist::{check, CallKind, LIST_OBJECTS, LIST_SCHEMAS, REFRESH_SCHEMA, SAVE_CONNECTION, TEST_CONNECTION};
use super::super::database_calls::{provide_request, save_request, test_request, url_request, DbSave, DbSecrets};
use super::super::database_catalog::{
    DbIdent, DbObject, DbObjectKind, DbStep, DbStepStatus, DbTestResult, DbTestStep, DbWarning, DbWarningCode, MAX_SERVER_MESSAGE_BYTES,
    MAX_SERVER_VERSION_BYTES,
};
use super::super::database_settings::{DbAuth, DbEngine, DbSaveMode, DbScope, DbSslMode};
use super::super::pb::database as pb;
use super::super::vault::{SecretText, Wipe, WipeOnDrop};
use super::*;

fn stored() -> pb::DbConnection {
    pb::DbConnection {
        id: "c1".to_owned(),
        name: "orders".to_owned(),
        engine: pb::DbEngine::Postgres as i32,
        host: "db.internal".to_owned(),
        user: "app_user".to_owned(),
        auth: pb::DbAuth::UserPassword as i32,
        save_mode: pb::DbSaveMode::Forever as i32,
        scope_kind: pb::DbScopeKind::Global as i32,
        ..Default::default()
    }
}

#[test]
fn a_value_this_app_does_not_know_is_unknown_and_goes_back_as_one_the_host_refuses() {
    let mut wire = stored();
    (wire.engine, wire.auth, wire.save_mode, wire.scope_kind) = (99, 99, 99, 99);
    wire.ssl = Some(pb::DbSsl { mode: 99, ..Default::default() });
    let c = DbConnection::from(wire);
    assert_eq!((c.engine, c.auth, c.save_mode), (DbEngine::Unknown, DbAuth::Unknown, DbSaveMode::Unknown));
    assert_eq!((c.scope, c.ssl_mode), (DbScope::Unknown, DbSslMode::Unknown));
    // Not 0: for the SSL mode that would be "let the host choose".
    let back = pb::DbConnection::from(c);
    assert_eq!((back.engine, back.auth, back.save_mode, back.scope_kind), (-1, -1, -1, -1));
    assert_eq!(back.ssl.map(|s| s.mode), Some(-1));

    let step = DbTestStep::from(pb::DbTestStep { step: 99, status: 99, ..Default::default() });
    assert_eq!((step.step, step.status), (DbStep::Unknown, DbStepStatus::Unknown));
    let object = DbObject::from(pb::DbObject { kind: 99, ..Default::default() });
    assert_eq!(object.kind, DbObjectKind::Unknown);
    let warning = DbWarning::from(pb::DbCatalogWarning { code: "new_code".to_owned(), ..Default::default() });
    assert_eq!(warning.code, DbWarningCode::Unknown);
}

#[test]
fn a_connection_keeps_what_the_host_gave() {
    let mut wire = stored();
    wire.warn_before_prod_writes = None;
    let c = DbConnection::from(wire.clone());
    assert!(c.warn_before_prod_writes, "absent means on");
    let back = pb::DbConnection::from(c);
    assert_eq!((back.name.as_str(), back.host.as_str(), back.engine), ("orders", "db.internal", wire.engine));
    assert_eq!(back.warn_before_prod_writes, Some(true));
}

#[test]
fn a_name_and_its_display_form_are_never_mixed() {
    let ident = DbIdent::from(pb::DbIdent { name: "a\u{202E}b".to_owned(), display: "a\\u{202E}b".to_owned() });
    assert_eq!((ident.name.as_str(), ident.display.as_str()), ("a\u{202E}b", "a\\u{202E}b"));
    // A database has no display form from the host: one is made, and the name stays as it was.
    let database = DbIdent::of("x\ny".to_owned());
    assert_eq!((database.name.as_str(), database.display.as_str()), ("x\ny", "x\\u{A}y"));
}

#[test]
fn nothing_that_names_a_host_or_a_user_is_in_a_debug_line() {
    let c = DbConnection::from(stored());
    let parsed = DbParsedUrl::from_wire(pb::ParseConnectionUrlResponse {
        connection: Some(stored()),
        password_present: true,
        pending_id: "p1".to_owned(),
    });
    let result = DbTestResult::from(pb::DbTestResult {
        server_message: "role app_user at db.internal".to_owned(),
        server_version: "16.1 on db.internal".to_owned(),
        ..Default::default()
    });
    for line in [format!("{c:?}"), format!("{parsed:?}"), format!("{result:?}")] {
        assert!(!line.contains("db.internal") && !line.contains("app_user") && !line.contains("orders"), "{line}");
    }
}

#[test]
fn server_text_is_bounded_and_hidden_characters_are_written_out() {
    let result = DbTestResult::from(pb::DbTestResult {
        server_message: format!("\u{202E}{}", "é".repeat(5000)),
        server_version: "v".repeat(5000),
        ..Default::default()
    });
    assert!(result.server_message.len() <= MAX_SERVER_MESSAGE_BYTES && result.server_message.starts_with("\\u{202E}"));
    assert!(result.server_version.len() <= MAX_SERVER_VERSION_BYTES);
}

#[test]
fn the_guard_wipes_what_it_holds_when_it_is_let_go() {
    struct Probe(Rc<Cell<bool>>);
    impl Wipe for Probe {
        fn wipe(&mut self) {
            self.0.set(true);
        }
    }
    let wiped = Rc::new(Cell::new(false));
    let guard = WipeOnDrop(Probe(Rc::clone(&wiped)));
    assert!(!wiped.get());
    drop(guard);
    assert!(wiped.get());
}

#[test]
fn each_request_with_a_secret_is_built_under_the_guard_and_its_wipe_empties_it() {
    let secrets = || DbSecrets {
        password: Some(SecretText::new("pw".to_owned())),
        key_password: Some(SecretText::new("key".to_owned())),
        pending_id: "p1".to_owned(),
    };
    let connection = DbConnection::from(stored());
    // The types say that each is under the guard.
    let mut save: WipeOnDrop<pb::SaveConnectionRequest> =
        save_request(DbSave { connection: connection.clone(), secrets: secrets(), ..Default::default() });
    assert_eq!((save.0.password.as_slice(), save.0.pending_id.as_str()), (&b"pw"[..], "p1"));
    save.0.wipe();
    assert!(save.0.password.is_empty() && save.0.key_password.is_empty());

    let mut test: WipeOnDrop<pb::TestConnectionRequest> = test_request("w1".to_owned(), connection, secrets());
    assert_eq!((test.0.key_password.as_slice(), test.0.workspace_id.as_str()), (&b"key"[..], "w1"));
    test.0.wipe();
    assert!(test.0.password.is_empty() && test.0.key_password.is_empty());

    let mut provide: WipeOnDrop<pb::ProvidePasswordRequest> = provide_request("w1".to_owned(), "c1".to_owned(), secrets());
    assert_eq!(provide.0.password.as_slice(), &b"pw"[..]);
    provide.0.wipe();
    assert!(provide.0.password.is_empty() && provide.0.key_password.is_empty());

    let mut url: WipeOnDrop<pb::ParseConnectionUrlRequest> = url_request(SecretText::new("postgres://u:pw@h/db".to_owned()));
    assert!(url.0.url.contains("pw"));
    url.0.wipe();
    assert!(url.0.url.is_empty());
}

/// A connection with every field at the host's limit (`core/crates/database/src/model.rs`); a character of four
/// bytes where the host counts characters.
fn largest() -> DbConnection {
    let path = format!("/{}", "p".repeat(4095));
    let pattern = "e".repeat(512);
    DbConnection {
        id: "i".repeat(128),
        name: "\u{1D538}".repeat(100),
        host: "h".repeat(253),
        port: u32::from(u16::MAX),
        database: "d".repeat(128),
        user: "u".repeat(128),
        ssh_config_id: "s".repeat(128),
        ssl_mode: DbSslMode::VerifyFull,
        ssl_ca_path: path.clone(),
        ssl_cert_path: path.clone(),
        ssl_key_path: path,
        env_label: "l".repeat(32),
        color: "#ffffff".to_owned(),
        comment: "\u{1D538}".repeat(1000),
        schema_filter: vec![pattern.clone(); 64],
        sensitive_columns: vec![pattern; 256],
        warn_before_prod_writes: true,
        scope: DbScope::Workspace,
        workspace_id: "w".repeat(128),
        engine: DbEngine::Postgres,
        auth: DbAuth::UserPassword,
        save_mode: DbSaveMode::UntilRestart,
        has_password: false,
        has_key_password: false,
        prod_like: false,
        updated_at_ms: 0,
    }
}

#[test]
fn the_largest_requests_the_host_accepts_are_under_their_caps() {
    let secrets = || DbSecrets {
        password: Some(SecretText::new("p".repeat(4096))),
        key_password: Some(SecretText::new("k".repeat(4096))),
        pending_id: "i".repeat(128),
    };
    let save = save_request(DbSave { connection: largest(), secrets: secrets(), clear_password: true, clear_key_password: true });
    let test = test_request("w".repeat(128), largest(), secrets());
    let (save, test) = (save.0.encoded_len(), test.0.encoded_len());
    assert!(save > 180 * 1024 && test > 180 * 1024, "the limits are all in: {save} {test}");
    assert!(check(SAVE_CONNECTION, CallKind::Unary, save).is_ok(), "{save}");
    assert!(check(TEST_CONNECTION, CallKind::ServerStream, test).is_ok(), "{test}");
}

#[test]
fn the_largest_names_of_the_server_fit_the_catalog_rows() {
    // The longest database the host lists and the longest schema it takes back.
    let (id, database, schema) = ("i".repeat(128), "d".repeat(256), "s".repeat(1024));
    let ws = id.clone();
    let schemas =
        pb::ListSchemasRequest { id: id.clone(), workspace_id: ws.clone(), database: database.clone(), ignore_filter: true }.encoded_len();
    let objects = pb::ListObjectsRequest { id: id.clone(), workspace_id: ws.clone(), database: database.clone(), schema: schema.clone() };
    let refresh = pb::RefreshSchemaRequest { id, workspace_id: ws, database, schema };
    for (path, bytes) in [(LIST_SCHEMAS, schemas), (LIST_OBJECTS, objects.encoded_len()), (REFRESH_SCHEMA, refresh.encoded_len())] {
        assert!(check(path, CallKind::Unary, bytes).is_ok(), "{path}: {bytes}");
    }
}

#[test]
fn a_line_break_in_a_database_name_is_written_out() {
    for (name, shown) in [("a\u{2028}b", "a\\u{2028}b"), ("a\u{2029}b", "a\\u{2029}b")] {
        let database = DbIdent::of(name.to_owned());
        assert_eq!((database.name.as_str(), database.display.as_str()), (name, shown));
    }
}

#[test]
fn an_ssh_configuration_is_taken_as_a_choice_and_nothing_more() {
    let config = crate::pb::ssh::SshConfig {
        id: "s1".to_owned(),
        name: "bastion".to_owned(),
        host: "bastion.example.internal".to_owned(),
        user: "jump".to_owned(),
        scope_kind: crate::pb::ssh::SshScopeKind::Workspace as i32,
        ..Default::default()
    };
    let choice = DbSshChoice::from(config.clone());
    assert_eq!((choice.id.as_str(), choice.name.as_str(), choice.scope), ("s1", "bastion", DbScope::Workspace));
    let unknown = DbSshChoice::from(crate::pb::ssh::SshConfig { scope_kind: 99, ..config });
    assert_eq!(unknown.scope, DbScope::Unknown);
    assert!(!format!("{choice:?}").contains("bastion"));
}
