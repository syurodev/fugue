//! The settings of the form by name, and the changes it takes.

use fugue_store::{DbAuth, DbEngine, DbParsedUrl, DbSaveMode, DbScope, DbSslMode};

/// The tabs of the form.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    General,
    Security,
    Schemas,
    Advanced,
}

/// A setting of the form. Some are only ever named: the agent UI layer (FUG-514) fills the form by these names.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    Name,
    Color,
    Engine,
    Url,
    Host,
    Port,
    SignIn,
    User,
    Password,
    SaveMode,
    Database,
    Comment,
    EnvLabel,
    Warn,
    Scope,
    SshConfig,
    SslMode,
    CaPath,
    CertPath,
    KeyPath,
    KeyPassword,
    Schemas,
    Sensitive,
}

impl Field {
    /// The name of the setting, as database-agent.mdx §5.4 writes those an agent may fill.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Color => "color",
            Self::Engine => "engine",
            Self::Url => "url",
            Self::Host => "host",
            Self::Port => "port",
            Self::SignIn => "sign_in",
            Self::User => "user",
            Self::Password => "password",
            Self::SaveMode => "save_mode",
            Self::Database => "database",
            Self::Comment => "comment",
            Self::EnvLabel => "env_label",
            Self::Warn => "warn_before_prod_writes",
            Self::Scope => "scope",
            Self::SshConfig => "ssh_config",
            Self::SslMode => "ssl_mode",
            Self::CaPath => "ca_path",
            Self::CertPath => "cert_path",
            Self::KeyPath => "key_path",
            Self::KeyPassword => "key_password",
            Self::Schemas => "schema_filter",
            Self::Sensitive => "sensitive_columns",
        }
    }

    pub const fn tab(self) -> Tab {
        match self {
            Self::SshConfig | Self::SslMode | Self::CaPath | Self::CertPath | Self::KeyPath | Self::KeyPassword => Tab::Security,
            Self::Schemas => Tab::Schemas,
            Self::Sensitive => Tab::Advanced,
            _ => Tab::General,
        }
    }
}

/// One change of the form.
#[derive(Clone)]
pub enum Edit {
    Name(String),
    Color(String),
    Engine(DbEngine),
    Host(String),
    Port(String),
    SignIn(DbAuth),
    User(String),
    /// Whether the password field holds text.
    Password(bool),
    ClearPassword(bool),
    SaveMode(DbSaveMode),
    Database(String),
    Comment(String),
    EnvLabel(String),
    Warn(bool),
    Scope(DbScope),
    SshConfig(String),
    SslMode(DbSslMode),
    CaPath(String),
    CertPath(String),
    KeyPath(String),
    KeyPassword(bool),
    ClearKeyPassword(bool),
    Schemas(Vec<String>),
    Sensitive(String),
    /// What the host read in a pasted URL.
    Url(Box<DbParsedUrl>),
    /// The host no longer holds the password of the pasted URL.
    UrlPasswordLost,
}
