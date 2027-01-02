//! The screen an agent may open and fill with a database connection (database-agent.mdx §5.4,
//! agent-ui.mdx UIA-16). The values are judged by the rules of a save; nothing is saved or dialled
//! here. How a screen is declared is at the head of `fugue-uiactions`.
//!
//! Accepted: from the refusals an agent may learn whether a connection it sees has a tunnel or SSL
//! off.

use std::sync::Arc;

use fugue_database::{
    default_ssl_mode, ssh_scope_fits, validate_client_pair, validate_comment, validate_database, validate_host, validate_name,
    validate_path, validate_user, Connection, Database, ScopeKind, SslMode, MAX_COMMENT_CHARS, MAX_HOST_BYTES, MAX_IDENT_BYTES,
    MAX_NAME_CHARS, MAX_PATH_BYTES, MAX_SCOPE_ID_BYTES,
};
use fugue_platform::errcode::{Code, Error};
use fugue_uiactions::{
    normalized, Answer, At, Draft, Field, Found, Invalid, Kind, Load, Role, Saved, Screen, Target, TargetError, UiModule, Value,
};

use crate::services::ssh::{Listing, SshConfigs};

/// The values of `engine` and `ssl_mode` as a stored connection writes them.
const ENGINE: &[&str] = &["postgres", "mysql"];
const SSL_MODE: &[&str] = &["disable", "require", "verify-ca", "verify-full"];
/// The only spellings an agent's draft may leave unencrypted. A save takes every loopback address
/// as this machine; this is on the strict side of it.
const THIS_MACHINE: [&str; 3] = ["127.0.0.1", "::1", "localhost"];

/// One rule of a save over one text.
type Rule = fn(&str) -> Result<(), Error>;

struct DatabaseScreens {
    database: Arc<Database>,
    ssh: Arc<SshConfigs>,
}

pub(crate) fn ui_module(database: &Arc<Database>, ssh: &Arc<SshConfigs>) -> Arc<dyn UiModule> {
    Arc::new(DatabaseScreens { database: Arc::clone(database), ssh: Arc::clone(ssh) })
}

impl UiModule for DatabaseScreens {
    fn id(&self) -> &'static str {
        "database"
    }

    fn screens(&self) -> Vec<Screen> {
        // These decide where the stored password is sent, and as whom.
        let endpoint = |name, label, kind| Field::new(name, label, kind).role(Role::Endpoint);
        let file = |name, label| Field::new(name, label, Kind::Path).role(Role::TrustAnchor).max_bytes(MAX_PATH_BYTES);
        let port = Kind::Int { min: 1, max: i64::from(u16::MAX) };
        let connection = Screen::new("database.connection", "Database connection")
            .target("id", MAX_SCOPE_ID_BYTES)
            .field(Field::new("name", "Name", Kind::Text).max_bytes(4 * MAX_NAME_CHARS))
            .field(endpoint("engine", "Engine", Kind::Enum(ENGINE)))
            .field(endpoint("host", "Host", Kind::HostName).max_bytes(MAX_HOST_BYTES))
            .field(endpoint("port", "Port", port))
            .field(endpoint("database", "Database", Kind::Text).max_bytes(MAX_IDENT_BYTES))
            .field(endpoint("user", "User", Kind::Text).max_bytes(MAX_IDENT_BYTES))
            .field(endpoint("ssh_config", "SSH configuration", Kind::Ref))
            .field(endpoint("ssl_mode", "SSL mode", Kind::Enum(SSL_MODE)))
            .field(file("ca_path", "CA certificate"))
            .field(file("cert_path", "Client certificate"))
            .field(file("key_path", "Client key"))
            .field(Field::new("comment", "Comment", Kind::Text).max_bytes(4 * MAX_COMMENT_CHARS))
            .user_only("env_label")
            .user_only("color")
            .user_only("password")
            .user_only("key_password")
            // Turning a warning off and what an agent may read are the user's alone (UIA-16).
            .user_only("warn_before_prod_writes")
            .user_only("sensitive_columns")
            .needs_vault();
        vec![connection]
    }

    fn resolve<'a>(&'a self, at: At<'a>, target: &'a Target) -> Answer<'a, Result<Found, TargetError>> {
        Box::pin(async move {
            let id = target.get("id").ok_or(TargetError::NotVisible)?;
            let found = self.database.get(id, at.workspace).await.map_err(|error| match error.code() {
                Code::DatabaseNotFound => TargetError::NotVisible,
                _ => TargetError::Failed(error),
            })?;
            let mut saved = saved(&found);
            let tunnel = &found.settings.ssh_config_id;
            if !tunnel.is_empty() {
                // By name, as a draft names one. One that does not read is still a tunnel.
                let read = self.ssh.get(tunnel.clone(), at.workspace.to_owned()).await;
                let name = read.map_or_else(|_| tunnel.clone(), |config| config.name);
                saved.insert("ssh_config".to_owned(), Value::Text(name));
            }
            // Only what is stored is read to show it.
            Ok(Found { target: Target::default().with("id", &found.id), saved, load: Load::Auto })
        })
    }

    fn check<'a>(&'a self, at: At<'a>, draft: &'a Draft, saved: &'a Saved) -> Answer<'a, Result<(), Invalid>> {
        Box::pin(async move {
            check_values(draft, saved)?;
            match draft.get("ssh_config").and_then(Value::as_text) {
                Some(name) => self.check_tunnel(at.workspace, name, saved).await,
                None => Ok(()),
            }
        })
    }
}

impl DatabaseScreens {
    /// A tunnel is named by one SSH configuration the workspace sees, of a scope the connection may
    /// use. A new form is judged as one of the workspace: the user picks its scope, and the save
    /// judges that.
    async fn check_tunnel(&self, workspace: &str, name: &str, saved: &Saved) -> Result<(), Invalid> {
        let Listing::Full(configs) = self.ssh.list(workspace.to_owned()).await.map_err(Invalid::Failed)? else {
            return Err(Invalid::Failed(Error::new(Code::FailedPrecondition, "vault is locked")));
        };
        let scope = |global: bool| if global { ScopeKind::Global } else { ScopeKind::Workspace };
        let connection = scope(saved.get("scope").and_then(Value::as_text) == Some(ScopeKind::Global.as_str()));
        let name = normalized(name);
        let mut named = configs.iter().filter(|config| normalized(&config.name) == name);
        match (named.next(), named.next()) {
            (Some(config), None) if ssh_scope_fits(connection, scope(config.scope.kind.as_str() == ScopeKind::Global.as_str())) => Ok(()),
            _ => Err(Invalid::Field("ssh_config")),
        }
    }
}

/// The fields that need nothing but the draft and what is saved.
fn check_values(draft: &Draft, saved: &Saved) -> Result<(), Invalid> {
    let text = |name: &str| draft.get(name).and_then(Value::as_text);
    // What the form would hold: the draft over what is saved.
    let held = |name: &str| text(name).or_else(|| saved.get(name).and_then(Value::as_text)).unwrap_or_default();
    let rules: [(&'static str, Rule); 8] = [
        ("name", validate_name),
        ("host", validate_host),
        ("database", validate_database),
        ("user", validate_user),
        ("ca_path", |path| validate_path("ssl ca path", path)),
        ("cert_path", |path| validate_path("ssl certificate path", path)),
        ("key_path", |path| validate_path("ssl key path", path)),
        ("comment", validate_comment),
    ];
    for (name, rule) in rules {
        if text(name).is_some_and(|value| rule(value).is_err()) {
            return Err(Invalid::Field(name));
        }
    }
    // The mode a save would take: the one the form holds, else its default for the host.
    let off = match held("ssl_mode") {
        "" => default_ssl_mode(held("host")) == SslMode::Disable,
        mode => mode == "disable",
    };
    // With SSL off a save keeps no file, so a path sent then would be lost without a word.
    if let Some(name) = ["ca_path", "cert_path", "key_path"].into_iter().find(|name| off && draft.contains_key(*name)) {
        return Err(Invalid::Field(name));
    }
    let (cert, key) = (held("cert_path"), held("key_path"));
    let pair_sent = draft.contains_key("cert_path") || draft.contains_key("key_path");
    if pair_sent && validate_client_pair(cert, key).is_err() {
        return Err(Invalid::Field(if cert.is_empty() { "cert_path" } else { "key_path" }));
    }
    // Only a draft that says where the connection goes, or how, is judged: a saved choice of the
    // user stays theirs. With no host anywhere the place is taken to be another machine, and with
    // a tunnel it is never this one.
    let placed = ["host", "ssh_config", "ssl_mode"].iter().any(|name| draft.contains_key(*name));
    let here = held("ssh_config").is_empty() && THIS_MACHINE.contains(&held("host"));
    match placed && !here && off {
        true => Err(Invalid::Field("ssl_mode")),
        false => Ok(()),
    }
}

/// The saved connection as the fields of the screen, and its scope for the check of a tunnel. No
/// secret, and nothing that says whether one is stored.
fn saved(connection: &Connection) -> Saved {
    let stored = |value: serde_json::Result<serde_json::Value>| value.ok().and_then(|value| value.as_str().map(str::to_owned));
    let text = |value: &str| Value::Text(value.to_owned());
    let settings = &connection.settings;
    let fields = [
        ("name", text(&settings.name)),
        ("engine", text(&stored(serde_json::to_value(connection.engine)).unwrap_or_default())),
        ("host", text(&settings.host)),
        ("port", Value::Int(i64::from(connection.port))),
        ("database", text(&settings.database)),
        ("user", text(&settings.user)),
        ("ssl_mode", text(&stored(serde_json::to_value(connection.ssl_mode)).unwrap_or_default())),
        ("ca_path", text(&settings.ssl_ca_path)),
        ("cert_path", text(&settings.ssl_cert_path)),
        ("key_path", text(&settings.ssl_key_path)),
        ("comment", text(&settings.comment)),
        ("scope", text(connection.scope.kind.as_str())),
    ];
    fields.into_iter().map(|(name, value)| (name.to_owned(), value)).collect()
}
