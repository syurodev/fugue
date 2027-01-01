//! What a draft sends and how it differs from the saved record.

use fugue_store::{DbAuth, DbConnection, DbSecrets, DbSslMode, SecretText};

use crate::draft::Draft;
use crate::engines::engine;
use crate::words::normal_label;

/// A port from 1 to 65535, written in digits only.
pub fn port_of(text: &str) -> Option<u32> {
    let text = text.trim();
    let digits = !text.is_empty() && text.len() <= 5 && text.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| text.parse().ok()).flatten().filter(|port| (1..=65_535).contains(port))
}

/// A comment as it is sent: a pasted Windows line end is a plain one, which the host takes.
pub fn comment_of(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// The patterns of the sensitive-column text, one a line.
pub fn lines_of(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_owned).collect()
}

impl Draft {
    /// The connection the draft describes, or nothing while its port is not one. It carries no secret, and the
    /// store names the workspace.
    pub fn connection(&self) -> Option<DbConnection> {
        let row = engine(self.engine);
        let (ca, cert, key) = self.kept_paths();
        let certs = |path: &str| if row.client_cert { path.to_owned() } else { String::new() };
        Some(DbConnection {
            id: self.id.clone(),
            name: self.name.trim().to_owned(),
            engine: self.engine,
            host: self.host.trim().to_owned(),
            port: port_of(&self.port)?,
            database: self.database.trim().to_owned(),
            // The host wants a user also without a sign-in.
            user: self.user.trim().to_owned(),
            auth: self.sign_in,
            save_mode: self.save_mode,
            ssh_config_id: self.ssh_config_id.clone(),
            ssl_mode: if row.ssl { self.ssl_mode } else { DbSslMode::Disable },
            ssl_ca_path: ca.to_owned(),
            ssl_cert_path: certs(cert),
            ssl_key_path: certs(key),
            env_label: normal_label(&self.env_label),
            color: self.color.clone(),
            comment: comment_of(&self.comment),
            schema_filter: self.schema_filter.iter().map(|e| e.trim().to_owned()).filter(|e| !e.is_empty()).collect(),
            sensitive_columns: lines_of(&self.sensitive),
            warn_before_prod_writes: self.warn,
            scope: self.scope,
            ..Default::default()
        })
    }

    /// The secrets a save or a test carries, from what the fields hold now: only those the settings use. The
    /// password of a pasted URL is named only while none is typed.
    pub fn secrets(&self, password: SecretText, key_password: SecretText) -> DbSecrets {
        let signs_in = self.sign_in == DbAuth::UserPassword;
        let password = Some(password).filter(|typed| signs_in && !typed.is_empty());
        let has_key = self.takes_key_password();
        let pending = self.held.as_ref().filter(|_| signs_in && password.is_none());
        DbSecrets {
            key_password: Some(key_password).filter(|typed| has_key && !typed.is_empty()),
            pending_id: pending.map(|held| held.id.clone()).unwrap_or_default(),
            password,
        }
    }

    /// Whether leaving would lose something: a typed secret, a held one, or a setting that differs from `base`
    /// (the saved record, or the new form as it opened).
    pub fn is_dirty(&self, base: &Self) -> bool {
        let secrets = self.password_typed || self.key_password_typed || self.held.is_some();
        secrets || self.clear_password || self.clear_key_password || self.settings() != base.settings()
    }

    /// Whether the form of this draft can go with nothing lost: nothing changed since `base`, no secret or URL
    /// typed, read or being read, and no save on its way. `url` is what the URL field holds.
    pub(crate) fn is_untouched(&self, base: &Self, url: &str) -> bool {
        !self.saving && self.url_read.is_none() && !self.holds_unread_url(url) && !self.is_dirty(base)
    }

    pub(crate) fn settings(&self) -> impl PartialEq + '_ {
        let server = (&self.name, &self.color, self.engine, &self.host, &self.port, self.sign_in, &self.user, self.save_mode);
        let rest = (&self.database, &self.comment, &self.env_label, self.warn, self.scope, &self.ssh_config_id, self.ssl_mode);
        (server, rest, (&self.ca_path, &self.cert_path, &self.key_path), &self.schema_filter, &self.sensitive)
    }
}
