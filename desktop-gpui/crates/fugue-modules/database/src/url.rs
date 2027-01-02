//! What a pasted URL does to a draft, and the URL the field shows afterwards, which has no password in it.

use fugue_store::{DbAuth, DbEngine, DbParsedUrl, DbSslMode};

use crate::draft::{default_ssl, rank, Draft, Held};
use crate::engines::engine;

impl Draft {
    /// What the host read in a URL. A URL with no password keeps the handle of an earlier one, unless it names
    /// another server or user, or a weaker mode.
    pub(crate) fn read_url(&mut self, parsed: DbParsedUrl) {
        let held = self.held.take();
        let server = (self.route(), self.engine);
        if parsed.engine != DbEngine::Unknown {
            self.switch_engine(parsed.engine);
        }
        let row = engine(self.engine);
        self.port = if parsed.port > 0 { parsed.port } else { row.default_port }.to_string();
        (self.host, self.database, self.user) = (parsed.host, parsed.database, parsed.user);
        self.sign_in = DbAuth::UserPassword;
        let tunnel = !self.ssh_config_id.is_empty();
        if parsed.ssl_mode != DbSslMode::Default && row.ssl {
            (self.ssl_mode, self.ssl_chosen, self.agent_ssl) = (parsed.ssl_mode, true, false);
        } else if !self.ssl_chosen {
            self.ssl_mode = default_ssl(&self.host, tunnel);
        }
        self.keep_floor();
        for (field, read) in [(&mut self.ca_path, parsed.ssl_ca_path), (&mut self.cert_path, parsed.ssl_cert_path)] {
            if !read.is_empty() {
                *field = read;
            }
        }
        if !parsed.ssl_key_path.is_empty() {
            self.key_path = parsed.ssl_key_path;
        }
        // What was said of an earlier password is over: this URL brings its own.
        if parsed.password_present {
            self.password_lost = None;
        }
        // The host never gives a URL's password to a connection through a tunnel.
        if parsed.password_present && tunnel {
            self.held_lost = true;
        } else if parsed.password_present {
            let floor = match parsed.ssl_mode {
                DbSslMode::Default => default_ssl(&self.host, tunnel),
                mode => mode,
            };
            self.held = Some(Held { id: parsed.pending_id, floor, user: self.user.clone() });
            (self.held_lost, self.password_typed) = (false, false);
        } else if let Some(held) = held {
            if server == (self.route(), self.engine) && held.is_of(&self.user) {
                self.held = Some(held);
            } else {
                self.held_lost = true;
            }
        }
        // The host refuses a held password for a weaker mode than its floor.
        if self.held.as_ref().is_some_and(|held| rank(self.ssl_mode) < rank(held.floor)) {
            (self.held, self.held_lost) = (None, true);
        }
        self.url = self.plain_url();
    }

    /// Whether the URL's input holds text that was not read: it may have a password in it.
    pub(crate) fn holds_unread_url(&self, input: &str) -> bool {
        !input.is_empty() && input != self.url
    }

    /// The draft as a URL with no password in it.
    fn plain_url(&self) -> String {
        let row = engine(self.engine);
        let user = if self.user.is_empty() { String::new() } else { format!("{}@", escaped(&self.user)) };
        let host = if self.host.contains(':') && !self.host.starts_with('[') { format!("[{}]", self.host) } else { self.host.clone() };
        let database = if self.database.is_empty() { String::new() } else { format!("/{}", escaped(&self.database)) };
        let mode = match self.ssl_mode {
            DbSslMode::Disable => "disable",
            DbSslMode::VerifyCa => "verify-ca",
            DbSslMode::VerifyFull => "verify-full",
            _ => "require",
        };
        let query = row.url_ssl_param.map(|param| format!("?{param}={mode}")).unwrap_or_default();
        format!("{}://{user}{host}:{}{database}{query}", row.url_scheme, self.port.trim())
    }
}

/// Percent-encodes what would end a part of a URL.
pub(crate) fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}
