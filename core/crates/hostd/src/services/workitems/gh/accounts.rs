//! The accounts of `gh`: whether the active one is signed in, and another of the same host for what
//! the active one cannot see (FUG-713).
//!
//! `gh` has no flag for the account of one command, so the token of another account is read with
//! `gh auth token --user` and set in the environment of that one `gh`. It is in no argument list,
//! log, error or store, and the active account stays as it is. Nothing of this is done while the
//! vault is locked, or when the host's own environment names a token, which `gh` then uses.
//!
//! Callers: `gh`, `gh::session`, `sign_in` and `session_pulls`.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use fugue_process::Env;
use fugue_vault::{Snapshot, State, Vault};
use serde::Deserialize;
use tokio::time::Instant;
use zeroize::Zeroizing;

use super::{failure, Failed, Gh, StillWanted};

pub(super) const GITHUB: &str = "github.com";
/// The most other accounts one command is tried with.
const TRIED: usize = 4;
const MAX_LOGIN_BYTES: usize = 39;

/// Whose account is asked for: the owner of a repository that is named, else the root `gh` runs
/// in, on one host.
pub(super) type About = (String, String);

#[derive(Default)]
pub(super) struct Accounts {
    /// Without one, no other account is used.
    vault: OnceLock<Vault>,
    /// Who answered, and the unlock it was in.
    answered: Mutex<HashMap<About, (Snapshot, String)>>,
    /// The host's environment names a token for github.com, or for an enterprise host.
    own_token: (bool, bool),
}

impl Accounts {
    pub(super) fn of_host(own_token: (bool, bool)) -> Self {
        Self { own_token, ..Self::default() }
    }

    fn answered(&self) -> MutexGuard<'_, HashMap<About, (Snapshot, String)>> {
        self.answered.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Deserialize)]
struct Auth {
    hosts: HashMap<String, Vec<Account>>,
}

#[derive(Deserialize)]
struct Account {
    state: String,
    /// Read for the status it names, and never printed.
    #[serde(default)]
    error: String,
    #[serde(default)]
    active: bool,
    #[serde(default)]
    login: String,
}

impl Account {
    /// GitHub refused the credential, which is not the same as not having been asked.
    fn refused(&self) -> bool {
        self.state == "refresh_expired" || self.state == "error" && self.error.contains("HTTP 401")
    }
}

/// Whether the active account of `host`, or of any host when none is named, is signed in, as
/// `gh auth status --active --json=hosts` says: one bad account of another does not count. Signed
/// out only when every credential asked about was refused, or there is none; an account `gh`
/// could not check, offline for one, is an error. `None` for an output that is not that.
fn judge(stdout: &[u8], host: Option<&str>) -> Option<Result<bool, Failed>> {
    let auth: Auth = serde_json::from_slice(stdout).ok()?;
    let used = auth.hosts.iter().filter(|(name, _)| host.is_none_or(|host| name.eq_ignore_ascii_case(host)));
    let accounts: Vec<&Account> = used.flat_map(|(_, accounts)| accounts).collect();
    if accounts.iter().any(|account| account.state == "success") {
        Some(Ok(true))
    } else if accounts.iter().all(|account| account.refused()) {
        Some(Ok(false))
    } else {
        Some(Err(Failed::Unavailable))
    }
}

/// The other accounts of `host` that are signed in, in the order `gh` gives them. A login is an
/// argument of `gh`, so nothing that is not one is taken.
fn others(stdout: &[u8], host: &str) -> Vec<String> {
    let Ok(auth) = serde_json::from_slice::<Auth>(stdout) else { return Vec::new() };
    let of_host = auth.hosts.into_iter().filter(|(name, _)| name.eq_ignore_ascii_case(host));
    let usable = |account: &Account| {
        let login = &account.login;
        let plain = login.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b));
        let named = !login.is_empty() && !login.starts_with('-') && login.len() <= MAX_LOGIN_BYTES && plain;
        named && !account.active && account.state == "success"
    };
    of_host.flat_map(|(_, accounts)| accounts).filter(usable).map(|account| account.login).take(TRIED).collect()
}

/// Whether `gh` sends a token of `GH_TOKEN` to `host`; another host takes `GH_ENTERPRISE_TOKEN`.
fn dotcom(host: &str) -> bool {
    host.eq_ignore_ascii_case(GITHUB) || host.ends_with(".ghe.com") || host == "github.localhost"
}

/// The environment variable the token for `host` goes in.
fn variable(host: &str) -> &'static str {
    if dotcom(host) {
        "GH_TOKEN"
    } else {
        "GH_ENTERPRISE_TOKEN"
    }
}

impl Gh {
    /// Other accounts are used only while `vault` is unlocked.
    pub(in super::super) fn unlocked_by(&self, vault: Vault) {
        // Set once, where the runner is made.
        let _ = self.accounts.vault.set(vault);
    }

    fn has_own_token(&self, host: &str) -> bool {
        let (on_github, elsewhere) = self.accounts.own_token;
        if dotcom(host) {
            on_github
        } else {
            elsewhere
        }
    }

    /// What a card says when no account `gh` has can see a repository.
    pub(in super::super) fn unseen_hint(&self) -> &'static str {
        if self.has_own_token(GITHUB) {
            "The GH_TOKEN of the Fugue host cannot see the repository of a pull request here. Give it access, or start \
             Fugue without GH_TOKEN."
        } else {
            "GitHub CLI cannot see the repository of a pull request here with its accounts. Run 'gh auth login' with an \
             account that can."
        }
    }

    /// The host `gh` uses for the repository of a root.
    pub(super) fn root_host(&self) -> &str {
        self.host.as_deref().unwrap_or(GITHUB)
    }

    /// `gh auth status`: whether it says it is signed in. A `gh` too old to say it in JSON is
    /// judged by how it ends, which one bad account of any host decides.
    pub(in super::super) async fn signed_in(&self, root: &Path, wanted: StillWanted<'_>) -> Result<bool, Failed> {
        let status = ["auth".into(), "status".into()];
        let detailed = [status.as_slice(), &["--active".into(), "--json=hosts".into()]].concat();
        let ran = self.run(root, &detailed, None, wanted).await?;
        if ran.code == 0 {
            if let Some(said) = judge(&ran.stdout, self.host.as_deref()) {
                return said;
            }
        }
        Ok(self.run(root, &status, None, wanted).await?.code == 0)
    }

    /// What `gh` prints for `args`, as the account that answered `about` last, else as the active
    /// one, else as the first other account that can see the repository.
    pub(super) async fn ask(
        &self,
        about: About,
        root: &Path,
        args: &[OsString],
        until: Instant,
        wanted: StillWanted<'_>,
    ) -> Result<Vec<u8>, Failed> {
        let vault = self.accounts.vault.get().filter(|_| !self.has_own_token(&about.0));
        let under = vault.map(Vault::snapshot).filter(|under| under.state == State::Unlocked);
        let (Some(vault), Some(under)) = (vault, under) else {
            return self.output(self.env.clone(), root, args, until, wanted).await;
        };
        let still = || wanted() && vault.snapshot() == under;
        let kept = self.accounts.answered().get(&about).filter(|(at, _)| *at == under).map(|(_, login)| login.clone());
        if let Some(login) = &kept {
            match self.with_account(&about.0, login, root, args, until, &still).await {
                // `gh` got as far as the repository, or was not asked.
                said @ (Ok(_) | Err(Failed::NoRequest | Failed::TooLarge | Failed::TimedOut | Failed::Late | Failed::Withdrawn)) => {
                    return said;
                }
                Err(_) => drop(self.accounts.answered().remove(&about)),
            }
        }
        let said = self.output(self.env.clone(), root, args, until, wanted).await;
        if said != Err(Failed::NoRepository) {
            return said;
        }
        let list = ["auth".into(), "status".into(), format!("--hostname={}", about.0).into(), "--json=hosts".into()];
        let listed = self.run(root, &list, Some(until), &still).await?;
        // A `gh` too old to list them has no other to try.
        let logins = if listed.code == 0 { others(&listed.stdout, &about.0) } else { Vec::new() };
        let mut failed = Failed::NoRepository;
        for login in logins.into_iter().filter(|login| Some(login) != kept.as_ref()) {
            match self.with_account(&about.0, &login, root, args, until, &still).await {
                said @ (Ok(_) | Err(Failed::NoRequest)) => {
                    self.accounts.answered().insert(about, (under.clone(), login));
                    return said;
                }
                Err(stop @ (Failed::Late | Failed::Withdrawn)) => return Err(stop),
                Err(Failed::NoRepository) => {}
                // It could not say: not the same as not seeing it.
                Err(other) => failed = other,
            }
        }
        Err(failed)
    }

    /// One command as `login`.
    async fn with_account(
        &self,
        host: &str,
        login: &str,
        root: &Path,
        args: &[OsString],
        until: Instant,
        wanted: StillWanted<'_>,
    ) -> Result<Vec<u8>, Failed> {
        let token_of = ["auth".into(), "token".into(), format!("--hostname={host}").into(), format!("--user={login}").into()];
        let ran = self.run(root, &token_of, Some(until), wanted).await?;
        let printed = Zeroizing::new(ran.stdout);
        let token = printed.trim_ascii();
        if ran.code != 0 || token.is_empty() || !token.iter().all(u8::is_ascii_graphic) {
            return Err(Failed::Unavailable);
        }
        let mut env = self.env.clone();
        env.set(variable(host), OsStr::from_bytes(token));
        self.output(env, root, args, until, wanted).await
    }

    async fn output(&self, env: Env, root: &Path, args: &[OsString], until: Instant, wanted: StillWanted<'_>) -> Result<Vec<u8>, Failed> {
        let ran = self.run_in(env, root, args, Some(until), wanted).await?;
        match ran.code {
            0 => Ok(ran.stdout),
            _ => Err(failure(&ran.stderr)),
        }
    }
}
