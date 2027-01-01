//! Unit tests for catalog identifier escaping, text cleaning, glob filtering,
//! sensitive-column matching, routine deduplication, caps, 8 MiB byte budget, and redaction.

use crate::catalog::clean::{clean_objects, clean_schemas, clean_table};
use crate::catalog::model::{
    FkDirection, Ident, ObjectKind, Warning, MAX_CATALOG_COMMENT_BYTES, MAX_CATALOG_NAME_BYTES, MAX_CATALOG_RESPONSE_BYTES,
    MAX_KEY_COLUMNS, MAX_OBJECTS, MAX_SCHEMAS, MAX_TABLE_COLUMNS, MAX_TABLE_INDEXES, WARN_PERMISSION_DENIED, WARN_SKIPPED_NAME,
    WARN_TRUNCATED,
};
use crate::catalog::raw::{
    RawColumn, RawForeignKey, RawIndex, RawKey, RawObject, RawObjectList, RawSchema, RawSchemaList, RawTableDescription,
};
use crate::catalog::text::{catalog_ident, catalog_text, check_names, column_sensitive, display_name, glob_match, schema_allowed};
use crate::model::{Auth, Connection, Engine, SaveMode, Scope, ScopeKind, Settings, SslMode};
use std::time::UNIX_EPOCH;

fn test_conn() -> Connection {
    Connection {
        id: "c1".to_owned(),
        settings: Settings {
            name: "pg".to_owned(),
            host: "secret-host.internal".to_owned(),
            database: "shop".to_owned(),
            user: "app".to_owned(),
            env_label: "dev".to_owned(),
            ..Settings::default()
        },
        engine: Engine::Postgres,
        port: 5432,
        auth: Auth::UserPassword,
        save_mode: SaveMode::Forever,
        ssl_mode: SslMode::Disable,
        scope: Scope { kind: ScopeKind::Global, workspace_id: String::new() },
        has_password: true,
        has_key_password: false,
        created_at: UNIX_EPOCH,
        updated_at: UNIX_EPOCH,
    }
}

#[test]
fn display_name_and_ident_rules() {
    assert_eq!(display_name(r"a\b"), r"a\\b");
    assert_eq!(display_name("a\nb\u{202E}c"), r"a\u{000A}b\u{202E}c");
    let bidi = "t\u{202E}x";
    let id = catalog_ident(bidi.as_bytes()).unwrap();
    assert_eq!(id.name, bidi);
    assert_eq!(id.display, r"t\u{202E}x");
    assert!(catalog_ident(b"").is_none());
    assert!(catalog_ident(b"a\0b").is_none());
    assert!(catalog_ident(&[0xFF, 0xFE]).is_none());
    assert!(catalog_ident(&vec![b'a'; MAX_CATALOG_NAME_BYTES + 1]).is_none());
    assert!(catalog_ident(&vec![b'a'; MAX_CATALOG_NAME_BYTES]).is_some());
    assert!(check_names(&["public"]).is_ok());
    assert!(check_names(&[""]).is_err());
    assert!(check_names(&["a\0b"]).is_err());
}

#[test]
fn text_cleaning_keeps_newline_and_tab_and_cuts() {
    let (cleaned, cut) = catalog_text("hi\nthere\t\u{202E}\x07!".as_bytes(), 64);
    assert_eq!(cleaned, "hi\nthere\t!");
    assert!(!cut);
    let long = "é".repeat(MAX_CATALOG_COMMENT_BYTES);
    let (trimmed, was_cut) = catalog_text(long.as_bytes(), MAX_CATALOG_COMMENT_BYTES);
    assert!(was_cut);
    assert!(trimmed.len() <= MAX_CATALOG_COMMENT_BYTES);
    assert!(trimmed.chars().all(|c| c == 'é'));
}

#[test]
fn glob_schema_filter_and_sensitive_matching() {
    assert!(glob_match("app*", "app_core"));
    assert!(glob_match("*_tmp*", "a_tmp_b"));
    assert!(!glob_match("app.*", "app_core"));
    assert!(schema_allowed(&[], "db", "any"));
    assert!(schema_allowed(&["pub*".to_owned()], "db", "public"));
    assert!(schema_allowed(&["db.aud*".to_owned()], "db", "audit"));
    assert!(!schema_allowed(&["other.audit".to_owned()], "db", "audit"));
    assert!(!schema_allowed(&["pub*".to_owned()], "db", "private"));
    let pats = vec!["public.users.*email*".to_owned(), "badpattern".to_owned()];
    assert!(column_sensitive(&pats, false, "public", "users", "work_email"));
    assert!(!column_sensitive(&pats, false, "public", "users", "WORK_EMAIL"));
    assert!(column_sensitive(&pats, true, "PUBLIC", "Users", "WORK_EMAIL"));
    assert!(!column_sensitive(&pats, false, "a.b", "users", "email"));
}

#[test]
fn schemas_filter_warnings_and_caps() {
    let mut conn = test_conn();
    conn.settings.schema_filter = vec!["ok*".to_owned(), "locked".to_owned()];
    let raw_schemas = vec![
        RawSchema { name: b"ok_one".to_vec(), comment: b"c1".to_vec(), accessible: true },
        RawSchema { name: b"hidden".to_vec(), comment: Vec::new(), accessible: true },
        RawSchema { name: b"locked".to_vec(), comment: Vec::new(), accessible: false },
        RawSchema { name: vec![0xFF], comment: Vec::new(), accessible: true },
    ];
    let list =
        clean_schemas(RawSchemaList { schemas: raw_schemas, warnings: Vec::new(), database: b"shop".to_vec() }, &conn, "shop", false);
    assert_eq!(list.database, "shop");
    assert_eq!(list.schemas.len(), 2);
    assert!(list.warnings.iter().any(|w| w.code == WARN_PERMISSION_DENIED && w.schema == "locked"));
    assert!(list.warnings.iter().any(|w| w.code == WARN_SKIPPED_NAME));

    conn.settings.schema_filter.clear();
    let too_many: Vec<RawSchema> =
        (0..=MAX_SCHEMAS).map(|i| RawSchema { name: format!("s{i}").into_bytes(), comment: Vec::new(), accessible: true }).collect();
    let capped = clean_schemas(RawSchemaList { schemas: too_many, warnings: Vec::new(), database: b"shop".to_vec() }, &conn, "shop", false);
    assert_eq!(capped.schemas.len(), MAX_SCHEMAS);
    assert!(capped.warnings.iter().any(|w| w.code == WARN_TRUNCATED));
}

#[test]
fn objects_dedup_overloaded_routines_and_enforce_byte_cap() {
    let raw = RawObjectList {
        objects: vec![
            RawObject { name: b"fn".to_vec(), kind: ObjectKind::Function },
            RawObject { name: b"fn".to_vec(), kind: ObjectKind::Function },
            RawObject { name: b"fn".to_vec(), kind: ObjectKind::Procedure },
            RawObject { name: b"".to_vec(), kind: ObjectKind::Table },
        ],
        warnings: Vec::new(),
    };
    let out = clean_objects(raw, "public");
    assert_eq!(out.objects.len(), 2);
    assert!(out.warnings.iter().any(|w| w.code == WARN_SKIPPED_NAME));

    let many: Vec<RawObject> = (0..MAX_OBJECTS)
        .map(|i| RawObject { name: format!("t{i:05}_{}", "x".repeat(600)).into_bytes(), kind: ObjectKind::Table })
        .collect();
    let byte_capped = clean_objects(RawObjectList { objects: many, warnings: Vec::new() }, "public");
    assert!(byte_capped.objects.len() < MAX_OBJECTS);
    assert!(byte_capped.warnings.iter().any(|w| w.code == WARN_TRUNCATED));
    let approx_bytes: usize = byte_capped.objects.iter().map(|o| o.name.name.len() + o.name.display.len() + 12).sum();
    assert!(approx_bytes <= MAX_CATALOG_RESPONSE_BYTES);
}

#[test]
fn table_caps_sensitive_and_debug_omits_server_text() {
    let mut conn = test_conn();
    conn.settings.sensitive_columns = vec!["public.users.secret_col".to_owned()];
    let mut cols: Vec<RawColumn> = (0..=MAX_TABLE_COLUMNS)
        .map(|i| RawColumn {
            name: format!("c{i}").into_bytes(),
            ordinal: i as u32 + 1,
            col_type: b"text".to_vec(),
            nullable: true,
            default_expression: Vec::new(),
            has_default: false,
            generated: String::new(),
            comment: Vec::new(),
        })
        .collect();
    cols[0].name = b"secret_col".to_vec();
    let pk_cols: Vec<Vec<u8>> = (0..=MAX_KEY_COLUMNS).map(|i| format!("k{i}").into_bytes()).collect();
    let ixs: Vec<RawIndex> = (0..=MAX_TABLE_INDEXES)
        .map(|i| RawIndex {
            name: format!("ix{i}").into_bytes(),
            method: b"btree".to_vec(),
            unique: false,
            primary: false,
            constraint: false,
            columns: vec![b"c0".to_vec()],
            definition: b"CREATE INDEX ix".to_vec(),
        })
        .collect();
    let fk = RawForeignKey {
        name: b"fk_secret".to_vec(),
        direction: FkDirection::Outgoing,
        schema: b"public".to_vec(),
        table: b"users".to_vec(),
        columns: vec![b"secret_col".to_vec()],
        ref_schema: b"public".to_vec(),
        ref_table: b"other".to_vec(),
        ref_columns: vec![b"id".to_vec()],
        on_update: b"NO ACTION".to_vec(),
        on_delete: b"CASCADE".to_vec(),
    };
    let desc = clean_table(
        RawTableDescription {
            schema: b"public".to_vec(),
            name: b"users".to_vec(),
            kind: ObjectKind::Table,
            comment: b"untrusted-server-comment".to_vec(),
            columns: cols,
            primary_key: Some(RawKey { name: b"pk_name".to_vec(), columns: pk_cols }),
            unique_keys: Vec::new(),
            indexes: ixs,
            foreign_keys: vec![fk],
            foreign_keys_truncated: false,
            referenced_by: Vec::new(),
            referenced_by_truncated: false,
            estimated_rows: 42,
            warnings: Vec::new(),
        },
        &conn,
    );
    assert_eq!(desc.columns.len(), MAX_TABLE_COLUMNS);
    assert!(desc.columns[0].sensitive);
    assert!(!desc.columns[1].sensitive);
    assert_eq!(desc.primary_key.as_ref().unwrap().columns.len(), MAX_KEY_COLUMNS);
    assert_eq!(desc.indexes.len(), MAX_TABLE_INDEXES);
    assert!(desc.warnings.iter().any(|w| w.code == WARN_TRUNCATED));

    let dbg = format!("{desc:?}");
    assert!(!dbg.contains("untrusted-server-comment") && !dbg.contains("secret_col") && !dbg.contains("fk_secret"));
    let id_dbg = format!("{:?}", Ident { name: "hidden-ident".to_owned(), display: "hidden-ident".to_owned() });
    assert!(!id_dbg.contains("hidden-ident"));
    let warn_dbg =
        format!("{:?}", Warning { code: WARN_TRUNCATED.to_owned(), schema: "secret-schema".to_owned(), object: "secret-obj".to_owned() });
    assert!(!warn_dbg.contains("secret-schema") && !warn_dbg.contains("secret-obj"));
}

#[test]
fn incoming_truncated_flag_emits_warning_even_below_row_cap() {
    let desc = clean_table(
        RawTableDescription {
            schema: b"public".to_vec(),
            name: b"users".to_vec(),
            kind: ObjectKind::Table,
            comment: Vec::new(),
            columns: Vec::new(),
            primary_key: None,
            unique_keys: Vec::new(),
            indexes: Vec::new(),
            foreign_keys: Vec::new(),
            foreign_keys_truncated: false,
            referenced_by: Vec::new(),
            referenced_by_truncated: true,
            estimated_rows: 0,
            warnings: Vec::new(),
        },
        &test_conn(),
    );
    assert!(desc.referenced_by.is_empty());
    assert!(desc.warnings.iter().any(|w| w.code == WARN_TRUNCATED));
}
