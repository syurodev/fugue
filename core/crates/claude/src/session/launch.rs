//! What the CLI is started with: the vetted argv, the clean environment and the inline MCP
//! configuration of the Fugue bridge. Pure: nothing here reads the host's own environment and no
//! configuration file of the user or the project is written.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use fugue_platform::errcode::{Code, Error};
use fugue_process::{default_allowlist, filter_env, Env};
use fugue_vendor_contract::{AccountHome, StartSpec, SESSION_TOKEN_ENV};
use serde::Serialize;

use crate::{is_denylisted_flag, outbound, validate_effort, validate_mode, validate_model, validate_resume_session_id};

/// The MCP server name Claude sees; its tools are named `mcp__fugue__<tool>`.
pub const BRIDGE_SERVER_NAME: &str = "fugue";
/// The longest name of a pre-approved bridge tool.
const MAX_BRIDGE_TOOL_BYTES: usize = 64;
/// The whole MCP configuration of a model listing: no server at all.
const LISTING_MCP_CONFIG: &str = r#"{"mcpServers":{}}"#;

const STREAM_ARGS: [&str; 8] = [
    "-p",
    "--input-format",
    "stream-json",
    "--output-format",
    "stream-json",
    "--verbose",
    "--include-partial-messages",
    "--replay-user-messages",
];

fn invalid(message: &'static str) -> Error {
    Error::new(Code::InvalidArgument, message)
}

fn base_argv(binary: &Path) -> Result<Vec<OsString>, Error> {
    if binary.as_os_str().is_empty() {
        return Err(invalid("claude binary path is empty"));
    }
    let mut argv = vec![binary.as_os_str().to_owned()];
    argv.extend(STREAM_ARGS.map(OsString::from));
    Ok(argv)
}

/// The argv of a session. Every value that comes from the profile is validated; Fugue's own flags
/// are appended afterwards, so that a profile can never set them.
///
/// `--permission-prompt-tool stdio` is what makes the CLI ask the host at all. There is no
/// `--strict-mcp-config`: the session keeps the user's and the project's MCP servers, and the CLI
/// still asks its own approval for them.
pub fn session_argv(binary: &Path, spec: &StartSpec) -> Result<Vec<OsString>, Error> {
    let mut argv = base_argv(binary)?;
    validate_model(&spec.model)?;
    validate_effort(&spec.effort)?;
    validate_mode(&spec.permission_mode)?;
    validate_resume_session_id(&spec.resume_session_id)?;
    for (flag, value) in [("--model", &spec.model), ("--effort", &spec.effort), ("--resume", &spec.resume_session_id)] {
        if !value.is_empty() {
            argv.extend([OsString::from(flag), OsString::from(value)]);
        }
    }
    if argv.iter().skip(1).any(|arg| arg.to_str().is_none_or(is_denylisted_flag)) {
        return Err(invalid("claude: invalid argument"));
    }
    argv.extend(["--permission-prompt-tool", "stdio"].map(OsString::from));
    if spec.bridge_binary.is_empty() {
        return Ok(argv);
    }
    let config = bridge_config(&spec.bridge_binary, &spec.bridge_socket)?;
    // Only the tools that opted in never ask. `--mcp-config` stays last.
    argv.extend(allow_args(&spec.bridge_pre_approved)?);
    argv.extend([OsString::from("--mcp-config"), OsString::from(config)]);
    Ok(argv)
}

/// The argv of a model listing: project settings only and no MCP server, run in a neutral directory.
pub fn listing_argv(binary: &Path) -> Result<Vec<OsString>, Error> {
    let mut argv = base_argv(binary)?;
    argv.extend(["--setting-sources", "project", "--mcp-config", LISTING_MCP_CONFIG, "--strict-mcp-config"].map(OsString::from));
    Ok(argv)
}

/// One `--allowedTools` with the exact name of each tool, never a pattern.
fn allow_args(names: &[String]) -> Result<Vec<OsString>, Error> {
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let mut args = vec![OsString::from("--allowedTools")];
    for name in names {
        let plain = name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        if name.is_empty() || name.len() > MAX_BRIDGE_TOOL_BYTES || !plain {
            return Err(invalid("claude: invalid pre-approved bridge tool name"));
        }
        args.push(format!("mcp__{BRIDGE_SERVER_NAME}__{name}").into());
    }
    Ok(args)
}

#[derive(Serialize)]
struct TokenEnv<'a> {
    #[serde(rename = "FUGUE_SESSION_TOKEN")]
    token: &'a str,
}

#[derive(Serialize)]
struct Server<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    command: &'a str,
    args: [&'a str; 3],
    env: TokenEnv<'a>,
}

#[derive(Serialize)]
struct Servers<'a> {
    fugue: Server<'a>,
}

#[derive(Serialize)]
struct Config<'a> {
    #[serde(rename = "mcpServers")]
    servers: Servers<'a>,
}

/// The configuration that makes Claude spawn `fugue mcp-bridge`. It names the binary and the
/// socket only: the session token is a placeholder the CLI expands from its own environment, so it
/// is in neither argv nor a file.
fn bridge_config(binary: &str, socket: &str) -> Result<String, Error> {
    if !Path::new(binary).is_absolute() || !Path::new(socket).is_absolute() {
        return Err(invalid("claude: the mcp bridge needs absolute binary and socket paths"));
    }
    let server = Server {
        kind: "stdio",
        command: binary,
        args: ["mcp-bridge", "--socket", socket],
        env: TokenEnv { token: "${FUGUE_SESSION_TOKEN}" },
    };
    let json = outbound::encode(&Config { servers: Servers { fugue: server } })?;
    String::from_utf8(json).map_err(|_| Error::new(Code::Internal, "claude: encode the mcp bridge configuration"))
}

/// The environment of a one-shot command: the allowlisted part of the host's, `TERM=dumb` and the
/// config directory of an extra account.
pub fn probe_env(host_env: &[(OsString, OsString)], home: &AccountHome) -> Env {
    let vendor_home = [("CLAUDE_CONFIG_DIR", home.config_dir.as_str())];
    filter_env(host_env.iter().cloned(), default_allowlist(), vendor_home, [])
}

/// The environment of a session: [`probe_env`], live subagent text and, when the host minted one,
/// the session token.
pub fn session_env(host_env: &[(OsString, OsString)], spec: &StartSpec) -> Env {
    let mut env = probe_env(host_env, &spec.home);
    env.set("CLAUDE_CODE_FORWARD_SUBAGENT_TEXT", "1");
    if !spec.session_token.reveal().is_empty() {
        env.set(SESSION_TOKEN_ENV, spec.session_token.reveal().as_str());
    }
    env
}

/// The host's `PATH`, where a bare binary name is looked up.
pub(crate) fn search_path(host_env: &[(OsString, OsString)]) -> &OsStr {
    host_env.iter().rev().find(|(name, _)| name.as_bytes() == b"PATH").map_or(OsStr::new(""), |(_, value)| value.as_os_str())
}
