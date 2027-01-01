//! The form of a connection as data. One function changes it, [`Draft::apply`], and it applies the rules that
//! tie the settings to each other, so that whoever fills the form (the views, later an agent) gets the same
//! result. Settings are named by [`Field`].
//!
//! What to keep:
//! - No secret is in a draft: a password stays in its input field. The draft only knows that one was typed.
//! - The saved record is kept apart, as a second `Draft`, to tell what has changed.
//! - Nothing here saves, tests or reads anything.

use fugue_store::{DbAuth, DbConnection, DbEngine, DbSaveMode, DbScope, DbSslMode};

use crate::engines::engine;
use crate::fields::Edit;

/// The password of a pasted URL, which the host holds for the server it came with.
#[derive(Clone, PartialEq, Eq)]
pub struct Held {
    pub id: String,
    /// The host refuses it for a weaker SSL mode than this.
    pub(crate) floor: DbSslMode,
}

#[derive(Clone)]
pub struct Draft {
    /// Empty for a connection that is not saved.
    pub id: String,
    pub name: String,
    pub color: String,
    pub engine: DbEngine,
    pub host: String,
    /// Text, so that a half-typed port stays as typed.
    pub port: String,
    pub sign_in: DbAuth,
    pub user: String,
    pub save_mode: DbSaveMode,
    pub database: String,
    pub comment: String,
    /// Empty until one is chosen: there is no default.
    pub env_label: String,
    pub warn: bool,
    pub scope: DbScope,
    pub ssh_config_id: String,
    pub ssl_mode: DbSslMode,
    pub ca_path: String,
    pub cert_path: String,
    pub key_path: String,
    pub schema_filter: Vec<String>,
    /// One `schema.table.column` a line.
    pub sensitive: String,
    pub has_password: bool,
    pub has_key_password: bool,
    pub password_typed: bool,
    pub key_password_typed: bool,
    pub clear_password: bool,
    pub clear_key_password: bool,
    /// The read URL, without its password; empty when none was read.
    pub url: String,
    pub held: Option<Held>,
    /// An edit made the held password useless, so the form asks to type it.
    pub held_lost: bool,
    /// The SSL mode was chosen, so a change of host or tunnel no longer moves it.
    pub(crate) ssl_chosen: bool,
}

/// True for localhost, 127.0.0.0/8 and ::1: the only hosts where an open connection stays on the machine.
pub fn is_loopback(host: &str) -> bool {
    let host = host.trim().trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    let v4 = || host.starts_with("127.") && host.parse::<std::net::Ipv4Addr>().is_ok();
    host == "localhost" || host == "::1" || v4()
}

/// The mode a connection starts with. A tunnel ends at the real host, so it never counts as this machine.
pub(crate) fn default_ssl(host: &str, tunnel: bool) -> DbSslMode {
    if tunnel || !is_loopback(host) {
        DbSslMode::Require
    } else {
        DbSslMode::Disable
    }
}

pub(crate) fn rank(mode: DbSslMode) -> u8 {
    match mode {
        DbSslMode::Disable => 0,
        DbSslMode::VerifyCa => 2,
        DbSslMode::VerifyFull => 3,
        DbSslMode::Require | DbSslMode::Default | DbSslMode::Unknown => 1,
    }
}

impl Draft {
    /// A new connection, in the workspace the slot shows when there is one.
    pub fn new(workspace_id: &str) -> Self {
        let connection = DbConnection {
            port: engine(DbEngine::Postgres).default_port,
            scope: if workspace_id.is_empty() { DbScope::Global } else { DbScope::Workspace },
            ..DbConnection::draft()
        };
        Self { ssl_mode: default_ssl("", false), ssl_chosen: false, ..Self::of(&connection) }
    }

    /// A saved connection. Its secret fields are empty: it only says whether the host holds one.
    pub fn of(c: &DbConnection) -> Self {
        let ssl_mode = match c.ssl_mode {
            DbSslMode::Default => default_ssl(&c.host, !c.ssh_config_id.is_empty()),
            mode => mode,
        };
        Self {
            id: c.id.clone(),
            name: c.name.clone(),
            color: c.color.clone(),
            engine: c.engine,
            host: c.host.clone(),
            port: c.port.to_string(),
            sign_in: c.auth,
            user: c.user.clone(),
            save_mode: c.save_mode,
            database: c.database.clone(),
            comment: c.comment.clone(),
            env_label: c.env_label.clone(),
            warn: c.warn_before_prod_writes,
            scope: c.scope,
            ssh_config_id: c.ssh_config_id.clone(),
            ssl_mode,
            ca_path: c.ssl_ca_path.clone(),
            cert_path: c.ssl_cert_path.clone(),
            key_path: c.ssl_key_path.clone(),
            schema_filter: c.schema_filter.clone(),
            sensitive: c.sensitive_columns.join("\n"),
            has_password: c.has_password,
            has_key_password: c.has_key_password,
            password_typed: false,
            key_password_typed: false,
            clear_password: false,
            clear_key_password: false,
            url: String::new(),
            held: None,
            held_lost: false,
            ssl_chosen: true,
        }
    }

    pub fn saved(&self) -> bool {
        !self.id.is_empty()
    }

    /// The one way to change the form.
    pub fn apply(&mut self, edit: Edit) {
        let before = self.route();
        let held_before = self.held.clone();
        let (mut moved_server, mut chose_ssl) = (false, false);
        match edit {
            Edit::Name(text) => self.name = text,
            Edit::Color(color) => self.color = color,
            Edit::Engine(id) => self.switch_engine(id),
            Edit::Host(text) => (self.host, moved_server) = (text, true),
            Edit::Port(text) => self.port = text,
            Edit::SignIn(auth) => {
                self.sign_in = auth;
                if auth == DbAuth::NoAuth {
                    (self.password_typed, self.clear_password, self.held) = (false, false, None);
                }
            }
            Edit::User(text) => self.user = text,
            Edit::Password(typed) => {
                self.password_typed = typed;
                self.clear_password &= !typed;
                self.held_lost &= !typed;
            }
            Edit::ClearPassword(clear) => {
                self.clear_password = clear;
                self.password_typed &= !clear;
            }
            Edit::SaveMode(mode) => self.save_mode = mode,
            Edit::Database(text) => self.database = text,
            Edit::Comment(text) => self.comment = text,
            Edit::EnvLabel(text) => self.env_label = text,
            Edit::Warn(warn) => self.warn = warn,
            // A saved connection keeps its scope.
            Edit::Scope(scope) if !self.saved() => self.scope = scope,
            Edit::Scope(_) => {}
            Edit::SshConfig(id) => (self.ssh_config_id, moved_server) = (id, true),
            Edit::SslMode(mode) => (self.ssl_mode, self.ssl_chosen, chose_ssl) = (mode, true, true),
            Edit::CaPath(path) => self.ca_path = path,
            Edit::CertPath(path) => self.cert_path = path,
            Edit::KeyPath(path) => self.key_path = path,
            Edit::KeyPassword(typed) => {
                self.key_password_typed = typed;
                self.clear_key_password &= !typed;
            }
            Edit::ClearKeyPassword(clear) => {
                self.clear_key_password = clear;
                self.key_password_typed &= !clear;
            }
            Edit::Schemas(filter) => self.schema_filter = filter,
            Edit::Sensitive(text) => self.sensitive = text,
            Edit::Url(parsed) => return self.read_url(*parsed),
            Edit::UrlPasswordLost => self.lose_held(),
        }
        if moved_server && !self.ssl_chosen {
            self.ssl_mode = default_ssl(&self.host, !self.ssh_config_id.is_empty());
        }
        // The host holds the URL's password for one server: another host, port, CA file or tunnel, or a weaker
        // mode, loses it.
        let elsewhere = before != self.route();
        if held_before.is_some_and(|held| elsewhere || (chose_ssl && rank(self.ssl_mode) < rank(held.floor))) {
            self.lose_held();
        }
    }

    /// What decides which server a held password reaches.
    pub(crate) fn route(&self) -> (String, String, String, String) {
        let text = |t: &str| t.trim().to_owned();
        (text(&self.host), text(&self.port), self.ssh_config_id.clone(), self.ca_path.clone())
    }

    /// Whether the host still uses the secrets it stored for `saved`. Its rule: they follow only to the same
    /// engine, server, user, sign-in, tunnel and certificate files, with SSL that checks no less.
    pub(crate) fn keeps_stored(&self, saved: &Draft) -> bool {
        let at = |d: &Draft| (d.engine, d.route(), d.user.trim().to_owned(), d.sign_in, d.cert_path.clone(), d.key_path.clone());
        at(self) == at(saved) && rank(self.ssl_mode) >= rank(saved.ssl_mode)
    }

    fn lose_held(&mut self) {
        if self.held.take().is_some() {
            self.held_lost = true;
        }
    }

    /// Another engine keeps what still applies: a port that was the default moves to the new one, and the
    /// password of a URL for the other engine is dropped.
    pub(crate) fn switch_engine(&mut self, id: DbEngine) {
        if id == self.engine {
            return;
        }
        let (from, to) = (engine(self.engine), engine(id));
        if self.port.trim() == from.default_port.to_string() {
            self.port = to.default_port.to_string();
        }
        self.engine = id;
        if !to.ssl {
            (self.ssl_mode, self.ca_path) = (DbSslMode::Disable, String::new());
        }
        if !to.client_cert {
            (self.cert_path, self.key_path, self.key_password_typed, self.clear_key_password) = Default::default();
        }
        (self.url, self.held, self.held_lost) = (String::new(), None, false);
    }
}

#[cfg(test)]
#[path = "draft_tests.rs"]
mod tests;
