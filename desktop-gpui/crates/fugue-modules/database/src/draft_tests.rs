use fugue_store::{DbConnection, DbEngine, DbParsedUrl, DbSslMode, SecretText};

use super::*;
use crate::secret_state::Lost;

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
    let read = DbParsedUrl {
        engine: DbEngine::Postgres,
        host: "::1".into(),
        user: "a@b:c".into(),
        database: "x/y?z d".into(),
        ..Default::default()
    };
    let draft = apply(new(), [Edit::Url(Box::new(read))]);
    assert_eq!(draft.url, "postgresql://a%40b%3Ac@[::1]:5432/x%2Fy%3Fz%20d?sslmode=disable");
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
        Edit::NotKept { password: true, key_password: false, why: Lost::SaveFailed },
    ] {
        let draft = apply(pasted(), [edit]);
        assert_eq!(held(&draft), None);
        assert!(draft.held_lost || draft.password_lost.is_some());
        assert_eq!(secrets(&draft, "").1, "");
    }
}

#[test]
fn the_held_password_goes_when_the_user_is_changed_by_hand() {
    let other = apply(pasted(), [Edit::User("other".into())]);
    assert_eq!((held(&other), other.held_lost), (None, true));
    assert_eq!(secrets(&other, "").1, "");
    // The same text again, as an input says it back, keeps it.
    let same = apply(pasted(), [Edit::User("app".into())]);
    assert_eq!((held(&same), same.held_lost), (Some("pending-1"), false));
    // Spaces around the name are not sent, so it is the same user.
    let spaced = apply(pasted(), [Edit::User("app ".into())]);
    assert_eq!((held(&spaced), spaced.held_lost), (Some("pending-1"), false));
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
    for host in ["localhost", "127.0.0.1", "127.8.9.1", "::1", "0:0:0:0:0:0:0:1", "::ffff:127.0.0.1", "LOCALHOST"] {
        assert!(is_loopback(host), "{host}");
    }
    for host in ["127.0.0.1.evil.example", "db.example.internal", "::ffff:10.0.0.1", "127.1", "[::1]", ""] {
        assert!(!is_loopback(host), "{host}");
    }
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
fn what_is_sent_is_trimmed_lower_cased_and_has_the_user_also_without_sign_in() {
    let mut draft = apply(Draft::of(&saved()), [Edit::EnvLabel(" PROD ".into()), Edit::Host(" db.example.internal ".into())]);
    draft.apply(Edit::Schemas(vec![" public ".into(), "".into()]));
    draft.apply(Edit::Sensitive("public.users.email\n\n  public.cards.* \n".into()));
    let sent = draft.connection().unwrap();
    assert_eq!((sent.env_label.as_str(), sent.host.as_str()), ("prod", "db.example.internal"));
    assert_eq!(sent.schema_filter, ["public"]);
    assert_eq!(sent.sensitive_columns, ["public.users.email", "public.cards.*"]);
    let open = apply(draft, [Edit::SignIn(DbAuth::NoAuth)]);
    assert_eq!(open.connection().unwrap().user, "app", "the host wants one for every sign-in");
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
fn a_record_that_says_what_the_form_says_is_loaded_and_is_no_change_elsewhere() {
    let base = Draft::of(&saved());
    let theirs = DbConnection { comment: "same".into(), ..saved() };
    let mine = apply(base.clone(), [Edit::Comment("same".into())]);
    assert!(mine.takes_whole(&base, &theirs));
    assert!(base.clone().takes_whole(&base, &DbConnection { comment: "other".into(), ..saved() }));
    assert!(!mine.takes_whole(&base, &DbConnection { comment: "other".into(), ..saved() }));
    // A typed secret would go with a load, and saving replaces nothing.
    let (mut seen, mut typed) = (base.clone(), apply(mine, [Edit::Password(true)]));
    assert!(!typed.takes_whole(&seen, &theirs));
    assert!(!typed.follow(&mut seen, theirs));
    assert!(typed.password_typed);
}

#[test]
fn removing_a_secret_ends_when_the_newer_record_has_none() {
    let bare = DbConnection { has_password: false, has_key_password: false, ..saved() };
    let removing = [Edit::ClearPassword(true), Edit::ClearKeyPassword(true)];
    for edits in [removing.to_vec(), [removing.to_vec(), vec![Edit::Comment("mine".into())]].concat()] {
        let (mut base, mut draft) = (Draft::of(&saved()), apply(Draft::of(&saved()), edits));
        draft.follow(&mut base, bare.clone());
        assert!(!draft.clear_password && !draft.clear_key_password);
    }
}

#[test]
fn another_engine_says_that_the_password_of_the_url_is_gone() {
    let draft = apply(pasted(), [Edit::Engine(DbEngine::MySql)]);
    assert!(draft.held.is_none() && draft.held_lost);
    assert!(draft.password_words(&new()).error.is_some());
    assert!(!apply(new(), [Edit::Engine(DbEngine::MySql)]).held_lost);
}

#[test]
fn a_refused_name_is_said_until_the_name_changes() {
    let refused = apply(Draft::of(&saved()), [Edit::Saving(true), Edit::NameRefused("taken"), Edit::Saving(false)]);
    assert_eq!(refused.name_refused, Some("taken"));
    let later = apply(refused.clone(), [Edit::Comment("x".into()), Edit::Host("h.example.internal".into())]);
    assert_eq!(later.name_refused, Some("taken"));
    assert_eq!(apply(refused, [Edit::Name("Orders 2".into())]).name_refused, None);
}

#[test]
fn only_text_that_was_not_read_counts_as_an_unread_url() {
    let draft = pasted();
    assert!(!draft.holds_unread_url(""));
    assert!(!draft.holds_unread_url(&draft.url));
    assert!(draft.holds_unread_url("postgres://x"));
    assert!(!new().holds_unread_url(""));
}

#[test]
fn a_held_password_is_not_given_to_the_user_of_another_url() {
    let url = |user: &str| {
        let read = DbParsedUrl { host: "db.example.internal".into(), user: user.into(), ..Default::default() };
        Edit::Url(Box::new(read))
    };
    let other = apply(pasted(), [Edit::Password(true), url("other")]);
    assert_eq!((held(&other), other.held_lost), (None, true));
    assert!(!other.password_typed);
    assert_eq!(held(&apply(pasted(), [url("app")])), Some("pending-1"));
    // A user typed over the URL's does not make the password that user's own.
    let typed_over = apply(pasted(), [Edit::User("other".into()), url("other")]);
    assert_eq!((held(&typed_over), typed_over.held_lost), (None, true));
}

#[test]
fn a_refused_name_is_over_in_another_scope() {
    let refused = apply(new(), [Edit::NameRefused("taken")]);
    assert_eq!(apply(refused.clone(), [Edit::Scope(DbScope::Workspace)]).name_refused, Some("taken"));
    assert_eq!(apply(refused, [Edit::Scope(DbScope::Global)]).name_refused, None);
    // A saved connection keeps its scope, and so its refusal.
    let saved = apply(Draft::of(&saved()), [Edit::NameRefused("taken"), Edit::Scope(DbScope::Workspace)]);
    assert_eq!(saved.name_refused, Some("taken"));
}

#[test]
fn a_read_of_a_url_ends_when_the_secrets_go() {
    for why in [Lost::Closed, Lost::Locked] {
        let reading = apply(new(), [Edit::UrlReading(Some(7))]);
        assert_eq!(reading.url_read, Some(7));
        assert_eq!(apply(reading, [Edit::Gone(why)]).url_read, None);
    }
}

#[test]
fn there_is_no_way_back_while_a_save_is_on_its_way() {
    let saving = apply(new(), [Edit::Saving(true)]);
    assert!(!saving.may_leave());
    assert!(apply(saving, [Edit::Saving(false)]).may_leave());
}

#[test]
fn a_form_goes_by_itself_only_with_nothing_to_lose() {
    let base = new();
    assert!(base.clone().is_untouched(&base, ""));
    assert!(!base.clone().is_untouched(&base, "postgres://app@db.example.internal/orders"), "a URL not read yet");
    let edits = [Edit::Name("Orders".into()), Edit::Password(true), Edit::KeyPassword(true), Edit::Saving(true), Edit::UrlReading(Some(1))];
    for edit in edits {
        assert!(!apply(base.clone(), [edit]).is_untouched(&base, ""));
    }
}
