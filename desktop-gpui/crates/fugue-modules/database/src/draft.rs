//! The form of a connection as data. One function changes it, [`Draft::apply`], and it applies the rules that
//! tie the settings to each other, so that whoever fills the form (the views, later an agent) gets the same
//! result. Settings are named by [`Field`].
//!
//! What to keep:
//! - No secret is in a draft: a password stays in its input field. The draft only knows that one was typed.
//! - The saved record is kept apart, as a second `Draft`, to tell what has changed.
//! - Nothing here saves, tests or reads anything.

use std::net::IpAddr;

use fugue_store::{DbAuth, DbConnection, DbEngine, DbSaveMode, DbScope, DbSslMode};

use crate::engines::engine;
use crate::fields::Edit;
use crate::secret_state::{Lost, SecretKind};

/// The password of a pasted URL, which the host holds for the server it came with.
#[derive(Clone, PartialEq, Eq)]
pub struct Held {
    pub id: String,
    /// The host refuses it for a weaker SSL mode than this.
    pub(crate) floor: DbSslMode,
    /// Whose password it is. The host does not check this, so another URL's user must not get it.
    pub(crate) user: String,
}

impl Held {
    /// Whether the password is for this user, as the name is sent: without the spaces around it.
    pub(crate) fn is_of(&self, user: &str) -> bool {
        self.user.trim() == user.trim()
    }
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
    /// The URL that is being read. An answer is taken only while its ticket stands here.
    pub url_read: Option<u64>,
    /// An edit made the held password useless, so the form asks to type it.
    pub held_lost: bool,
    /// A typed secret that is gone though nobody removed it: said at its field until typed again or dismissed.
    pub password_lost: Option<Lost>,
    pub key_password_lost: Option<Lost>,
    /// Why the host refused the name, until it is changed. It stops no save: the host decides again.
    pub name_refused: Option<&'static str>,
    /// A save is on its way: nothing changes until it answers, or the change would be lost under "Saved".
    pub saving: bool,
    /// The SSL mode was chosen, so a change of host or tunnel no longer moves it.
    pub(crate) ssl_chosen: bool,
    /// The chosen mode is an agent's: it does not follow the connection to another machine unencrypted. Holds the
    /// saved mode, or a new form's, that the agent's went over.
    pub(crate) agent_ssl: Option<DbSslMode>,
    /// The form raised that mode, and the fill has not been told yet.
    pub(crate) ssl_raised: bool,
}

/// `localhost` or a loopback address, as the host reads it: the only hosts where an open connection stays on the
/// machine.
pub fn is_loopback(host: &str) -> bool {
    let host = host.trim();
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|address| match address {
            IpAddr::V4(v4) => v4.is_loopback(),
            IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(v6.is_loopback(), |v4| v4.is_loopback()),
        })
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
            url_read: None,
            held_lost: false,
            password_lost: None,
            key_password_lost: None,
            name_refused: None,
            saving: false,
            ssl_chosen: true,
            agent_ssl: None,
            ssl_raised: false,
        }
    }

    pub fn saved(&self) -> bool {
        !self.id.is_empty()
    }

    /// No way back while a save or a copy is on its way: it may still happen, so nothing could be discarded.
    pub fn may_leave(&self) -> bool {
        !self.saving
    }

    /// The one way to change the form.
    pub fn apply(&mut self, edit: Edit) {
        if self.saving && !edit.is_of_the_app() {
            return;
        }
        let before = self.route();
        let held_before = self.held.clone();
        let (mut moved_server, mut chose_ssl) = (false, false);
        match edit {
            Edit::Name(text) => (self.name, self.name_refused) = (text, None),
            Edit::NameRefused(why) => self.name_refused = Some(why),
            Edit::Color(color) => self.color = color,
            Edit::Engine(id) => self.switch_engine(id),
            Edit::Host(text) => (self.host, moved_server) = (text, true),
            Edit::Port(text) => self.port = text,
            Edit::SignIn(auth) => {
                self.sign_in = auth;
                if auth == DbAuth::NoAuth {
                    (self.password_typed, self.clear_password, self.held) = (false, false, None);
                    (self.held_lost, self.password_lost, self.key_password_lost) = (false, None, None);
                }
            }
            Edit::User(text) => self.user = text,
            Edit::Password(typed) => {
                self.password_typed = typed;
                self.clear_password &= !typed;
                self.held_lost &= !typed;
                self.password_lost = self.password_lost.filter(|_| !typed);
            }
            Edit::ClearPassword(clear) => {
                self.clear_password = clear;
                self.password_typed &= !clear;
                self.password_lost = self.password_lost.filter(|_| !clear);
            }
            Edit::SaveMode(mode) => self.save_mode = mode,
            Edit::Database(text) => self.database = text,
            Edit::Comment(text) => self.comment = text,
            Edit::EnvLabel(text) => self.env_label = text,
            Edit::Warn(warn) => self.warn = warn,
            // A saved connection keeps its scope.
            // The host checks a name within its scope, so a refusal is over with another one.
            Edit::Scope(scope) if !self.saved() => {
                (self.name_refused, self.scope) = (self.name_refused.filter(|_| scope == self.scope), scope);
            }
            Edit::Scope(_) => {}
            Edit::SshConfig(id) => (self.ssh_config_id, moved_server) = (id, true),
            Edit::SslMode(mode) => (self.ssl_mode, self.ssl_chosen, self.agent_ssl, chose_ssl) = (mode, true, None, true),
            Edit::CaPath(path) => self.ca_path = path,
            Edit::CertPath(path) => self.cert_path = path,
            Edit::KeyPath(path) => self.key_path = path,
            Edit::KeyPassword(typed) => {
                self.key_password_typed = typed;
                self.clear_key_password &= !typed;
                self.key_password_lost = self.key_password_lost.filter(|_| !typed);
            }
            Edit::ClearKeyPassword(clear) => {
                self.clear_key_password = clear;
                self.key_password_typed &= !clear;
                self.key_password_lost = self.key_password_lost.filter(|_| !clear);
            }
            Edit::Schemas(filter) => self.schema_filter = filter,
            Edit::Sensitive(text) => self.sensitive = text,
            Edit::Url(parsed) => return self.moved_by(|draft| draft.read_url(*parsed)),
            Edit::Gone(why) => self.secrets_gone(why),
            Edit::NotKept { password, key_password, why } => {
                if password {
                    (self.password_lost, self.held, self.held_lost) = (Some(why), None, false);
                }
                if key_password {
                    self.key_password_lost = Some(why);
                }
            }
            Edit::Dismiss(SecretKind::Password) => (self.password_lost, self.held_lost) = (None, false),
            Edit::Dismiss(SecretKind::KeyPassword) => self.key_password_lost = None,
            Edit::Saving(saving) => self.saving = saving,
            Edit::UrlReading(ticket) => self.url_read = ticket,
            Edit::Stored(id) => self.id = id,
            Edit::Record { record, untouched } => return self.moved_by(|draft| draft.take_record(&record, untouched)),
        }
        if moved_server && !self.ssl_chosen {
            self.ssl_mode = default_ssl(&self.host, !self.ssh_config_id.is_empty());
        }
        self.keep_floor();
        // The host holds the URL's password for one server and does not check the user: another host, port, CA file,
        // tunnel or user, or a weaker mode, loses it.
        let elsewhere = before != self.route();
        let weaker = |held: &Held| chose_ssl && rank(self.ssl_mode) < rank(held.floor);
        if held_before.is_some_and(|held| elsewhere || !held.is_of(&self.user) || weaker(&held)) {
            self.lose_held();
        }
    }

    /// SSL off that an agent set holds only where a connection starts without it. Elsewhere the mode is the stronger
    /// of that place's default and the one the agent's went over; a saved connection keeps it, a new one follows.
    pub(crate) fn keep_floor(&mut self) {
        let off = self.ssl_mode == DbSslMode::Disable && engine(self.engine).ssl;
        let default = default_ssl(&self.host, !self.ssh_config_id.is_empty());
        let Some(base) = self.agent_ssl.filter(|_| off && default != DbSslMode::Disable) else { return };
        let mode = if rank(base) > rank(default) { base } else { default };
        (self.ssl_mode, self.ssl_chosen, self.agent_ssl, self.ssl_raised) = (mode, self.saved(), None, true);
    }

    /// The secret fields were emptied by something other than the user: what was in them is said to be gone.
    fn secrets_gone(&mut self, why: Lost) {
        if self.password_typed || self.held.is_some() {
            (self.password_lost, self.held_lost) = (Some(why), false);
        }
        if self.key_password_typed {
            self.key_password_lost = Some(why);
        }
        (self.password_typed, self.key_password_typed, self.held) = (false, false, None);
        self.url.clear();
        // A late answer would bring the password of the URL back.
        self.url_read = None;
    }

    /// A newer saved record under a form with changes. A form whose settings are untouched (only a secret was
    /// typed) takes the new ones; otherwise the user's stay, and only what the host says of the secrets moves.
    fn take_record(&mut self, record: &DbConnection, untouched: bool) {
        if untouched {
            let was = std::mem::replace(self, Self::of(record));
            (self.password_typed, self.key_password_typed) = (was.password_typed, was.key_password_typed);
            (self.clear_password, self.clear_key_password) = (was.clear_password, was.clear_key_password);
            (self.password_lost, self.key_password_lost) = (was.password_lost, was.key_password_lost);
            self.name_refused = was.name_refused.filter(|_| was.name == self.name);
        } else {
            (self.has_password, self.has_key_password) = (record.has_password, record.has_key_password);
            self.agent_ssl = self.agent_ssl.map(|_| Self::of(record).ssl_mode);
        }
        // A secret the record does not have is not there to be removed.
        self.clear_password &= self.has_password;
        self.clear_key_password &= self.has_key_password;
    }

    /// Whether a newer record is simply loaded: nothing here would be lost by it, or it says what the form says.
    pub(crate) fn takes_whole(&self, saved: &Draft, record: &DbConnection) -> bool {
        !self.is_dirty(saved) || !self.is_dirty(&Self::of(record))
    }

    /// Takes a newer saved record for a form with changes, and moves `saved` (what they are compared with) to it.
    /// True when that record differs in a setting the form also holds, so saving would replace it.
    pub(crate) fn follow(&mut self, saved: &mut Draft, record: DbConnection) -> bool {
        let next = Self::of(&record);
        let untouched = self.settings() == saved.settings();
        let changed = !untouched && next.settings() != saved.settings() && next.settings() != self.settings();
        self.apply(Edit::Record { record: Box::new(record), untouched });
        *saved = next;
        changed
    }

    /// `follow` for a form whose settings stay whatever the record says.
    pub(crate) fn follow_keeping(&mut self, saved: &mut Draft, record: DbConnection) -> bool {
        let next = Self::of(&record);
        let changed = next.settings() != saved.settings() && next.settings() != self.settings();
        self.apply(Edit::Record { record: Box::new(record), untouched: false });
        *saved = next;
        changed
    }

    /// What decides which server a held password reaches.
    pub(crate) fn route(&self) -> (String, String, String, String) {
        let text = |t: &str| t.trim().to_owned();
        (text(&self.host), text(&self.port), self.ssh_config_id.clone(), self.ca_path.clone())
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
        self.url.clear();
        // The password of a URL was for the other type, and the field says that it is gone.
        self.lose_held();
    }
}

#[cfg(test)]
#[path = "draft_tests.rs"]
mod tests;
