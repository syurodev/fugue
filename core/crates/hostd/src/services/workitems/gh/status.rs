//! What `gh auth status --json=hosts` says of the accounts, and which logins can be an argument.
//!
//! Callers: `accounts` and `kept`.

use std::collections::HashMap;

use serde::Deserialize;

use super::Failed;

/// The most other accounts one command is tried with.
const TRIED: usize = 4;
const MAX_LOGIN_BYTES: usize = 39;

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
pub(super) fn judge(stdout: &[u8], host: Option<&str>) -> Option<Result<bool, Failed>> {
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
pub(super) fn others(stdout: &[u8], host: &str) -> (Vec<String>, bool) {
    let Ok(auth) = serde_json::from_slice::<Auth>(stdout) else { return (Vec::new(), false) };
    let of_host = auth.hosts.into_iter().filter(|(name, _)| name.eq_ignore_ascii_case(host));
    let accounts: Vec<Account> = of_host.flat_map(|(_, accounts)| accounts).collect();
    let unchecked = accounts.iter().any(|account| !account.active && account.state != "success" && !account.refused());
    let usable = |account: &Account| plain_login(&account.login) && !account.active && account.state == "success";
    (accounts.into_iter().filter(usable).map(|account| account.login).take(TRIED).collect(), unchecked)
}
