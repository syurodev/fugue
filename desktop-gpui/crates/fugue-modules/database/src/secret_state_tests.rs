use fugue_store::{DbAuth, DbConnection, DbEngine, DbParsedUrl, DbSaveMode, DbScope, DbSslMode, SecretText};

use super::*;
use crate::fields::Edit;

fn record() -> DbConnection {
    DbConnection {
        id: "c1".into(),
        name: "Orders".into(),
        engine: DbEngine::Postgres,
        host: "db.example.internal".into(),
        port: 5432,
        user: "app".into(),
        env_label: "stg".into(),
        scope: DbScope::Global,
        ssl_mode: DbSslMode::Require,
        save_mode: DbSaveMode::Forever,
        has_password: true,
        has_key_password: true,
        ssl_cert_path: "/etc/client.pem".into(),
        ssl_key_path: "/etc/client.key".into(),
        ..DbConnection::draft()
    }
}

fn with(mut draft: Draft, edits: impl IntoIterator<Item = Edit>) -> Draft {
    for edit in edits {
        draft.apply(edit);
    }
    draft
}

fn saved() -> Draft {
    Draft::of(&record())
}

fn edited(edits: impl IntoIterator<Item = Edit>) -> Draft {
    with(saved(), edits)
}

fn key_sent(draft: &Draft) -> bool {
    draft.secrets(SecretText::new(String::new()), SecretText::new("k".into())).key_password.is_some()
}

#[test]
fn a_stored_secret_follows_only_to_the_same_endpoint_kept_in_the_same_place() {
    let keeps = |edit: Edit| edited([edit]).keeps_stored(&saved());
    for stays in [Edit::Name("Other".into()), Edit::Database("shop".into()), Edit::SslMode(DbSslMode::VerifyFull)] {
        assert!(keeps(stays));
    }
    for goes in [
        Edit::SslMode(DbSslMode::Disable),
        Edit::Host("other.example.internal".into()),
        Edit::Port("6432".into()),
        Edit::User("someone".into()),
        Edit::SignIn(DbAuth::NoAuth),
        Edit::SshConfig("ssh-1".into()),
        Edit::CaPath("/tmp/ca.pem".into()),
        Edit::CertPath("/tmp/client.pem".into()),
        Edit::KeyPath("/tmp/client.key".into()),
        Edit::Engine(DbEngine::MySql),
        Edit::SaveMode(DbSaveMode::UntilRestart),
        Edit::SaveMode(DbSaveMode::Never),
    ] {
        assert!(!keeps(goes));
    }
}

#[test]
fn a_changed_place_of_keeping_says_that_both_secrets_must_be_typed() {
    let moved = edited([Edit::SaveMode(DbSaveMode::UntilRestart)]);
    assert_eq!(moved.password_words(&saved()).error, Some(KEPT_ELSEWHERE));
    assert_eq!(moved.key_password_words(&saved()).error, Some(KEY_KEPT_ELSEWHERE));
    let never = edited([Edit::SaveMode(DbSaveMode::Never)]);
    assert_eq!(never.password_words(&saved()), SecretWords { help: Some(NEVER_REMOVES), ..Default::default() });
    assert_eq!(edited([Edit::Host("x.example.internal".into())]).password_words(&saved()).error, Some(MOVED));
    assert_eq!(saved().password_words(&saved()).help, Some("Leave empty to keep the stored password."));
}

#[test]
fn a_password_of_a_failed_save_is_said_to_be_gone_until_typed_again_or_dismissed() {
    let failed = edited([Edit::NotKept { password: true, key_password: true, why: Lost::SaveFailed }]);
    let words = failed.password_words(&saved());
    assert_eq!((words.error, words.dismiss), (Some(Lost::SaveFailed.words(SecretKind::Password)), true));
    assert_eq!(failed.key_password_words(&saved()).error, Some(Lost::SaveFailed.words(SecretKind::KeyPassword)));
    // Another edit leaves it: it is not a message that the next key clears.
    let later = with(failed.clone(), [Edit::Name("Orders 2".into()), Edit::Comment("x".into())]);
    assert_eq!(later.password_lost, Some(Lost::SaveFailed));
    assert_eq!(with(failed.clone(), [Edit::Password(true)]).password_lost, None);
    let dismissed = with(failed, [Edit::Dismiss(SecretKind::Password), Edit::Dismiss(SecretKind::KeyPassword)]);
    assert_eq!((dismissed.password_lost, dismissed.key_password_lost), (None, None));
}

#[test]
fn a_lock_marks_only_the_secrets_that_were_typed() {
    let idle = edited([Edit::Gone(Lost::Locked)]);
    assert_eq!((idle.password_lost, idle.key_password_lost), (None, None));
    let typed = edited([Edit::Password(true), Edit::Gone(Lost::Closed)]);
    assert_eq!((typed.password_lost, typed.key_password_lost), (Some(Lost::Closed), None));
    assert!(!typed.password_typed);
    let keyed = edited([Edit::KeyPassword(true), Edit::Gone(Lost::Closed)]);
    assert_eq!((keyed.password_lost, keyed.key_password_lost), (None, Some(Lost::Closed)));
    // The password a URL left at the host goes the same way.
    let read = DbParsedUrl { host: "db.example.internal".into(), password_present: true, pending_id: "p".into(), ..Default::default() };
    let pasted = with(Draft::new("ws"), [Edit::Url(Box::new(read)), Edit::Gone(Lost::Closed)]);
    assert!(pasted.held.is_none() && pasted.url.is_empty());
    assert_eq!(pasted.password_lost, Some(Lost::Closed));
}

#[test]
fn a_url_read_for_a_tunnel_holds_no_password() {
    let read = DbParsedUrl { host: "db.example.internal".into(), password_present: true, pending_id: "p".into(), ..Default::default() };
    let tunnelled = with(Draft::new("ws"), [Edit::SshConfig("ssh-1".into()), Edit::Url(Box::new(read))]);
    assert!(tunnelled.held.is_none() && tunnelled.held_lost);
    assert_eq!(tunnelled.password_words(&Draft::new("ws")).error, Some(URL_LOST));
}

#[test]
fn a_key_password_goes_only_where_the_host_takes_one() {
    assert!(key_sent(&saved()));
    for edit in [Edit::SslMode(DbSslMode::Disable), Edit::SignIn(DbAuth::NoAuth), Edit::KeyPath(String::new())] {
        let draft = edited([edit]);
        assert!(!draft.takes_key_password() && !key_sent(&draft));
    }
}

#[test]
fn with_ssl_off_no_certificate_file_is_sent() {
    let off = edited([Edit::CaPath("/etc/ca.pem".into()), Edit::SslMode(DbSslMode::Disable)]);
    let sent = off.connection().unwrap();
    assert!(sent.ssl_ca_path.is_empty() && sent.ssl_cert_path.is_empty() && sent.ssl_key_path.is_empty());
    assert_eq!(off.ca_path, "/etc/ca.pem", "the form keeps it for SSL turned on again");
}

#[test]
fn nothing_the_user_fills_in_changes_while_a_save_runs() {
    let warned = saved().warn;
    let saving = edited([Edit::Saving(true), Edit::Name("Later".into()), Edit::Password(true), Edit::Warn(!warned)]);
    assert_eq!((saving.name.as_str(), saving.password_typed, saving.warn), ("Orders", false, warned));
    // What the app says still lands: the save failed and its password is gone.
    let failed = with(saving, [Edit::NotKept { password: true, key_password: false, why: Lost::SaveFailed }, Edit::Saving(false)]);
    assert_eq!(failed.password_lost, Some(Lost::SaveFailed));
    assert_eq!(with(failed, [Edit::Name("Later".into())]).name, "Later");
}

#[test]
fn a_newer_record_moves_what_changes_are_compared_with_and_keeps_them() {
    let mut base = saved();
    let mut draft = edited([Edit::Comment("mine".into())]);
    let newer = DbConnection { name: "Renamed".into(), has_password: false, ..record() };
    assert!(draft.follow(&mut base, newer));
    assert_eq!((draft.comment.as_str(), draft.name.as_str(), draft.has_password), ("mine", "Orders", false));
    assert_eq!(base.name, "Renamed");
    assert!(draft.is_dirty(&base));
    // The same settings again, say a new password elsewhere: nothing to warn of.
    let mut base = saved();
    let mut draft = edited([Edit::Comment("mine".into())]);
    assert!(!draft.follow(&mut base, DbConnection { has_password: false, ..record() }));
}

#[test]
fn a_form_with_only_a_typed_password_takes_the_newer_settings() {
    let mut base = saved();
    let mut draft = edited([Edit::Password(true)]);
    let newer = DbConnection { name: "Renamed".into(), ..record() };
    assert!(!draft.follow(&mut base, newer));
    assert_eq!((draft.name.as_str(), draft.password_typed), ("Renamed", true));
}

/// What the host answers for a URL that names a server, with or without a password of its own.
fn url(host: &str, password: bool) -> Edit {
    let pending_id = if password { "pending-1".into() } else { String::new() };
    let read = DbParsedUrl { host: host.into(), user: "app".into(), password_present: password, pending_id, ..Default::default() };
    Edit::Url(Box::new(read))
}

/// A new form with a server, a tunnel or none, and a typed password.
fn typed_for(host: &str, tunnel: &str) -> Draft {
    let edits = [Edit::Host(host.into()), Edit::User("app".into()), Edit::SshConfig(tunnel.into()), Edit::Password(true)];
    with(Draft::new("ws"), edits)
}

#[test]
fn a_url_that_moves_to_another_server_drops_the_typed_password_and_says_why() {
    let new = Draft::new("ws");
    for (tunnel, brings, said) in [
        ("", false, Lost::Moved.words(SecretKind::Password)),
        ("ssh-1", false, Lost::Moved.words(SecretKind::Password)),
        ("ssh-1", true, MOVED_URL_LOST),
    ] {
        let draft = with(typed_for("old.example.internal", tunnel), [url("new.example.internal", brings)]);
        assert!(!draft.password_typed, "{tunnel} {brings}");
        assert_eq!(draft.password_words(&new).error, Some(said), "{tunnel} {brings}");
    }
    // The URL's own password takes the place of the typed one, and the field says that.
    let held = with(typed_for("old.example.internal", ""), [url("new.example.internal", true)]);
    assert!(!held.password_typed && held.password_lost.is_none());
    assert_eq!(held.password_words(&new).help, Some("The password of the URL will be used."));
    // The same server: what was typed is still for it, through a tunnel also when the URL brings one.
    for (tunnel, brings) in [("", false), ("ssh-1", false), ("ssh-1", true)] {
        let draft = with(typed_for("db.example.internal", tunnel), [url("db.example.internal", brings)]);
        assert!(draft.password_typed && draft.password_lost.is_none(), "{tunnel} {brings}");
    }
}

#[test]
fn a_url_that_brings_a_password_ends_what_was_said_of_a_lost_one() {
    let lost = with(typed_for("db.example.internal", ""), [Edit::Gone(Lost::Locked)]);
    assert_eq!(lost.password_lost, Some(Lost::Locked));
    assert_eq!(with(lost.clone(), [url("db.example.internal", true)]).password_lost, None);
    let tunnelled = with(lost, [Edit::SshConfig("ssh-1".into()), url("db.example.internal", true)]);
    assert_eq!(tunnelled.password_lost, None);
    assert_eq!(tunnelled.password_words(&Draft::new("ws")).error, Some(URL_LOST));
}

#[test]
fn a_newer_record_for_another_server_drops_both_typed_secrets() {
    let secrets = || edited([Edit::Password(true), Edit::KeyPassword(true)]);
    for newer in [
        DbConnection { host: "other.example.internal".into(), ..record() },
        DbConnection { port: 6432, ..record() },
        DbConnection { user: "someone".into(), ..record() },
        DbConnection { ssh_config_id: "ssh-1".into(), ..record() },
        DbConnection { ssl_mode: DbSslMode::Disable, ..record() },
    ] {
        let (mut base, mut draft) = (saved(), secrets());
        assert!(!draft.follow(&mut base, newer));
        assert!(!draft.password_typed && !draft.key_password_typed);
        assert_eq!((draft.password_lost, draft.key_password_lost), (Some(Lost::Moved), Some(Lost::Moved)));
        assert_eq!(draft.password_words(&base).error, Some(Lost::Moved.words(SecretKind::Password)));
    }
    // The same server under other settings, and changes of the form's own that stay: nothing is dropped.
    let (mut base, mut draft) = (saved(), secrets());
    assert!(!draft.follow(&mut base, DbConnection { comment: "theirs".into(), ..record() }));
    assert!(draft.password_typed && draft.key_password_typed && draft.password_lost.is_none());
    let (mut base, mut draft) = (saved(), edited([Edit::Comment("mine".into()), Edit::Password(true)]));
    assert!(draft.follow(&mut base, DbConnection { host: "other.example.internal".into(), ..record() }));
    assert!(draft.password_typed && draft.host == "db.example.internal");
}

#[test]
fn a_password_typed_before_any_host_was_named_stays() {
    for (tunnel, brings) in [("", false), ("ssh-1", false), ("ssh-1", true)] {
        let edits = [Edit::SshConfig(tunnel.into()), Edit::Password(true), Edit::KeyPassword(true)];
        let draft = with(with(Draft::new("ws"), edits), [url("db.example.internal", brings)]);
        assert!(draft.password_typed && draft.key_password_typed, "{tunnel} {brings}");
        assert_eq!((draft.password_lost, draft.key_password_lost), (None, None), "{tunnel} {brings}");
    }
}

#[test]
fn a_typed_password_follows_only_to_the_server_it_was_asked_for() {
    let then = DbConnection {
        engine: DbEngine::Postgres,
        host: "db.example.internal".into(),
        port: 5432,
        user: "app".into(),
        auth: DbAuth::UserPassword,
        ssl_mode: DbSslMode::VerifyFull,
        ssl_ca_path: "/made-up/ca.pem".into(),
        ..DbConnection::default()
    };
    let same = |change: fn(&mut DbConnection)| {
        let mut now = then.clone();
        change(&mut now);
        super::still_the_server(&then, &now)
    };
    assert!(same(|_| {}));
    assert!(same(|c| c.name = "renamed".into()));
    assert!(!same(|c| c.engine = DbEngine::MySql));
    assert!(!same(|c| c.host = "other.example.internal".into()));
    assert!(!same(|c| c.port = 5433));
    assert!(!same(|c| c.user = "admin".into()));
    assert!(!same(|c| c.ssh_config_id = "tunnel".into()));
    assert!(!same(|c| c.ssl_mode = DbSslMode::Require));
    assert!(!same(|c| c.ssl_ca_path = "/made-up/other.pem".into()));
}
