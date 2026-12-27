//! A configuration turned into a connection (`connect.go`): its row opened, its secret taken from
//! where its save mode keeps it, its jump first. The forwards other modules use start here.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use fugue_secretstore::Owner;
use futures::FutureExt;

use super::client::{Client, Credential, Env, Failure, Hop, Report, Server};
use super::held::Purpose;
use super::model::{invalid, validate_host, validate_port, Auth, Config, SaveMode};
use super::store::{self, Body};
use super::tunnel::{Connect, Forward};
use super::SshConfigs;

/// The secrets of `NEVER` configurations that one client was given, each with what it was given
/// for, so that its one reconnect does not ask again. They are wiped with their last owner.
pub(super) type Kept = Arc<Mutex<HashMap<String, (Purpose, Secret<Vec<u8>>)>>>;

/// Why there is no client.
pub(super) enum Attempt {
    /// A step of the connection failed: `Test` gives it as a result.
    Step(Failure),
    /// The configuration or its secret could not be read.
    Other(Error),
}

impl From<Error> for Attempt {
    fn from(error: Error) -> Self {
        Self::Other(error)
    }
}

impl From<Failure> for Attempt {
    fn from(failure: Failure) -> Self {
        Self::Step(failure)
    }
}

impl Attempt {
    fn into_error(self) -> Error {
        match self {
            Self::Step(failure) => failure.error,
            Self::Other(error) => error,
        }
    }
}

impl SshConfigs {
    /// Any configuration by id, whatever its scope: the caller has checked what it may use.
    pub(super) async fn load_any(&self, id: String) -> Result<(Config, Body), Error> {
        self.unlocked()?;
        let vault = self.vault.clone();
        self.store.call(move |conn| store::load(conn, &id)?.open(&vault)).await
    }

    /// The passphrase or password of a configuration, from where its save mode keeps it. One held
    /// in memory serves only what it was given for.
    async fn secret(&self, config: &Config, body: &Body, kept: &Kept) -> Result<Option<Secret<Vec<u8>>>, Error> {
        let kept = || kept.lock().unwrap_or_else(PoisonError::into_inner);
        let purpose = Purpose::of(config);
        Ok(match config.save_mode {
            SaveMode::Forever if body.secret_ref.is_empty() => None,
            SaveMode::Forever => {
                let value = self.secrets.open(Owner::Ssh, &body.secret_ref).await;
                // Only the code: the cause is another part's text.
                Some(value.map_err(|e| Error::new(e.code(), "read ssh secret failed"))?)
            }
            SaveMode::UntilRestart => self.held.kept_secret(&config.id, &purpose),
            SaveMode::Never => match self.held.take(&config.id, &purpose) {
                Some(value) => {
                    kept().insert(config.id.clone(), (purpose, value.clone()));
                    Some(value)
                }
                None => kept().get(&config.id).filter(|(given, _)| *given == purpose).map(|(_, value)| value.clone()),
            },
        })
    }

    async fn server(&self, config: Config, body: Body, kept: &Kept) -> Result<Server, Error> {
        let secret = self.secret(&config, &body, kept).await?;
        let port = u16::try_from(config.port).map_err(|_| invalid("port must be between 1 and 65535"))?;
        let credential = match config.auth {
            Auth::KeyFile => Credential::KeyFile { path: config.key_path, passphrase: secret },
            Auth::Agent => Credential::Agent,
            Auth::Password => Credential::Password(secret),
        };
        Ok(Server { host: config.host, port, user: config.user, credential, trusted: config.trusted_host_keys })
    }

    fn env(&self) -> Env {
        Env { home: self.home.clone(), agent_socket: self.agent_socket.clone() }
    }

    /// A client for configuration `id`: through its jump when it has one, one level (SSH-06).
    /// `through` hears the jump's id before anything is dialled.
    pub(super) async fn attempt(
        &self,
        id: String,
        kept: &Kept,
        through: impl FnOnce(&str) + Send,
        report: &Arc<Report>,
    ) -> Result<Client, Attempt> {
        let env = self.env();
        let (config, body) = self.load_any(id).await?;
        if config.proxy_jump_id.is_empty() {
            let server = self.server(config, body, kept).await?;
            return Ok(Client::connect(&env, server, None, Hop::Target, report).await?);
        }
        through(&config.proxy_jump_id);
        let (jump, jump_body) = self.load_any(config.proxy_jump_id.clone()).await?;
        if !jump.proxy_jump_id.is_empty() {
            return Err(invalid("the jump configuration has its own jump; only one level is allowed").into());
        }
        let jump = self.server(jump, jump_body, kept).await?;
        let jump = Client::connect(&env, jump, None, Hop::Jump, report).await?;
        let server = self.server(config, body, kept).await?;
        Ok(Client::connect(&env, server, Some(jump), Hop::Target, report).await?)
    }

    /// What the tunnel of configuration `id` calls for each new client.
    fn connector(service: Weak<Self>, id: String, through: super::tunnel::Through) -> Connect {
        let kept = Kept::default();
        Box::new(move || {
            let (service, id, through, kept) = (service.clone(), id.clone(), Arc::clone(&through), Arc::clone(&kept));
            async move {
                let service = service.upgrade().ok_or_else(|| Error::new(Code::Unavailable, "the ssh service is closed"))?;
                let report = Arc::new(Report::new(None, Arc::clone(&service.logger)));
                let noted = |jump: &str| *through.lock().unwrap_or_else(PoisonError::into_inner) = vec![jump.to_owned()];
                service.attempt(id, &kept, noted, &report).await.map_err(Attempt::into_error)
            }
            .boxed()
        })
    }

    /// Opens a port on 127.0.0.1 that forwards to `host`:`port` through the client of
    /// configuration `id`, shared with its other forwards. It is for code of the host: it asks no
    /// principal. The workspace decides which configurations the caller may use.
    #[cfg_attr(not(test), expect(dead_code, reason = "Database (FUG-672) is its first user"))]
    pub(crate) async fn forward(self: &Arc<Self>, id: &str, workspace_id: &str, host: &str, port: u32) -> Result<Forward, Error> {
        let forwarded = async {
            validate_host(host)?;
            validate_port(port)?;
            let port = u16::try_from(port).map_err(|_| invalid("port must be between 1 and 65535"))?;
            self.unlocked()?;
            self.load(id.to_owned(), workspace_id.to_owned()).await?;
            let service = Arc::downgrade(self);
            let connect = |through| Self::connector(service.clone(), id.to_owned(), through);
            self.tunnels.forward(id, host, port, connect, &self.logger).await
        };
        forwarded.await.map_err(|e: Error| Error::wrap(e.code(), "forward ssh port", e))
    }
}
