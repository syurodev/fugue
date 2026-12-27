//! Startup configuration parsed from the process environment (matching Go `internal/config`).

use std::ffi::OsString;
use std::fmt;
use std::path::{Component, Path, PathBuf};

/// Environment variable names shared with Go `internal/config`.
pub const ENV_DATA_DIR: &str = "SYNX_FUGUE_DATA_DIR";
pub const ENV_LOG_LEVEL: &str = "SYNX_FUGUE_LOG_LEVEL";
pub const ENV_CRASH_POINT: &str = "SYNX_FUGUE_CRASH_POINT";
pub const ENV_RUNTIME_DIR: &str = "XDG_RUNTIME_DIR";

/// Socket file name inside the data directory (matching Go `internal/hostapi/socket.go`).
pub const SOCKET_FILE_NAME: &str = "fugue.sock";

/// Conservative `sun_path` budget matching Go's `defaultMaxPath`.
const MAX_DIRECT_SOCKET_PATH: usize = 100;

/// Supported log levels matching Go `internal/config`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    fn parse(raw: &str) -> Result<Self, ConfigError> {
        match raw.to_ascii_lowercase().as_str() {
            "debug" => Ok(Self::Debug),
            "info" => Ok(Self::Info),
            "warn" => Ok(Self::Warn),
            "error" => Ok(Self::Error),
            _ => Err(ConfigError(format!("{ENV_LOG_LEVEL} must be debug, info, warn or error"))),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

/// Configuration validation error emitted by [`Config::from_env`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(String);

impl ConfigError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConfigError {}

/// Startup configuration parsed from the process environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub data_dir: Option<PathBuf>,
    pub log_level: LogLevel,
    pub runtime_dir: Option<PathBuf>,
    pub crash_point: Option<String>,
}

pub(crate) fn parse_abs_path(var_name: &str, raw: Option<OsString>) -> Result<Option<PathBuf>, ConfigError> {
    let Some(value) = raw.filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    // Not taken as unset, which would mean another directory than the one named.
    let Ok(value) = value.into_string() else {
        return Err(ConfigError(format!("{var_name} must be valid UTF-8")));
    };
    if value.as_bytes().contains(&0) {
        return Err(ConfigError(format!("{var_name} must not contain NUL bytes")));
    }
    let path = PathBuf::from(value);
    if !path.is_absolute() {
        return Err(ConfigError(format!("{var_name} must be an absolute path")));
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(ConfigError(format!("{var_name} must not contain parent traversal")));
    }
    // Clients dial only a clean path: drop `//`, `/./` and a trailing slash.
    Ok(Some(path.components().collect()))
}

impl Config {
    /// The runtime directory, or the one under the temporary directory that stands in for it.
    pub(crate) fn runtime_dir_or_temp(&self) -> Result<PathBuf, String> {
        self.runtime_dir
            .clone()
            .or_else(|| fugue_rpc::current_euid().ok().map(|uid| std::env::temp_dir().join(format!("fugue-{uid}"))))
            .ok_or_else(|| "cannot determine the runtime directory".to_string())
    }

    /// Parses configuration using the provided environment lookup closure.
    pub fn from_env<F>(get: F) -> Result<Self, ConfigError>
    where
        F: Fn(&str) -> Option<OsString>,
    {
        // Set and empty is an error, as for the Go host and the desktop: it must not mean the
        // default directory.
        let data_dir = get(ENV_DATA_DIR);
        if data_dir.as_ref().is_some_and(|dir| dir.is_empty()) {
            return Err(ConfigError::new(format!("{ENV_DATA_DIR} must be an absolute path")));
        }
        let data_dir = parse_abs_path(ENV_DATA_DIR, data_dir)?;
        let log_level = match get(ENV_LOG_LEVEL).filter(|v| !v.is_empty()) {
            Some(raw) => LogLevel::parse(&raw.to_string_lossy())?,
            None => LogLevel::Info,
        };
        let runtime_dir = parse_abs_path(ENV_RUNTIME_DIR, get(ENV_RUNTIME_DIR))?;
        let crash_point = get(ENV_CRASH_POINT).and_then(|v| v.into_string().ok()).filter(|v| !v.is_empty());

        Ok(Self { data_dir, log_level, runtime_dir, crash_point })
    }

    /// What the workspace service keeps unread beside the data directory and
    /// `<runtime>/fugue`: the directory the socket is in, and the whole runtime directory when
    /// `runtime_dir` is the one Fugue makes for itself because `XDG_RUNTIME_DIR` is not set.
    pub fn private_dirs(&self, socket_path: &Path, runtime_dir: &Path) -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = socket_path.parent().map(Path::to_path_buf).into_iter().collect();
        if self.runtime_dir.is_none() {
            dirs.push(runtime_dir.to_path_buf());
        }
        dirs
    }

    /// Resolves the socket path inside `data_dir` or under `runtime_dir/fugue` if too long for `sun_path`.
    pub fn resolve_socket_path(&self, data_dir: &Path) -> Result<PathBuf, ConfigError> {
        let direct = data_dir.join(SOCKET_FILE_NAME);
        if direct.as_os_str().as_encoded_bytes().len() < MAX_DIRECT_SOCKET_PATH {
            return Ok(direct);
        }
        let runtime_dir = self
            .runtime_dir
            .as_deref()
            .ok_or_else(|| ConfigError::new(format!("data-directory socket path exceeds sun_path and {ENV_RUNTIME_DIR} is not set")))?;
        let hash = fnv1a_hex12(data_dir.as_os_str().as_encoded_bytes());
        Ok(runtime_dir.join("fugue").join(format!("fugue-{hash}.sock")))
    }
}

fn fnv1a_hex12(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")[..12].to_string()
}

/// Where the data is when nothing says otherwise: the directory the Go host and the desktop use.
pub(crate) fn default_data_dir() -> Result<PathBuf, String> {
    data_dir_under(|key| std::env::var_os(key), cfg!(target_os = "macos"))
}

/// Go's `os.UserConfigDir` with `Fugue` below it. On macOS that is under `HOME` whatever
/// `XDG_CONFIG_HOME` says.
fn data_dir_under(get: impl Fn(&str) -> Option<OsString>, macos: bool) -> Result<PathBuf, String> {
    let dir = |key| parse_abs_path(key, get(key)).map_err(|e| e.to_string());
    if !macos {
        if let Some(config) = dir("XDG_CONFIG_HOME")? {
            return Ok(config.join("Fugue"));
        }
    }
    let below = if macos { "Library/Application Support/Fugue" } else { ".config/Fugue" };
    match dir("HOME")? {
        Some(home) => Ok(home.join(below)),
        None => Err("cannot determine data directory; set SYNX_FUGUE_DATA_DIR".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::os::unix::ffi::OsStringExt;

    fn lookup<'a>(map: &'a HashMap<&'a str, &'a str>) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |key| map.get(key).map(OsString::from)
    }

    #[test]
    fn defaults_when_env_is_empty() {
        let env = HashMap::new();
        let cfg = Config::from_env(lookup(&env)).unwrap();
        assert_eq!(cfg.data_dir, None);
        assert_eq!(cfg.log_level, LogLevel::Info);
        assert_eq!(cfg.runtime_dir, None);
        assert_eq!(cfg.crash_point, None);
    }

    #[test]
    fn parses_all_valid_env_vars() {
        let env = HashMap::from([
            (ENV_DATA_DIR, "/var/lib/fugue"),
            (ENV_LOG_LEVEL, "DEBUG"),
            (ENV_RUNTIME_DIR, "/run/user/1000"),
            (ENV_CRASH_POINT, "vendor_turn_active"),
        ]);
        let cfg = Config::from_env(lookup(&env)).unwrap();
        assert_eq!(cfg.data_dir, Some(PathBuf::from("/var/lib/fugue")));
        assert_eq!(cfg.log_level, LogLevel::Debug);
        assert_eq!(cfg.runtime_dir, Some(PathBuf::from("/run/user/1000")));
        assert_eq!(cfg.crash_point.as_deref(), Some("vendor_turn_active"));
    }

    #[test]
    fn the_default_data_directory_is_the_one_of_the_go_host() {
        let env = HashMap::from([("HOME", "/home/u"), ("XDG_CONFIG_HOME", "/x")]);
        let at = |env: &HashMap<&str, &str>, macos| data_dir_under(lookup(env), macos);
        assert_eq!(at(&env, false).unwrap(), Path::new("/x/Fugue"));
        assert_eq!(at(&env, true).unwrap(), Path::new("/home/u/Library/Application Support/Fugue"));
        let relative = HashMap::from([("HOME", "/home/u"), ("XDG_CONFIG_HOME", "x")]);
        assert!(at(&relative, false).is_err());
        assert!(at(&relative, true).is_ok(), "macOS does not read it");
        let empty = HashMap::from([("HOME", "/home/u"), ("XDG_CONFIG_HOME", "")]);
        assert_eq!(at(&empty, false).unwrap(), Path::new("/home/u/.config/Fugue"));
        assert!(at(&HashMap::new(), true).is_err());
    }

    #[test]
    fn an_empty_data_directory_variable_is_refused() {
        assert!(Config::from_env(lookup(&HashMap::from([(ENV_DATA_DIR, "")]))).is_err());
    }

    #[test]
    fn a_directory_variable_that_is_not_utf8_is_refused_and_not_passed_over() {
        let bad = || OsString::from_vec(b"/d/\xff".to_vec());
        let only = |name: &'static str| {
            move |key: &str| match key {
                _ if key == name => Some(bad()),
                "HOME" => Some(OsString::from("/home/u")),
                _ => None,
            }
        };
        assert!(Config::from_env(only(ENV_DATA_DIR)).is_err());
        for name in ["HOME", "XDG_CONFIG_HOME"] {
            assert!(data_dir_under(only(name), false).is_err(), "{name}");
        }
        assert!(data_dir_under(only("HOME"), true).is_err());
    }

    #[test]
    fn a_directory_is_kept_in_its_clean_form() {
        for spelling in ["/tmp//f", "/tmp/./f", "/tmp/f/.", "/tmp/f/"] {
            let env = HashMap::from([(ENV_DATA_DIR, spelling), (ENV_RUNTIME_DIR, spelling)]);
            let cfg = Config::from_env(lookup(&env)).unwrap();
            for dir in [cfg.data_dir, cfg.runtime_dir] {
                assert_eq!(dir.unwrap().as_os_str(), "/tmp/f");
            }
        }
    }

    #[test]
    fn rejects_relative_traversal_nul_and_bad_log_level_without_echoing() {
        for bad_path in ["relative/dir", "/var/lib/../etc", "/var/lib/\0fugue"] {
            let data_env = HashMap::from([(ENV_DATA_DIR, bad_path)]);
            assert!(Config::from_env(lookup(&data_env)).is_err());

            let rt_env = HashMap::from([(ENV_RUNTIME_DIR, bad_path)]);
            assert!(Config::from_env(lookup(&rt_env)).is_err());
        }

        let secret_like = "super-secret-token-value";
        let bad_level = HashMap::from([(ENV_LOG_LEVEL, secret_like)]);
        let err = Config::from_env(lookup(&bad_level)).unwrap_err();
        assert!(!err.to_string().contains(secret_like));
    }

    #[test]
    fn keeps_the_socket_directory_and_a_runtime_directory_fugue_made_unread() {
        let run = Path::new("/run/user/1000");
        let socket = Path::new("/run/user/1000/fugue/fugue-0.sock");
        let set = Config::from_env(lookup(&HashMap::from([(ENV_RUNTIME_DIR, "/run/user/1000")]))).unwrap();
        assert_eq!(set.private_dirs(socket, run), [PathBuf::from("/run/user/1000/fugue")]);
        let unset = Config::from_env(lookup(&HashMap::new())).unwrap();
        let own = Path::new("/tmp/fugue-1000");
        assert_eq!(unset.private_dirs(Path::new("/d/fugue.sock"), own), [PathBuf::from("/d"), own.to_path_buf()]);
    }

    #[test]
    fn resolves_direct_or_hashed_socket_path() {
        let env = HashMap::from([(ENV_RUNTIME_DIR, "/tmp/rt")]);
        let cfg = Config::from_env(lookup(&env)).unwrap();
        let short = cfg.resolve_socket_path(Path::new("/tmp/f")).unwrap();
        assert_eq!(short, PathBuf::from("/tmp/f/fugue.sock"));

        let long_dir = format!("/tmp/{}", "d".repeat(100));
        let hashed = cfg.resolve_socket_path(Path::new(&long_dir)).unwrap();
        assert!(hashed.to_string_lossy().starts_with("/tmp/rt/fugue/fugue-"));
        assert_eq!(hashed.extension().and_then(|e| e.to_str()), Some("sock"));
    }
}
