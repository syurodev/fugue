//! The environment `fugue serve` gets, ported from `hostEnvironment` in `desktop/src/main/hostLog.ts`: an
//! allowlist, so a secret in the app's environment never reaches the host. The data directory is set explicitly.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::Path;

const ALLOWED: [&str; 7] = ["HOME", "PATH", "XDG_RUNTIME_DIR", "XDG_CONFIG_HOME", "TMPDIR", "LANG", "SYNX_FUGUE_LOG_LEVEL"];
const ENV_DATA_DIR: &str = "SYNX_FUGUE_DATA_DIR";

/// The allowlisted variables of `env`, `PATH` replaced by `path` when given, and the data directory.
pub fn host_environment(env: &dyn Fn(&str) -> Option<OsString>, path: Option<OsString>, data_dir: &Path) -> BTreeMap<String, OsString> {
    let mut out = BTreeMap::new();
    for key in ALLOWED {
        if let Some(value) = env(key) {
            out.insert(key.to_owned(), value);
        }
    }
    if let Some(path) = path {
        out.insert("PATH".to_owned(), path);
    }
    out.insert(ENV_DATA_DIR.to_owned(), data_dir.as_os_str().to_owned());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake(key: &str) -> Option<OsString> {
        Some(OsString::from(format!("v-{key}")))
    }

    #[test]
    fn only_the_allowlist_and_the_data_dir_pass() {
        let out = host_environment(&fake, None, Path::new("/tmp/x"));
        let keys: Vec<&str> = out.keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            vec!["HOME", "LANG", "PATH", "SYNX_FUGUE_DATA_DIR", "SYNX_FUGUE_LOG_LEVEL", "TMPDIR", "XDG_CONFIG_HOME", "XDG_RUNTIME_DIR"]
        );
        assert_eq!(out["SYNX_FUGUE_DATA_DIR"], OsString::from("/tmp/x"));
    }

    #[test]
    fn a_secret_never_passes() {
        let env = |k: &str| if k == "ANTHROPIC_API_KEY" || k == "GH_TOKEN" { Some(OsString::from("s")) } else { None };
        assert!(host_environment(&env, None, Path::new("/d")).keys().all(|k| k != "ANTHROPIC_API_KEY" && k != "GH_TOKEN"));
    }

    #[test]
    fn the_resolved_path_wins_and_the_data_dir_is_ours() {
        let out = host_environment(&fake, Some("/a:/b".into()), Path::new("/data"));
        assert_eq!(out["PATH"], OsString::from("/a:/b"));
        assert_eq!(out["SYNX_FUGUE_DATA_DIR"], OsString::from("/data"));
    }
}
