//! The accounts of `gh`: whether the active one is signed in, and another of the same host for what
//! the active one cannot see (FUG-713).
//!
//! `gh` has no flag for the account of one command, so the token of another account is read with
//! `gh auth token --user` and set in the environment of that one `gh`. It is in no argument list,
//! log, error or store, and the active account stays as it is. Nothing of this is done while the
//! vault is locked, or when the host's own environment names a token, which `gh` then uses.
//!
//! Who answered is remembered, in memory and on disk (`kept`), so that it is asked at once after
//! a restart or an unlock too. That an account saw nothing is remembered in memory only.
//!
//! The `gh` with the token also has `GH_HOST` set to the host of that account: `gh` reads the host
//! of a directory from its git remotes and would send `GH_TOKEN` to a `*.ghe.com` one too.
//!
//! The branch rule asks for the requests of `@me`, so it asks as the active account first, and as
//! another only for a repository that one cannot see. Not covered: both see the repository and the
//! other account opened the request.
//!
//! Callers: `gh`, `gh::session`, `sign_in` and `session_pulls`.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, SystemTime};

use fugue_platform::clock::Clock;
use fugue_process::Env;
use fugue_vault::{Snapshot, State, Vault};
use serde::Deserialize;
use tokio::time::Instant;
use zeroize::Zeroizing;

use super::kept::{key, Answered, Held};
use super::{failure, Failed, Gh, StillWanted};
use crate::log::HostLogger;
use crate::services::transcript::Transcripts;

pub(super) const GITHUB: &str = "github.com";
/// The most other accounts one command is tried with.
const TRIED: usize = 4;
const MAX_LOGIN_BYTES: usize = 39;
/// How long no other account is tried for a repository none of them saw, longer each time.
/// Short at its longest: an account that is added or given access is not told to the host.
const WAITS: [Duration; 3] = [Duration::from_secs(30), Duration::from_secs(2 * 60), Duration::from_secs(5 * 60)];
/// The most repositories that are remembered as seen by none.
const HELD: usize = 1024;

/// Whose account is asked for: the owner of a repository that is named, else the root `gh` runs
/// in, on one host.
pub(super) type About = (String, String);

#[derive(Default)]
pub(super) struct Accounts {
    /// Without one, no other account is used.
    held: OnceLock<Held>,
    answered: Mutex<Answered>,
    /// The repositories no account saw: the unlock, when the others are tried again, and how often
    /// none did.
    unseen: Mutex<HashMap<About, (Snapshot, SystemTime, usize)>>,
    /// The variable of the host's environment that names a token for github.com, and for an
    /// enterprise host.
    own_token: (Option<&'static str>, Option<&'static str>),
    /// `gh` could not list its accounts, for its age.
    too_old: AtomicBool,
}

impl Accounts {
    pub(super) fn of_host(own_token: (Option<&'static str>, Option<&'static str>)) -> Self {
        Self { own_token, ..Self::default() }
    }

    fn answered(&self) -> MutexGuard<'_, Answered> {
        self.answered.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn unseen(&self) -> MutexGuard<'_, HashMap<About, (Snapshot, SystemTime, usize)>> {
        self.unseen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn waits(&self, of: &About, under: &Snapshot, now: SystemTime) -> bool {
        self.unseen().get(of).is_some_and(|(at, again, _)| at == under && now < *again)
    }

    fn saw_none(&self, of: &About, under: &Snapshot, now: SystemTime) {
        let mut unseen = self.unseen();
        let times = unseen.get(of).filter(|(at, ..)| at == under).map_or(0, |(.., times)| *times);
        if unseen.len() >= HELD {
            unseen.clear();
        }
        let wait = WAITS[times.min(WAITS.len() - 1)];
        if let Some(again) = now.checked_add(wait) {
            unseen.insert(of.clone(), (under.clone(), again, times + 1));
        }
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

/// Whether `login` can be an argument of `gh`: nothing else is taken from `gh` or from disk.
pub(super) fn plain_login(login: &str) -> bool {
    let plain = login.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b));
    !login.is_empty() && !login.starts_with('-') && login.len() <= MAX_LOGIN_BYTES && plain
}

/// The other accounts of `host` that are signed in, in the order `gh` gives them, and whether `gh`
/// could not check one, a slow network for one.
fn others(stdout: &[u8], host: &str) -> (Vec<String>, bool) {
    let Ok(auth) = serde_json::from_slice::<Auth>(stdout) else { return (Vec::new(), false) };
    let of_host = auth.hosts.into_iter().filter(|(name, _)| name.eq_ignore_ascii_case(host));
    let accounts: Vec<Account> = of_host.flat_map(|(_, accounts)| accounts).collect();
    let unchecked = accounts.iter().any(|account| !account.active && account.state != "success" && !account.refused());
    let usable = |account: &Account| plain_login(&account.login) && !account.active && account.state == "success";
    (accounts.into_iter().filter(usable).map(|account| account.login).take(TRIED).collect(), unchecked)
}

/// Whether `gh` sends a token of `GH_TOKEN` to `host`; another host takes `GH_ENTERPRISE_TOKEN`.
fn dotcom(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    host == GITHUB || host.ends_with(".ghe.com") || host == "github.localhost"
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
    /// Other accounts are used only while `vault` is unlocked; `clock` times the waits, and who
    /// answered is kept in the store of `transcripts`.
    pub(in super::super) fn unlocked_by(
        &self,
        vault: Vault,
        clock: Arc<dyn Clock>,
        transcripts: Arc<Transcripts>,
        logger: Arc<HostLogger>,
    ) {
        // Set once, where the runner is made.
        let _ = self.accounts.held.set(Held::new(vault, clock, transcripts, logger));
    }

    /// Every account is tried again at the next look: who is signed in may have changed.
    pub(in super::super) fn forget_unseen(&self) {
        self.accounts.unseen().clear();
    }

    /// The variable of the host's environment that names the token `gh` sends to `host`.
    fn own_token(&self, host: &str) -> Option<&'static str> {
        let (on_github, elsewhere) = self.accounts.own_token;
        if dotcom(host) {
            on_github
        } else {
            elsewhere
        }
    }

    /// What a card says when no account `gh` has can see a repository.
    pub(in super::super) fn unseen_hint(&self) -> String {
        if let Some(name) = self.own_token(GITHUB) {
            return format!(
                "The {name} of the Fugue host cannot see the repository of a pull request here. Give it access, or start \
                 Fugue without {name}."
            );
        }
        let hint = if self.accounts.too_old.load(Ordering::Relaxed) {
            "The account of GitHub CLI cannot see the repository of a pull request here, and this 'gh' is too old to look at \
             its other accounts. Update GitHub CLI."
        } else {
            "GitHub CLI cannot see the repository of a pull request here with its accounts. Run 'gh auth login' with an \
             account that can."
        };
        hint.to_owned()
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
    /// one, else as the first other account that can see the repository `of`. With `active_first`,
    /// for what differs by account, the active one is always asked before any other.
    pub(super) async fn ask(
        &self,
        (about, of, active_first): (About, About, bool),
        root: &Path,
        args: &[OsString],
        until: Instant,
        wanted: StillWanted<'_>,
    ) -> Result<Vec<u8>, Failed> {
        let held = self.accounts.held.get().filter(|_| self.own_token(&about.0).is_none());
        let under = held.map(|held| held.vault.snapshot()).filter(|under| under.state == State::Unlocked);
        let (Some(held), Some(under)) = (held, under) else {
            return self.output(self.env.clone(), root, args, until, wanted).await;
        };
        let Held { vault, clock, .. } = held;
        held.load(&under, &self.accounts.answered).await;
        let still = || wanted() && vault.snapshot() == under;
        // None saw it a moment ago: only the active one is asked, which may have been given access.
        let waits = self.accounts.waits(&of, &under, clock.now());
        let kept = self.accounts.answered().get(&key(&about)).filter(|(at, _)| *at == under).map(|(_, login)| login.clone());
        let kept = kept.filter(|_| !waits);
        // What it says, unless it cannot see the repository, or the directory's remote moved to
        // another host. One repository it cannot see does not make it forgotten for the others.
        let as_kept = || async {
            match &kept {
                Some(login) => Some(self.with_account((held, &under), &about.0, login, root, args, until, &still).await)
                    .filter(|said| !matches!(said, Err(Failed::NoRepository | Failed::NotGitHub))),
                None => None,
            }
        };
        if !active_first {
            if let Some(said) = as_kept().await {
                return said;
            }
        }
        let said = self.output(self.env.clone(), root, args, until, wanted).await;
        if said != Err(Failed::NoRepository) {
            if said.is_ok() {
                self.accounts.unseen().remove(&of);
            }
            return said;
        }
        if waits {
            return said;
        }
        if active_first {
            if let Some(said) = as_kept().await {
                return said;
            }
        }
        let list = ["auth".into(), "status".into(), format!("--hostname={}", about.0).into(), "--json=hosts".into()];
        let listed = self.run(root, &list, Some(until), &still).await?;
        let old = listed.code != 0 && String::from_utf8_lossy(&listed.stderr).contains("unknown flag");
        self.accounts.too_old.store(old, Ordering::Relaxed);
        if listed.code != 0 && !old {
            return Err(Failed::Unavailable);
        }
        let (logins, unchecked) = if old { (Vec::new(), false) } else { others(&listed.stdout, &about.0) };
        let mut failed = Failed::NoRepository;
        for login in logins.into_iter().filter(|login| Some(login) != kept.as_ref()) {
            match self.with_account((held, &under), &about.0, &login, root, args, until, &still).await {
                // It got as far as the repository, or was not asked about it.
                said @ (Ok(_) | Err(Failed::NoRequest | Failed::TooLarge)) => {
                    self.accounts.unseen().remove(&of);
                    self.accounts.answered().insert(key(&about), (under.clone(), login.clone()));
                    held.keep(&under, &about, &login).await;
                    return said;
                }
                Err(stop @ (Failed::Late | Failed::Withdrawn)) => return Err(stop),
                // The directory is not of this host, so no account of it is of use.
                Err(Failed::NotGitHub) => break,
                Err(Failed::NoRepository) => {}
                // It could not say: not the same as not seeing it.
                Err(other) => failed = other,
            }
        }
        // One that was not checked may see it: nothing is known of the repository.
        if failed == Failed::NoRepository && unchecked {
            failed = Failed::Unavailable;
        }
        if failed == Failed::NoRepository {
            self.accounts.saw_none(&of, &under, clock.now());
        }
        Err(failed)
    }

    /// One command as `login`. An account that is gone, or whose token GitHub refuses, is
    /// forgotten and sees nothing.
    #[allow(clippy::too_many_arguments)]
    async fn with_account(
        &self,
        (held, under): (&Held, &Snapshot),
        host: &str,
        login: &str,
        root: &Path,
        args: &[OsString],
        until: Instant,
        wanted: StillWanted<'_>,
    ) -> Result<Vec<u8>, Failed> {
        let gone = || async {
            let other = host.to_ascii_lowercase();
            self.accounts.answered().retain(|(at, _), (_, kept)| *at != other || kept != login);
            held.forget(under, host, login).await;
            Err(Failed::NoRepository)
        };
        let said = |stderr: &[u8], what: &str| String::from_utf8_lossy(stderr).to_lowercase().contains(what);
        let token_of = ["auth".into(), "token".into(), format!("--hostname={host}").into(), format!("--user={login}").into()];
        let ran = self.run(root, &token_of, Some(until), wanted).await?;
        let printed = Zeroizing::new(ran.stdout);
        if ran.code != 0 && said(&ran.stderr, "no oauth token") {
            return gone().await;
        }
        let token = printed.trim_ascii();
        if ran.code != 0 || token.is_empty() || !token.iter().all(u8::is_ascii_graphic) {
            return Err(Failed::Unavailable);
        }
        let mut env = self.env.clone();
        env.set("GH_HOST", host);
        env.set(variable(host), OsStr::from_bytes(token));
        let ran = self.run_in(env, root, args, Some(until), wanted).await?;
        match ran.code {
            0 => Ok(ran.stdout),
            _ if said(&ran.stderr, "http 401") => gone().await,
            _ => Err(failure(&ran.stderr)),
        }
    }

    async fn output(&self, env: Env, root: &Path, args: &[OsString], until: Instant, wanted: StillWanted<'_>) -> Result<Vec<u8>, Failed> {
        let ran = self.run_in(env, root, args, Some(until), wanted).await?;
        match ran.code {
            0 => Ok(ran.stdout),
            _ => Err(failure(&ran.stderr)),
        }
    }
}
