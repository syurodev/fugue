//! The environment of a spawned process: built from an allowlist, never inherited.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};

/// The host variables a vendor process may see. `TERM` is always `dumb`.
pub fn default_allowlist() -> &'static [&'static str] {
    &["PATH", "HOME", "USER", "LOGNAME", "LANG"]
}

/// An environment. Its `Debug` shows the names only: values may be secrets.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Env(BTreeMap<OsString, OsString>);

impl std::fmt::Debug for Env {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

impl Env {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets one variable. A name that is empty or holds `=` or NUL cannot be passed to a process
    /// and is ignored.
    pub fn set(&mut self, name: impl Into<OsString>, value: impl Into<OsString>) {
        let name = name.into();
        let bytes = name.as_encoded_bytes();
        if !bytes.is_empty() && !bytes.contains(&b'=') && !bytes.contains(&0) {
            self.0.insert(name, value.into());
        }
    }

    pub fn get(&self, name: &str) -> Option<&OsStr> {
        self.0.get(OsStr::new(name)).map(OsString::as_os_str)
    }

    /// The variables in name order.
    pub fn iter(&self) -> impl Iterator<Item = (&OsStr, &OsStr)> {
        self.0.iter().map(|(name, value)| (name.as_os_str(), value.as_os_str()))
    }
}

impl<K: Into<OsString>, V: Into<OsString>> FromIterator<(K, V)> for Env {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(entries: I) -> Self {
        let mut env = Self::new();
        for (name, value) in entries {
            env.set(name, value);
        }
        env
    }
}

/// The clean environment of a vendor process (vendor-runtime §8): the allowlisted part of `base`,
/// `TERM=dumb`, then the non-empty vendor home overrides, then the profile extras. Pure.
pub fn filter_env<'a>(
    base: impl IntoIterator<Item = (OsString, OsString)>,
    allowlist: &[&str],
    vendor_home: impl IntoIterator<Item = (&'a str, &'a str)>,
    extras: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Env {
    let mut env = Env::new();
    for (name, value) in base {
        if name.to_str().is_some_and(|name| name != "TERM" && allowlist.contains(&name)) {
            env.set(name, value);
        }
    }
    env.set("TERM", "dumb");
    for (name, value) in vendor_home {
        if !value.is_empty() {
            env.set(name, value);
        }
    }
    for (name, value) in extras {
        env.set(name, value);
    }
    env
}
