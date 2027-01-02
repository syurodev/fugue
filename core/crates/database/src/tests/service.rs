//! Records, scopes, names, the SSH reference and what a locked vault shows.

use fugue_platform::errcode::Code;

use super::{code, draft, draft_of, global, Fixture, CANARY};
use crate::{ConfigUser, Connection, Draft, Listed, Listing, ScopeKind, SslChoice, SslMode};

fn full(listing: Listing) -> Vec<Connection> {
    match listing {
        Listing::Full(entries) => entries
            .into_iter()
            .map(|entry| match entry {
                Listed::Open(connection) => *connection,
                Listed::Damaged(_) => panic!("a record does not open"),
            })
            .collect(),
        Listing::Withheld(_) => panic!("the details are withheld"),
    }
}

fn names(listing: Listing) -> Vec<String> {
    full(listing).into_iter().map(|c| c.settings.name).collect()
}

fn in_workspace(name: &str, id: &str) -> Draft {
    Draft { scope_kind: Some(ScopeKind::Workspace), workspace_id: id.to_owned(), ..draft(name) }
}

#[tokio::test]
async fn a_connection_is_read_back_as_saved() {
    let f = Fixture::new().await;
    let mut d = draft("shop");
    d.settings.database = "orders".to_owned();
    d.settings.env_label = " QA ".to_owned();
    d.settings.color = "#a1B2c3".to_owned();
    d.settings.comment = "two\nlines".to_owned();
    d.settings.schema_filter = vec!["public".to_owned()];
    d.settings.sensitive_columns = vec!["*.token".to_owned()];
    d.settings.ssl_ca_path = "~/ca.pem".to_owned();
    d.settings.warn_before_prod_writes = false;
    let saved = f.save(d, CANARY).await.unwrap();
    assert_eq!((saved.port, saved.ssl_mode, saved.settings.env_label.as_str()), (5432, SslMode::Require, "qa"));
    assert!(saved.has_password && !saved.has_key_password && saved.prod_like());
    assert_eq!(f.db.get(&saved.id, "").await.unwrap(), saved);
    assert_eq!(full(f.db.list("").await.unwrap()), vec![saved.clone()]);
    assert!(!format!("{saved:?}").contains(CANARY));
    // The password is in the secret store only, and the record is sealed.
    let holds = "SELECT COUNT(*) FROM database_connections WHERE instr(CAST(sealed_body AS TEXT), 'db.example') > 0";
    assert_eq!(f.number(holds).await, 0);
}

#[tokio::test]
async fn an_update_keeps_the_creation_time_and_moves_the_other() {
    let f = Fixture::new().await;
    let first = f.save(draft("shop"), "").await.unwrap();
    f.clock.advance(std::time::Duration::from_secs(5));
    let mut d = draft_of(&first);
    d.settings.name = "store".to_owned();
    let second = f.db.save(crate::SaveInput { draft: d, ..Default::default() }).await.unwrap();
    assert_eq!((second.id.as_str(), second.created_at), (first.id.as_str(), first.created_at));
    assert!(second.updated_at > first.updated_at);
    assert_eq!(names(f.db.list("").await.unwrap()), ["store"]);
}

#[tokio::test]
async fn names_are_free_per_scope_and_scopes_do_not_change() {
    let f = Fixture::new().await;
    let global_one = f.save(draft("shop"), "").await.unwrap();
    assert_eq!(code(f.save(draft("shop"), "").await), Code::DatabaseNameTaken);
    f.save(in_workspace("shop", "w1"), "").await.unwrap();
    f.save(in_workspace("shop", "w2"), "").await.unwrap();
    let mut moved = draft_of(&global_one);
    moved.scope_kind = Some(ScopeKind::Workspace);
    moved.workspace_id = "w1".to_owned();
    assert_eq!(code(f.save(moved, "").await), Code::DatabaseInvalidConnection);
    assert_eq!(f.db.get(&global_one.id, "w1").await.unwrap().scope, global());
}

#[tokio::test]
async fn another_workspace_does_not_see_a_connection() {
    let f = Fixture::new().await;
    let c = f.save(in_workspace("mine", "w1"), CANARY).await.unwrap();
    for other in ["", "w2"] {
        assert_eq!(code(f.db.get(&c.id, other).await), Code::DatabaseNotFound);
        assert_eq!(code(f.db.delete(c.id.clone(), other.to_owned()).await), Code::DatabaseNotFound);
        assert_eq!(code(f.db.duplicate(c.id.clone(), other.to_owned(), String::new()).await), Code::DatabaseNotFound);
        assert_eq!(code(f.db.list_history(&c.id, other, "", 0).await), Code::DatabaseNotFound);
        assert_eq!(code(f.db.clear_history(&c.id, other).await), Code::DatabaseNotFound);
        assert_eq!(
            code(f.db.provide_secret(&c.id, other, crate::Secrets { password: super::secret("x"), ..Default::default() }, None).await),
            Code::DatabaseNotFound
        );
        assert_eq!(names(f.db.list(other).await.unwrap()), Vec::<String>::new());
    }
    // An update that claims the other workspace does not find it either.
    let mut stolen = draft_of(&c);
    stolen.workspace_id = "w2".to_owned();
    assert_eq!(code(f.save(stolen, "").await), Code::DatabaseNotFound);
    assert_eq!(f.db.get(&c.id, "w1").await.unwrap(), c);
}

#[tokio::test]
async fn a_copy_has_no_password_and_a_free_name() {
    let f = Fixture::new().await;
    let source = f.save(draft("shop"), CANARY).await.unwrap();
    let copy = |name: &str| f.db.duplicate(source.id.clone(), String::new(), name.to_owned());
    let first = copy("").await.unwrap();
    assert_eq!((first.settings.name.as_str(), first.has_password), ("shop (copy)", false));
    assert_ne!(first.id, source.id);
    assert_eq!(copy("").await.unwrap().settings.name, "shop (copy 2)");
    assert_eq!(code(copy("shop").await), Code::DatabaseNameTaken);
    assert_eq!(code(copy(" x").await), Code::DatabaseInvalidConnection);
    assert_eq!(f.number("SELECT COUNT(*) FROM secret_records").await, 1);
    let long = f.save(draft(&"é".repeat(100)), "").await.unwrap();
    let cut = f.db.duplicate(long.id, String::new(), String::new()).await.unwrap().settings.name;
    assert_eq!((cut.chars().count(), cut.ends_with("é (copy)")), (100, true));
}

#[tokio::test]
async fn a_delete_takes_the_history_and_the_secrets() {
    let f = Fixture::new().await;
    let c = f.save(draft("shop"), CANARY).await.unwrap();
    f.db.record(&c, super::history::ran("SELECT 1", &f)).await;
    f.db.delete(c.id.clone(), String::new()).await.unwrap();
    for table in ["database_connections", "database_history", "secret_records"] {
        assert_eq!(f.number(format!("SELECT COUNT(*) FROM {table}")).await, 0, "{table}");
    }
}

#[tokio::test]
async fn an_ssh_configuration_must_be_seen_from_the_scope() {
    let f = Fixture::new().await;
    let with = |mut d: Draft, id: &str| {
        d.settings.ssh_config_id = id.to_owned();
        d
    };
    let tunnelled = f.save(with(draft("a"), "ssh-global"), "").await.unwrap();
    f.save(with(in_workspace("b", "w1"), "ssh-w1"), "").await.unwrap();
    f.save(with(in_workspace("c", "w1"), "ssh-global"), "").await.unwrap();
    for (d, id) in [(draft("d"), "ssh-w1"), (in_workspace("d", "w2"), "ssh-w1"), (draft("d"), "gone")] {
        assert_eq!(code(f.save(with(d, id), "").await), Code::DatabaseInvalidConnection, "{id}");
    }
    let broken = f.save(with(draft("d"), "ssh-broken"), "").await.unwrap_err();
    assert_eq!((broken.code(), broken.to_string().contains("about a host")), (Code::Unavailable, false));

    let (seen, hidden) = f.db.config_users("ssh-global", "").await.unwrap();
    assert_eq!((seen, hidden), (vec![ConfigUser { id: tunnelled.id, name: "a".to_owned() }], 1));

    let none = Fixture::locked(None);
    none.unlock().await;
    assert_eq!(code(none.save(with(draft("a"), "ssh-global"), "").await), Code::DatabaseInvalidConnection);
}

#[tokio::test]
async fn an_edit_of_the_database_is_noticed() {
    let f = Fixture::new().await;
    let c = f.save(draft("shop"), "").await.unwrap();
    for change in ["ssh_config_id = 'ssh-global'", "name = 'other'", "scope_kind = 'workspace', scope_id = 'w1'"] {
        let restore = format!("CREATE TABLE kept AS SELECT * FROM database_connections; UPDATE database_connections SET {change};");
        f.run(restore).await;
        assert!(f.db.get(&c.id, "w1").await.is_err(), "{change}");
        f.run("DELETE FROM database_connections; INSERT INTO database_connections SELECT * FROM kept; DROP TABLE kept;".to_owned()).await;
        assert!(f.db.get(&c.id, "").await.is_ok(), "{change}");
    }
}

#[tokio::test]
async fn a_locked_vault_names_the_connections_and_refuses_the_rest() {
    let f = Fixture::new().await;
    let c = f.save(draft("shop"), CANARY).await.unwrap();
    f.vault.lock();
    let Listing::Withheld(summaries) = f.db.list("").await.unwrap() else { panic!("the details are shown") };
    assert_eq!((summaries.len(), summaries[0].name.as_str()), (1, "shop"));
    let locked = Code::FailedPrecondition;
    assert_eq!(code(f.db.get(&c.id, "").await), locked);
    assert_eq!(code(f.save(draft("new"), "").await), locked);
    assert_eq!(code(f.db.delete(c.id.clone(), String::new()).await), locked);
    assert_eq!(code(f.db.duplicate(c.id.clone(), String::new(), String::new()).await), locked);
    assert_eq!(code(f.db.list_history(&c.id, "", "", 0).await), locked);
    assert_eq!(code(f.db.clear_history(&c.id, "").await), locked);
    let secrets = crate::Secrets { password: super::secret(CANARY), ..Default::default() };
    assert_eq!(code(f.db.provide_secret(&c.id, "", secrets, None).await), locked);
    assert_eq!(f.number("SELECT COUNT(*) FROM database_connections").await, 1);
}

#[tokio::test]
async fn a_provided_password_is_not_an_empty_one() {
    let f = Fixture::new().await;
    let refused = f.db.provide_secret("any", "", crate::Secrets::default(), None).await.unwrap_err();
    let words = "database.invalid_connection: a secret must be between 1 and 4096 bytes";
    assert_eq!((refused.code(), refused.to_string().as_str()), (Code::DatabaseInvalidConnection, words));
}

#[tokio::test]
async fn a_scope_holds_at_most_512_connections() {
    let f = Fixture::new().await;
    f.run(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 512) \
         INSERT INTO database_connections SELECT 'x' || i, 'global', '', 'x' || i, '', 'v1', x'00', 0, 0 FROM n;"
            .to_owned(),
    )
    .await;
    assert_eq!(code(f.save(draft("one more"), "").await), Code::DatabaseInvalidConnection);
    f.save(in_workspace("in another scope", "w1"), "").await.unwrap();
}

#[tokio::test]
async fn a_parsed_url_gives_only_what_it_said() {
    let f = Fixture::new().await;
    let found = f.db.parse_url("mysql://app@10.0.0.5:3307/shop?sslmode=verify-ca").await.unwrap();
    let d = &found.draft;
    assert_eq!(
        (d.settings.host.as_str(), d.port, d.settings.database.as_str(), d.settings.user.as_str()),
        ("10.0.0.5", 3307, "shop", "app")
    );
    assert_eq!((d.ssl_mode, found.password_present, found.pending_id.as_str()), (SslChoice::Mode(SslMode::VerifyCa), false, ""));
    assert_eq!((d.settings.name.as_str(), d.scope_kind, d.auth), ("", None, None));
}

#[tokio::test]
async fn refusals_do_not_quote_what_was_given() {
    let f = Fixture::new().await;
    for url in [format!("postgres://u:{CANARY}@h h/x"), format!("redis://u:{CANARY}@h/x"), format!("postgres://u:{CANARY}%zz@h/x")] {
        let err = f.db.parse_url(&url).await.err().unwrap();
        assert_eq!(err.code(), Code::DatabaseInvalidURL);
        assert!(!format!("{err:?}").contains("canary"), "{err}");
    }
    let mut d = draft("x");
    d.settings.host = CANARY.repeat(20);
    let err = f.save(d, CANARY).await.unwrap_err();
    assert!(!format!("{err:?}").contains("canary"), "{err}");
}

#[test]
fn a_url_is_refused_rather_than_read_weaker_than_it_says() {
    for url in [
        "postgres://app:pa/ss@db.example/shop",
        "postgres://app:pa#ss@db.example/shop",
        "postgres://app@db.example/shop?sslmode=verfy-full",
        "postgres://app@db.example/shop?sslmode=verify-full;x=1",
        "postgres://app@db.example/shop?a=1;sslmode=verify-full",
        "postgres://app@db.example/shop?sslmode=%zz",
        "mysql://app@db.example/shop?useSSL=yes",
        "mysql://app@db.example/shop?ssl=1",
        "postgres://u:2024/xy@db.example",
        "postgres://app@db.example/shop?SSLMODE=verfy-full",
        "postgres://app@db.example/shop?sslmode=require&sslMode=VERIFY_IDENTITY",
        "mysql://app@db.example/shop?useSSL=TRUE&ssl=false",
        "mysql://app@db.example/shop?tls=custom",
        "postgres://app@db.example/shop?tls=skip-verify",
        "mysql://app@db.example/shop?tls=skip-verify&useSSL=false",
        "mysql://app@db.example/shop?tls=preferred&sslmode=disable",
        "mysql://app@db.example/shop?tls=false&tls=true",
        "mysql://app@db.example/shop?sslmode=disable&requireSSL=true",
        "mysql://app@db.example/shop?ssl=false&verifyServerCertificate=true",
        "mysql://app@db.example/shop?verifyServerCertificate=maybe",
        "postgres://app@db.example/shop?other=me@x",
        "mysql://app@db.example/shop?sslmode=require&useSSL=true&ssl=false",
        "mysql://app@db.example/shop?sslmode=require&ssl=false&verifyServerCertificate=true",
        "postgres://app@db.example/shop?%73slmode=verify-full;x=1",
        "postgres://app@db.example/shop?ss%6Cmode=verify-full;x=1",
        "mysql://app@db.example/shop?%55se%53SL=%zz",
        "mysql://app@db.example/shop?sslaccept=strict",
        "mysql://app@db.example/shop?ssl_mode=verify_identity",
        "mysql://app@db.example/shop?ssl_verify_cert=true",
        "mysql://app@db.example/shop?ssl_verify_identity=true",
        "mysql://app@db.example/shop?trustServerCertificate=false",
        "mysql://app@db.example/shop?rejectUnauthorized=true",
        "mysql://app@db.example/shop?%20sslmode=verify-full",
        "postgres://app@db.example/shop?SSLROOTCERT=/ca.pem",
        "postgres://app@db.example/shop?ssl_min_protocol_version=TLSv1.3",
        "postgres://app@db.example/shop?application_name=team#1&sslmode=verify-full",
        "postgres://app@db.example/shop#a%73%73l",
        "postgres://app@db.example/shop#tls",
        "mysql://app@db.example/shop?ssl={\"rejectUnauthorized\":true}",
        "mysql://app@db.example/shop?ssl=require&sslmode=disable",
        "mysql://app@db.example/shop?useSSL=false&requireSSL=true",
        "jdbc:postgresql://db.example/shop?ssl&useSSL=false",
        "postgres://app@db.example/shop?sslmode=require&ssl=false",
        "mysql://app@db.example/shop?useSSL=false&sslmode=verify-full",
        "mysql://app@db.example/shop?ssl=verify-ca&useSSL=false",
        "mysql://app@db.example/shop?sslCA=/a&ssl-ca=/b",
        "mysql://app@db.example/shop?sslcert=/a&ssl-cert=/b",
        "mysql://app@db.example/shop?sslKey=/a&ssl-key=/b",
        "postgres://app@db.example/shop?sslrootcert=/a&sslrootcert=/b",
    ] {
        assert!(crate::url::parse(url).is_err(), "{url}");
    }
    for url in [
        "postgres://app:p%40ss@db.example/shop?sslmode=prefer",
        "postgres://app@db.example/shop?other=%zz",
        "postgres://app@db.example/shop#frag",
        "postgres://app@db.example/shop?channel_binding=require#1",
    ] {
        assert!(crate::url::parse(url).is_ok(), "{url}");
    }
    for (query, mode) in [
        ("SSLMODE=verify-full", SslMode::VerifyFull),
        ("tls=true", SslMode::VerifyFull),
        ("tls=TRUE&sslmode=require", SslMode::VerifyFull),
        ("tls=skip-verify", SslMode::Require),
        ("tls=Preferred", SslMode::Require),
        ("tls=skip-verify&sslmode=verify-full", SslMode::VerifyFull),
        ("tls=false", SslMode::Disable),
        ("requireSSL=true", SslMode::Require),
        ("useSSL=true&verifyServerCertificate=true", SslMode::VerifyCa),
        ("sslmode=require&verifyServerCertificate=true", SslMode::VerifyCa),
        ("useSSL=true&verifyServerCertificate=false", SslMode::Require),
        ("ssl=require", SslMode::Require),
        ("ssl=verify-full", SslMode::VerifyFull),
        ("ssl=true", SslMode::Require),
        ("sslmode=require%20", SslMode::Require),
        ("sslmode=verify-full+", SslMode::VerifyFull),
        ("useSSL=true%20&requireSSL=false", SslMode::Require),
        ("sslmode=no-verify", SslMode::Require),
        ("sslmode=disable&ssl=false", SslMode::Disable),
    ] {
        let url = format!("mysql://app@db.example/shop?{query}");
        assert_eq!(crate::url::parse(&url).unwrap().ssl_mode, Some(mode), "{query}");
    }
    // `requireSSL=false` alone turns nothing off.
    assert_eq!(crate::url::parse("mysql://app@db.example/shop?requireSSL=false").unwrap().ssl_mode, None);
    // pgjdbc takes `ssl` for verify-full where no `sslmode` is given; libpq and MySQL do not.
    for (url, mode) in [
        ("jdbc:postgresql://db.example/shop?ssl=true", SslMode::VerifyFull),
        ("jdbc:postgresql://db.example/shop?ssl", SslMode::VerifyFull),
        ("JDBC:postgres://db.example/shop?ssl=TRUE&verifyServerCertificate=true", SslMode::VerifyFull),
        ("jdbc:postgresql://db.example/shop?ssl=true&sslmode=require", SslMode::Require),
        ("postgresql://db.example/shop?ssl=true", SslMode::Require),
        ("jdbc:mysql://db.example/shop?ssl=true", SslMode::Require),
        ("jdbc:mysql://db.example/shop?tls=true", SslMode::VerifyFull),
        ("mariadb://db.example/shop?tls=true", SslMode::VerifyFull),
        ("postgresql://db.example/shop?tls=true", SslMode::Require),
    ] {
        assert_eq!(crate::url::parse(url).unwrap().ssl_mode, Some(mode), "{url}");
    }
    // MySQL's own names of the files, which Go takes and drops; one file said twice is one file.
    let files = "ssl-mode=VERIFY_IDENTITY&ssl-ca=%2Fca.pem&ssl-cert=%2Fc.pem&ssl-key=%2Fk.pem";
    let found = crate::url::parse(&format!("mysql://app@db.example/shop?{files}")).unwrap();
    let paths = (found.ssl_ca_path.as_str(), found.ssl_cert_path.as_str(), found.ssl_key_path.as_str());
    assert_eq!((found.ssl_mode, paths), (Some(SslMode::VerifyFull), ("/ca.pem", "/c.pem", "/k.pem")));
    let both = "ssl-ca=%2Fa&sslCA=/a&ssl-cert=/c&sslcert=/c&ssl-key=&sslKey=/k";
    let found = crate::url::parse(&format!("mysql://app@db.example/shop?{both}")).unwrap();
    assert_eq!((found.ssl_ca_path.as_str(), found.ssl_cert_path.as_str(), found.ssl_key_path.as_str()), ("/a", "/c", "/k"));
    let found = crate::url::parse("jdbc:postgresql://x:5432/db?user=me@x&password=p@w").unwrap();
    assert_eq!((found.user.as_str(), found.password.as_slice()), ("me@x", b"p@w".as_slice()));
}
