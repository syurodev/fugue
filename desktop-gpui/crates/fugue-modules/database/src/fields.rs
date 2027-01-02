//! The settings of the form by name, and the changes it takes.

use fugue_store::{DbAuth, DbConnection, DbEngine, DbParsedUrl, DbSaveMode, DbScope, DbSslMode};

use crate::secret_state::{Lost, SecretKind};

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
    /// The secret fields were emptied under the user: by a lock, or the slot going away.
    Gone(Lost),
    /// Secrets that were sent and are not kept.
    NotKept {
        password: bool,
        key_password: bool,
        why: Lost,
    },
    /// The host refused the name of a save, with these words.
    NameRefused(&'static str),
    /// The user read what was said of a lost secret and wants it gone.
    Dismiss(SecretKind),
    /// A save left, or answered.
    Saving(bool),
    /// A pasted URL was sent to be read, by this ticket, or its answer came.
    UrlReading(Option<u64>),
    /// The new connection was saved under this id, and its record is not here yet.
    Stored(String),
    /// A newer saved record under a form with changes; see `Draft::follow`.
    Record {
        record: Box<DbConnection>,
        untouched: bool,
    },
}

impl Edit {
    /// The setting a person's change is of, as an agent names it.
    pub(crate) fn field(&self) -> Option<Field> {
        Some(match self {
            Self::Name(_) => Field::Name,
            Self::Engine(_) => Field::Engine,
            Self::Host(_) => Field::Host,
            Self::Port(_) => Field::Port,
            Self::User(_) => Field::User,
            Self::Database(_) => Field::Database,
            Self::SshConfig(_) => Field::SshConfig,
            Self::SslMode(_) => Field::SslMode,
            Self::CaPath(_) => Field::CaPath,
            Self::CertPath(_) => Field::CertPath,
            Self::KeyPath(_) => Field::KeyPath,
            Self::Comment(_) => Field::Comment,
            _ => return None,
        })
    }

    /// What the app tells the form, as opposed to what a person (or an agent) fills in: these also apply while a
    /// save or a copy is on its way.
    pub(crate) fn is_of_the_app(&self) -> bool {
        let secrets = matches!(self, Self::Gone(_) | Self::NotKept { .. });
        let sent = matches!(self, Self::Saving(_) | Self::UrlReading(_));
        secrets || sent || matches!(self, Self::NameRefused(_) | Self::Record { .. } | Self::Stored(_))
    }
}
