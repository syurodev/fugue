//! Purpose: Skeleton `fugue-hostd` daemon binary wiring `fugue-rpc` and `fugue-proto` with Go-compatible env parsing.
//! Owner: Fugue core maintainers (FUG-567).
//! Callers: End-user CLI / desktop launcher (binary entrypoint only; no crate may depend on `fugue-hostd`).

use std::fmt;
use std::path::{Component, PathBuf};
use std::process::ExitCode;

/// Environment variable names shared with Go `internal/config`.
pub const ENV_DATA_DIR: &str = "SYNX_FUGUE_DATA_DIR";
pub const ENV_LOG_LEVEL: &str = "SYNX_FUGUE_LOG_LEVEL";
pub const ENV_CRASH_POINT: &str = "SYNX_FUGUE_CRASH_POINT";
pub const ENV_RUNTIME_DIR: &str = "XDG_RUNTIME_DIR";

/// Supported log levels matching Go `internal/config`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

fn parse_abs_path(var_name: &str, raw: Option<String>) -> Result<Option<PathBuf>, ConfigError> {
    let Some(value) = raw.filter(|v| !v.is_empty()) else {
        return Ok(None);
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
    Ok(Some(path))
}

impl Config {
    /// Parses configuration using the provided environment lookup closure.
    pub fn from_env<F>(get: F) -> Result<Self, ConfigError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let data_dir = parse_abs_path(ENV_DATA_DIR, get(ENV_DATA_DIR))?;
        let log_level = match get(ENV_LOG_LEVEL).filter(|v| !v.is_empty()) {
            Some(raw) => LogLevel::parse(&raw)?,
            None => LogLevel::Info,
        };
        let runtime_dir = parse_abs_path(ENV_RUNTIME_DIR, get(ENV_RUNTIME_DIR))?;
        let crash_point = get(ENV_CRASH_POINT).filter(|v| !v.is_empty());

        Ok(Self { data_dir, log_level, runtime_dir, crash_point })
    }
}

fn main() -> ExitCode {
    let config = match Config::from_env(|key| std::env::var(key).ok()) {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("fugue-hostd: {err}");
            return ExitCode::FAILURE;
        }
    };

    // Ensure both boundary crates stay linked in the skeleton binary.
    let _ = fugue_rpc::ErrorCode::Unavailable;
    let _ = std::any::type_name::<fugue_proto::generated::fugue::host::v1::HelloRequest>();

    println!(
        "fugue-hostd skeleton ready (version={}, log_level={}, data_dir_set={}, runtime_dir_set={}, crash_point_armed={})",
        env!("CARGO_PKG_VERSION"),
        config.log_level.as_str(),
        config.data_dir.is_some(),
        config.runtime_dir.is_some(),
        config.crash_point.is_some(),
    );
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn lookup<'a>(map: &'a HashMap<&'a str, &'a str>) -> impl Fn(&str) -> Option<String> + 'a {
        move |key| map.get(key).map(|v| (*v).to_string())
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
}
