//! The screen an agent may open and fill with an SSH configuration (ssh.mdx §9.1). The values are
//! judged by the rules of a save (`model`); nothing is saved here. How a screen is declared is at
//! the head of `fugue-uiactions`.

use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use fugue_uiactions::{
    normalized, Answer, At, Draft, Field, Found, Invalid, Kind, Load, Role, Saved, Screen, Target, TargetError, UiModule, Value,
};

use super::model::{
    validate_host, validate_key_path, validate_name, validate_user, Config, ScopeKind, MAX_HOST_BYTES, MAX_KEY_PATH_BYTES, MAX_NAME_CHARS,
    MAX_SCOPE_ID_BYTES, MAX_USER_BYTES, PORTS,
};
use super::{Listing, SshConfigs};

/// The values of `auth` and `save_mode` as a stored configuration writes them. An agent may not
/// ask for a secret to be kept for good.
const AUTH: &[&str] = &["KEY_FILE", "AGENT", "PASSWORD"];
const SAVE_MODE: &[&str] = &["NEVER", "UNTIL_RESTART"];
/// The one scope an agent may choose.
const SCOPE: &[&str] = &["Workspace"];

/// One rule of a save over one text.
type Rule = fn(&str) -> Result<(), Error>;

struct SshScreens(Arc<SshConfigs>);

pub(crate) fn ui_module(configs: &Arc<SshConfigs>) -> Arc<dyn UiModule> {
    Arc::new(SshScreens(Arc::clone(configs)))
}

impl UiModule for SshScreens {
    fn id(&self) -> &'static str {
        "ssh"
    }

    fn screens(&self) -> Vec<Screen> {
        // These decide where the stored passphrase or password is sent, and as whom.
        let endpoint = |name, label, kind| Field::new(name, label, kind).role(Role::Endpoint);
        let port = Kind::Int { min: i64::from(*PORTS.start()), max: i64::from(*PORTS.end()) };
        let config = Screen::new("ssh.config", "SSH configuration")
            .target("id", MAX_SCOPE_ID_BYTES)
            .field(Field::new("name", "Name", Kind::Text).max_bytes(4 * MAX_NAME_CHARS))
            .field(endpoint("host", "Host", Kind::HostName).max_bytes(MAX_HOST_BYTES))
            .field(endpoint("port", "Port", port))
            .field(endpoint("user", "User", Kind::Text).max_bytes(MAX_USER_BYTES))
            .field(endpoint("auth", "Authentication", Kind::Enum(AUTH)))
            .field(endpoint("key_path", "Key file", Kind::Path).max_bytes(MAX_KEY_PATH_BYTES))
            .field(Field::new("save_mode", "Keep the secret", Kind::Enum(SAVE_MODE)))
            .field(endpoint("proxy_jump", "Jump through", Kind::Ref).max_bytes(4 * MAX_NAME_CHARS))
            .field(Field::new("scope", "Scope", Kind::Enum(SCOPE)))
            .user_only("passphrase")
            .user_only("password")
            .needs_vault();
        vec![config]
    }

    fn resolve<'a>(&'a self, at: At<'a>, target: &'a Target) -> Answer<'a, Result<Found, TargetError>> {
        Box::pin(async move {
            let id = target.get("id").ok_or(TargetError::NotVisible)?;
            let config = self.0.get(id.to_owned(), at.workspace.to_owned()).await.map_err(|error| match error.code() {
                Code::SSHNotFound => TargetError::NotVisible,
                _ => TargetError::Failed(error),
            })?;
            // Only what is stored is read to show it.
            Ok(Found { target: Target::default().with("id", &config.id), saved: saved(&config), load: Load::Auto })
        })
    }

    fn check<'a>(&'a self, at: At<'a>, draft: &'a Draft, saved: &'a Saved) -> Answer<'a, Result<(), Invalid>> {
        Box::pin(async move {
            check_values(draft, saved)?;
            match draft.get("proxy_jump").and_then(Value::as_text) {
                Some(name) => self.check_jump(at.workspace, name).await,
                None => Ok(()),
            }
        })
    }
}

impl SshScreens {
    /// A jump is named by one configuration the workspace sees, which has no jump of its own
    /// (SSH-06). A save checks the rest.
    async fn check_jump(&self, workspace: &str, name: &str) -> Result<(), Invalid> {
        let Listing::Full(configs) = self.0.list(workspace.to_owned()).await.map_err(Invalid::Failed)? else {
            return Err(Invalid::Failed(Error::new(Code::FailedPrecondition, "vault is locked")));
        };
        let name = normalized(name);
        let mut named = configs.iter().filter(|config| normalized(&config.name) == name);
        match (named.next(), named.next()) {
            (Some(jump), None) if jump.proxy_jump_id.is_empty() => Ok(()),
            _ => Err(Invalid::Field("proxy_jump")),
        }
    }
}

/// The fields that need no stored configuration but the one shown.
fn check_values(draft: &Draft, saved: &Saved) -> Result<(), Invalid> {
    let text = |name: &str| draft.get(name).and_then(Value::as_text);
    let rules: [(&'static str, Rule); 4] =
        [("name", validate_name), ("host", validate_host), ("user", validate_user), ("key_path", validate_key_path)];
    for (name, rule) in rules {
        if text(name).is_some_and(|value| rule(value).is_err()) {
            return Err(Invalid::Field(name));
        }
    }
    // A key path belongs to key file authentication; a new form without either stays open.
    let auth = text("auth").or_else(|| saved.get("auth").and_then(Value::as_text));
    match draft.contains_key("key_path") && auth.is_some_and(|auth| auth != "KEY_FILE") {
        true => Err(Invalid::Field("key_path")),
        false => Ok(()),
    }
}

/// The saved configuration as the fields of the screen.
fn saved(config: &Config) -> Saved {
    let stored = |value: serde_json::Result<serde_json::Value>| value.ok().and_then(|value| value.as_str().map(str::to_owned));
    let text = |value: &str| Value::Text(value.to_owned());
    let scope = match config.scope.kind {
        ScopeKind::Global => "Global",
        ScopeKind::Workspace => "Workspace",
    };
    let fields = [
        ("name", text(&config.name)),
        ("host", text(&config.host)),
        ("port", Value::Int(i64::from(config.port))),
        ("user", text(&config.user)),
        ("auth", text(&stored(serde_json::to_value(config.auth)).unwrap_or_default())),
        ("key_path", text(&config.key_path)),
        ("save_mode", text(&stored(serde_json::to_value(config.save_mode)).unwrap_or_default())),
        ("scope", text(scope)),
    ];
    fields.into_iter().map(|(name, value)| (name.to_owned(), value)).collect()
}
