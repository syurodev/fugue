//! Public key, ssh-agent and password authentication (SSH-02). The key file is read for each
//! attempt and wiped once parsed. Agent forwarding is never asked for (SSH-07).

use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use russh::client::{AuthResult, Handle, Handler};
use russh::keys::agent::client::AgentClient;
use russh::keys::agent::AgentIdentity;
use russh::keys::{HashAlg, PrivateKey, PrivateKeyWithHashAlg};
use tokio::net::UnixStream;
use zeroize::Zeroizing;

use super::report::{Failure, Hop, Report, Step, WARNING_KEY_FILE_MODE, WARNING_SHA1_USER_KEY};
use super::{file, keys, Credential, Env, DIAL_TIMEOUT};

/// The most keys of an agent that are offered.
const MAX_IDENTITIES: usize = 64;

/// What the handshake authenticates with.
pub(super) enum Method {
    Key(Arc<PrivateKey>),
    Agent(Box<AgentClient<UnixStream>>),
    Password(Zeroizing<String>),
}

fn refused(hop: Hop, error: Error) -> Failure {
    let mut failure = Failure::new(Step::Auth, hop, error.code(), error.message());
    failure.error = error;
    failure
}

/// Builds the method before anything is dialled. A failure is one of the `AUTH` step.
pub(super) async fn prepare(env: &Env, credential: Credential, hop: Hop, report: &Report) -> Result<Method, Failure> {
    let failed = |code, message: &str| Failure::new(Step::Auth, hop, code, message);
    match credential {
        Credential::KeyFile { path, passphrase } => {
            let home = env.home.clone();
            let loaded = tokio::task::spawn_blocking(move || {
                let (data, wide) = file::read_key(&path, &home)?;
                Ok::<_, Error>((keys::parse(&data, passphrase.as_ref().map(|p| p.reveal().as_slice())), wide))
            });
            let (key, wide) = loaded
                .await
                .map_err(|_| failed(Code::SSHKeyFileInvalid, "the key file cannot be read"))?
                .map_err(|error| refused(hop, error))?;
            if wide {
                report.warn(WARNING_KEY_FILE_MODE);
            }
            Ok(Method::Key(Arc::new(key.map_err(|error| refused(hop, error))?)))
        }
        Credential::Agent => {
            if env.agent_socket.as_os_str().is_empty() {
                return Err(failed(Code::SSHAuthFailed, "no ssh-agent is available"));
            }
            let connect = AgentClient::connect_uds(&env.agent_socket);
            match tokio::time::timeout(DIAL_TIMEOUT, connect).await {
                Ok(Ok(agent)) => Ok(Method::Agent(Box::new(agent))),
                Ok(Err(_)) => Err(Failure::plain(Step::Auth, hop, Code::SSHAuthFailed, false)),
                Err(_) => Err(Failure::plain(Step::Auth, hop, Code::SSHAuthFailed, true)),
            }
        }
        Credential::Password(password) => {
            let password = password.filter(|p| !p.is_empty());
            let password = password.ok_or_else(|| failed(Code::SSHPasswordRequired, "a password is required"))?;
            // The library takes a string; the copy it makes of this one is not wiped.
            let text = std::str::from_utf8(password.reveal()).map_err(|_| failed(Code::SSHAuthFailed, "the step failed"))?;
            Ok(Method::Password(Zeroizing::new(text.to_owned())))
        }
    }
}

/// The hash an RSA key signs with. Without the server's word that it takes SHA-2 it is `ssh-rsa`
/// (SHA-1), as on the Go host.
async fn rsa_hash<H: Handler>(handle: &Handle<H>, rsa: bool) -> Result<Option<HashAlg>, russh::Error> {
    if !rsa {
        return Ok(None);
    }
    Ok(handle.best_supported_rsa_hash().await?.flatten())
}

/// Whether the server accepted the key. One it accepted with an `ssh-rsa` (SHA-1) signature is
/// warned about; a key it only refused is not.
fn accepted(result: &AuthResult, rsa: bool, hash: Option<HashAlg>, report: &Report) -> bool {
    let used = matches!(result, AuthResult::Success | AuthResult::Failure { partial_success: true, .. });
    if used && rsa && hash.is_none() {
        report.warn(WARNING_SHA1_USER_KEY);
    }
    result.success()
}

/// Whether the server accepted the user.
pub(super) async fn authenticate<H: Handler>(
    handle: &mut Handle<H>,
    user: &str,
    method: &mut Method,
    report: &Report,
) -> Result<bool, russh::Error> {
    match method {
        Method::Password(password) => Ok(handle.authenticate_password(user, password.as_str()).await?.success()),
        Method::Key(key) => {
            let rsa = key.algorithm().is_rsa();
            let hash = rsa_hash(handle, rsa).await?;
            let key = PrivateKeyWithHashAlg::new(Arc::clone(key), hash);
            let result = handle.authenticate_publickey(user, key).await?;
            Ok(accepted(&result, rsa, hash, report))
        }
        Method::Agent(agent) => with_agent(handle, user, agent, report).await,
    }
}

/// Offers the keys of the agent one by one. The agent signs; no key leaves it.
async fn with_agent<H: Handler>(
    handle: &mut Handle<H>,
    user: &str,
    agent: &mut AgentClient<UnixStream>,
    report: &Report,
) -> Result<bool, russh::Error> {
    let identities = agent.request_identities().await.map_err(russh::Error::Keys)?;
    for identity in identities.into_iter().take(MAX_IDENTITIES) {
        let rsa = match &identity {
            AgentIdentity::PublicKey { key, .. } => key.algorithm().is_rsa(),
            AgentIdentity::Certificate { certificate, .. } => certificate.algorithm().is_rsa(),
        };
        let hash = rsa_hash(handle, rsa).await?;
        let result = match identity {
            AgentIdentity::PublicKey { key, .. } => handle.authenticate_publickey_with(user, key, hash, agent).await,
            AgentIdentity::Certificate { certificate, .. } => handle.authenticate_certificate_with(user, certificate, hash, agent).await,
        };
        // A key the agent does not sign with ends the attempt, as on the Go host.
        if accepted(&result.map_err(|_| russh::Error::NotAuthenticated)?, rsa, hash, report) {
            return Ok(true);
        }
    }
    Ok(false)
}
