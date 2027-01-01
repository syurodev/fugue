use fugue_store::{DbConnection, DbEngine, DbParsedUrl, DbSslMode, SecretText};

use super::*;

fn apply(mut draft: Draft, edits: impl IntoIterator<Item = Edit>) -> Draft {
    for edit in edits {
        draft.apply(edit);
    }
    draft
}

/// What the host answers for a URL, with its password held under `pending-1`.
fn parsed(engine: DbEngine, host: &str, port: u32, ssl_mode: DbSslMode, password: bool) -> Edit {
    Edit::Url(Box::new(DbParsedUrl {
        engine,
        host: host.into(),
        port,
        database: "orders".into(),
        user: "app".into(),
        ssl_mode,
        password_present: password,
        pending_id: if password { "pending-1".into() } else { String::new() },
        ..Default::default()
    }))
}

fn new() -> Draft {
    Draft::new("ws-1")
}

fn pasted() -> Draft {
    apply(new(), [parsed(DbEngine::Postgres, "db.example.internal", 0, DbSslMode::VerifyFull, true)])
}

fn held(draft: &Draft) -> Option<&str> {
    draft.held.as_ref().map(|held| held.id.as_str())
}

fn secrets(draft: &Draft, typed: &str) -> (bool, String) {
    let secrets = draft.secrets(SecretText::new(typed.into()), SecretText::new(String::new()));
    (secrets.password.is_some(), secrets.pending_id)
}

#[test]
fn a_url_fills_the_form_and_shows_without_its_password() {
    let draft = apply(new(), [parsed(DbEngine::Postgres, "db.example.internal", 6432, DbSslMode::VerifyFull, true)]);
    assert_eq!((draft.host.as_str(), draft.port.as_str()), ("db.example.internal", "6432"));
    assert_eq!((draft.database.as_str(), draft.user.as_str()), ("orders", "app"));
    assert_eq!(draft.ssl_mode, DbSslMode::VerifyFull);
    assert_eq!(held(&draft), Some("pending-1"));
    assert_eq!(draft.url, "postgresql://app@db.example.internal:6432/orders?sslmode=verify-full");
}

#[test]
fn a_mysql_url_moves_the_engine_and_takes_its_default_port() {
    let draft = apply(new(), [parsed(DbEngine::MySql, "mysql.example.internal", 0, DbSslMode::Default, false)]);
    assert_eq!((draft.engine, draft.port.as_str()), (DbEngine::MySql, "3306"));
    assert_eq!(draft.url, "mysql://app@mysql.example.internal:3306/orders");
    assert!(!draft.held_lost);
}

#[test]
fn the_url_escapes_what_would_end_a_part_and_brackets_an_address() {
    let mut draft = apply(new(), [parsed(DbEngine::Postgres, "::1", 0, DbSslMode::Default, false)]);
    draft.user = "a@b".into();
    draft.apply(parsed(DbEngine::Postgres, "::1", 0, DbSslMode::Default, false));
    assert_eq!(draft.url, "postgresql://app@[::1]:5432/orders?sslmode=disable");
    assert_eq!(crate::url::escaped("a@b/c d"), "a%40b%2Fc%20d");
}

#[test]
fn a_url_without_a_password_keeps_the_held_one_only_for_the_same_server() {
    let same = apply(pasted(), [parsed(DbEngine::Postgres, "db.example.internal", 5432, DbSslMode::Default, false)]);
    assert_eq!((held(&same), same.held_lost), (Some("pending-1"), false));
    let away = apply(pasted(), [parsed(DbEngine::Postgres, "elsewhere.example.internal", 0, DbSslMode::Default, false)]);
    assert_eq!((held(&away), away.held_lost), (None, true));
    let again = apply(away, [parsed(DbEngine::Postgres, "elsewhere.example.internal", 0, DbSslMode::Default, true)]);
    assert_eq!((held(&again), again.held_lost), (Some("pending-1"), false));
}

#[test]
fn the_held_password_goes_when_the_server_or_the_way_to_it_changes() {
    for edit in [
        Edit::Host("other.example.internal".into()),
        Edit::Port("6432".into()),
        Edit::SshConfig("ssh-1".into()),
        Edit::CaPath("/etc/ca.pem".into()),
        Edit::SslMode(DbSslMode::Require),
        Edit::UrlPasswordLost,
    ] {
        let draft = apply(pasted(), [edit]);
        assert_eq!((held(&draft), draft.held_lost), (None, true));
        assert_eq!(secrets(&draft, "").1, "");
    }
}

#[test]
fn the_held_password_stays_for_what_does_not_change_the_route() {
    let edits = [Edit::Name("Orders".into()), Edit::Host("db.example.internal".into()), Edit::Database("shop".into())];
    let draft = apply(apply(pasted(), edits), [Edit::SslMode(DbSslMode::VerifyFull)]);
    assert_eq!((held(&draft), draft.held_lost), (Some("pending-1"), false));
    // A URL with no mode was held for the default, so turning SSL off is weaker.
    let plain = apply(new(), [parsed(DbEngine::Postgres, "db.example.internal", 0, DbSslMode::Default, true)]);
    assert_eq!(held(&apply(plain, [Edit::SslMode(DbSslMode::Disable)])), None);
}

#[test]
fn a_typed_password_wins_over_the_held_one() {
    assert_eq!(secrets(&pasted(), ""), (false, "pending-1".into()));
    assert_eq!(secrets(&pasted(), "typed"), (true, String::new()));
}

#[test]
fn no_sign_in_drops_the_typed_and_the_held_password() {
    let draft = apply(pasted(), [Edit::Password(true), Edit::SignIn(DbAuth::NoAuth)]);
    assert!(!draft.password_typed && draft.held.is_none());
    assert_eq!(secrets(&draft, "left over"), (false, String::new()));
}

#[test]
fn typing_a_password_and_removing_the_stored_one_exclude_each_other() {
    let draft = apply(new(), [Edit::ClearPassword(true), Edit::Password(true)]);
    assert!(draft.password_typed && !draft.clear_password);
    let draft = apply(draft, [Edit::ClearPassword(true)]);
    assert!(!draft.password_typed && draft.clear_password);
    let draft = apply(new(), [Edit::ClearKeyPassword(true), Edit::KeyPassword(true)]);
    assert!(draft.key_password_typed && !draft.clear_key_password);
}

#[test]
fn only_this_machine_is_loopback() {
    for host in ["localhost", "127.0.0.1", "127.8.9.1", "::1", "[::1]", "LOCALHOST"] {
        assert!(is_loopback(host), "{host}");
    }
    assert!(!is_loopback("127.0.0.1.evil.example"));
    assert!(!is_loopback("db.example.internal"));
}

#[test]
fn the_ssl_mode_follows_the_host_and_tunnel_until_it_is_chosen() {
    assert_eq!(new().ssl_mode, DbSslMode::Require);
    let local = apply(new(), [Edit::Host("localhost".into())]);
    assert_eq!(local.ssl_mode, DbSslMode::Disable);
    assert_eq!(apply(local.clone(), [Edit::SshConfig("ssh-1".into())]).ssl_mode, DbSslMode::Require);
    assert_eq!(apply(local.clone(), [Edit::Host("db.example.internal".into())]).ssl_mode, DbSslMode::Require);
    let chosen = apply(local, [Edit::SslMode(DbSslMode::VerifyCa), Edit::Host("db.example.internal".into())]);
    assert_eq!(chosen.ssl_mode, DbSslMode::VerifyCa);
}

#[test]
fn a_default_port_moves_with_the_engine_and_a_chosen_one_stays() {
    assert_eq!(apply(new(), [Edit::Engine(DbEngine::MySql)]).port, "3306");
    assert_eq!(apply(new(), [Edit::Port("6000".into()), Edit::Engine(DbEngine::MySql)]).port, "6000");
    let draft = apply(pasted(), [Edit::Engine(DbEngine::MySql)]);
    assert!(draft.held.is_none() && draft.url.is_empty());
}

#[test]
fn a_new_connection_has_no_label_and_takes_the_workspace_it_is_made_in() {
    assert_eq!(new().env_label, "");
    assert_eq!(new().scope, DbScope::Workspace);
    assert_eq!(Draft::new("").scope, DbScope::Global);
}

fn saved() -> DbConnection {
    DbConnection {
        id: "c1".into(),
        name: "Orders".into(),
        engine: DbEngine::Postgres,
        host: "db.example.internal".into(),
        port: 5432,
        database: "orders".into(),
        user: "app".into(),
        env_label: "stg".into(),
        scope: DbScope::Global,
        has_password: true,
        has_key_password: true,
        ..DbConnection::draft()
    }
}

#[test]
fn a_saved_connection_keeps_its_scope_and_fills_no_secret() {
    let draft = apply(Draft::of(&saved()), [Edit::Scope(DbScope::Workspace)]);
    assert_eq!(draft.scope, DbScope::Global);
    assert!(draft.has_password && draft.has_key_password);
    assert!(!draft.password_typed && !draft.key_password_typed && draft.held.is_none());
    assert_eq!(secrets(&draft, ""), (false, String::new()));
}

#[test]
fn it_is_dirty_for_a_typed_secret_or_a_changed_setting_and_clean_when_it_returns() {
    let base = Draft::of(&saved());
    assert!(!base.clone().is_dirty(&base));
    for edit in [Edit::Password(true), Edit::ClearPassword(true), Edit::Comment("x".into()), Edit::Color("#ef4444".into())] {
        assert!(apply(base.clone(), [edit]).is_dirty(&base));
    }
    let back = apply(base.clone(), [Edit::Name("New".into()), Edit::Name("Orders".into())]);
    assert!(!back.is_dirty(&base));
    assert!(pasted().is_dirty(&new()));
}

#[test]
fn what_is_sent_is_trimmed_lower_cased_and_has_no_user_without_sign_in() {
    let mut draft = apply(Draft::of(&saved()), [Edit::EnvLabel(" PROD ".into()), Edit::Host(" db.example.internal ".into())]);
    draft.apply(Edit::Schemas(vec![" public ".into(), "".into()]));
    draft.apply(Edit::Sensitive("public.users.email\n\n  public.cards.* \n".into()));
    let sent = draft.connection().unwrap();
    assert_eq!((sent.env_label.as_str(), sent.host.as_str()), ("prod", "db.example.internal"));
    assert_eq!(sent.schema_filter, ["public"]);
    assert_eq!(sent.sensitive_columns, ["public.users.email", "public.cards.*"]);
    let open = apply(draft, [Edit::SignIn(DbAuth::NoAuth)]);
    assert_eq!(open.connection().unwrap().user, "");
    assert!(apply(new(), [Edit::Port("x".into())]).connection().is_none());
}

#[test]
fn a_key_password_goes_only_with_a_key() {
    let typed = || SecretText::new("k".into());
    let bare = new().secrets(SecretText::new(String::new()), typed());
    assert!(bare.key_password.is_none());
    let keyed = apply(new(), [Edit::KeyPath("/etc/client.key".into())]);
    assert!(keyed.secrets(SecretText::new(String::new()), typed()).key_password.is_some());
}

#[test]
fn a_stored_password_stays_behind_when_the_server_or_the_way_to_it_changes() {
    let mut saved = apply(new(), [Edit::Host("db.example.internal".into()), Edit::User("app_reader".into())]);
    saved.id = "db-1".into();
    let keeps = |edit: Edit| apply(saved.clone(), [edit]).keeps_stored(&saved);
    assert!(keeps(Edit::Name("Orders".into())));
    assert!(keeps(Edit::Database("orders".into())));
    assert!(keeps(Edit::SslMode(DbSslMode::VerifyFull)));
    assert!(!keeps(Edit::SslMode(DbSslMode::Disable)));
    assert!(!keeps(Edit::Host("other.example.internal".into())));
    assert!(!keeps(Edit::Port("6432".into())));
    assert!(!keeps(Edit::User("someone".into())));
    assert!(!keeps(Edit::SshConfig("ssh-1".into())));
    assert!(!keeps(Edit::CaPath("/tmp/ca.pem".into())));
    assert!(!keeps(Edit::CertPath("/tmp/client.pem".into())));
    assert!(!keeps(Edit::KeyPath("/tmp/client.key".into())));
    assert!(!keeps(Edit::Engine(DbEngine::MySql)));
}
