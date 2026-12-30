//! What the adapter declares and validates: the capability, the permission modes, the bounds on
//! anything that reaches argv or a control request, and the decoders of the control answers.

use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use fugue_process::MAX_FRAME_SIZE;
use fugue_transcript::Redactor;
use fugue_vendor_contract::{
    invalid_mode, normalize_efforts, sanitize_title_masked, Capability, CommandResult, ContextCategory, ContextUsage, EffortSwitch,
    ImageLimits, InterruptReceipt, LoginState, McpAuth, McpServerStatus, ModeCapability, ModeInfo, ModeSwitch, Model, SendNow,
};

use crate::limits::{safe_id, MAX_COMMANDS, MAX_ID_BYTES};
use crate::redact::{cut, mask};
use crate::wire::{self, Obj, Read};

/// The longest model name.
const MAX_MODEL_BYTES: usize = 128;
/// The longest control id and MCP server name.
const MAX_CONTROL_BYTES: usize = 128;
/// Rows of a context breakdown and of an MCP status list.
const MAX_ROWS: usize = 64;

/// The arguments of the login status command.
pub const LOGIN_STATUS_ARGS: [&str; 3] = ["auth", "status", "--json"];
/// The arguments of the login command; it accepts a pasted code.
pub const LOGIN_ARGS: [&str; 2] = ["auth", "login"];

/// The flags no configuration may pass to the CLI.
pub const DENYLISTED_FLAGS: [&str; 9] = [
    "--dangerously-skip-permissions",
    "--allow-dangerously-skip-permissions",
    "--permission-mode",
    "--allowedTools",
    "--allowed-tools",
    "--disallowedTools",
    "--add-dir",
    "--permission-prompt-tool",
    "--mcp-config",
];

/// The host allowlist of permission modes; `bypassPermissions` is never listed or sent.
pub fn mode_capability() -> ModeCapability {
    let modes = [
        ("default", "Default", false),
        ("acceptEdits", "Accept edits", false),
        ("plan", "Plan", false),
        ("auto", "Auto", true),
        ("dontAsk", "Don't ask", false),
    ];
    ModeCapability {
        modes: modes.iter().map(|(id, ..)| (*id).to_owned()).collect(),
        info: modes
            .iter()
            .map(|&(id, label, auto_approves)| ModeInfo { id: id.to_owned(), label: label.to_owned(), auto_approves })
            .collect(),
        switch: Some(ModeSwitch::Immediate),
    }
}

/// The high resolution tier of the models. An older model scales down further by itself, and
/// coordinates are always of the original. A region is small enough that the CLI, which echoes a
/// tool result twice in one line, stays under the line limit of the host.
/// The line stays short of the 8 MiB of the host's reader: the CLI replays it with more around it.
const IMAGE_LIMITS: ImageLimits =
    ImageLimits { long_edge: 2576, patches: 4784, line_bytes: MAX_FRAME_SIZE - (256 << 10), region_bytes: 5 << 19, max_side: 8000 };

/// What a Claude Code session offers.
pub fn capability() -> Capability {
    Capability {
        per_request_approval: true,
        interrupt: true,
        steer: true,
        resume: true,
        partial_deltas: true,
        vendor_slash_commands: true,
        direct_quota: true,
        effort: true,
        image_input: true,
        images: Some(IMAGE_LIMITS),
        file_input: true,
        model_list: true,
        mode: mode_capability(),
        live_model_switch: true,
        effort_switch: Some(EffortSwitch::Immediate),
        context_usage: true,
        live_mcp_control: true,
        background_task_control: true,
        ..Capability::default()
    }
}

/// Whether an argument is a forbidden flag, alone or with `=value`.
pub fn is_denylisted_flag(arg: &str) -> bool {
    DENYLISTED_FLAGS.iter().any(|flag| arg.strip_prefix(flag).is_some_and(|rest| rest.is_empty() || rest.starts_with('=')))
}

fn invalid(message: &'static str) -> Error {
    Error::new(Code::InvalidArgument, message)
}

fn require(ok: bool, message: &'static str) -> Result<(), Error> {
    if ok {
        Ok(())
    } else {
        Err(invalid(message))
    }
}

/// Empty, or a mode of the allowlist.
pub fn validate_mode(mode: &str) -> Result<(), Error> {
    if mode.is_empty() || mode_capability().modes.iter().any(|m| m == mode) {
        Ok(())
    } else {
        Err(invalid_mode())
    }
}

/// Empty (the account default), or a plain model name.
pub fn validate_model(model: &str) -> Result<(), Error> {
    let plain = |(at, b): (usize, u8)| b.is_ascii_alphanumeric() || (at > 0 && b"._:[]-".contains(&b));
    require(model.len() <= MAX_MODEL_BYTES && model.bytes().enumerate().all(plain), "claude: invalid model parameter")
}

/// Empty, or one of the effort levels.
pub fn validate_effort(effort: &str) -> Result<(), Error> {
    require(effort.is_empty() || fugue_vendor_contract::EFFORT_LEVELS.contains(&effort), "claude: invalid effort parameter")
}

/// Empty, or the UUID of a vendor session.
pub fn validate_resume_session_id(id: &str) -> Result<(), Error> {
    require(id.is_empty() || fugue_platform::ids::is_uuid(id), "claude: invalid resume session id parameter")
}

fn hygienic(text: &str, max: usize) -> bool {
    !text.trim().is_empty() && text.len() <= max && !text.chars().any(char::is_control)
}

/// An id that travels in a control request and is echoed back.
pub fn validate_control_id(id: &str) -> Result<(), Error> {
    require(hygienic(id, MAX_CONTROL_BYTES) && !is_denylisted_flag(id), "claude: invalid control id")
}

/// The name of an MCP server.
pub fn validate_mcp_name(name: &str) -> Result<(), Error> {
    require(hygienic(name, MAX_CONTROL_BYTES) && !is_denylisted_flag(name), "claude: invalid mcp server name")
}

/// A pasted OAuth callback URL; its shape is the vendor's business.
pub fn validate_callback_url(url: &str) -> Result<(), Error> {
    require(hygienic(url, MAX_MODEL_BYTES * 8), "claude: invalid mcp callback url")
}

/// Whether the status says the sign-in is the account's own claude.ai sign-in. A key or a helper,
/// from the settings or the environment, also answers `loggedIn: true`; so does a CLI that does
/// not say how it is signed in, which is not accepted either.
pub fn own_sign_in(result: &CommandResult) -> bool {
    let read = || -> Result<bool, ()> {
        let doc = Obj::parse(result.stdout.trim()).map_err(drop)?;
        let text = |key: &str| doc.str(key).map_err(drop);
        let provider = text("apiProvider")?;
        Ok(classify_login(result) == LoginState::LoggedIn
            && text("authMethod")? == "claude.ai"
            && (provider.is_empty() || provider == "firstParty")
            && doc.get("apiKeySource").is_none()
            && doc.opt_bool("storedClaudeAiLogin").map_err(drop)? != Some(false))
    };
    read().unwrap_or(false)
}

/// Only a document that says `loggedIn` counts, and only a zero exit for logged in.
pub fn classify_login(result: &CommandResult) -> LoginState {
    let logged_in = Obj::parse(result.stdout.trim()).and_then(|doc| doc.opt_bool("loggedIn"));
    match logged_in {
        Ok(Some(false)) => LoginState::LoggedOut,
        Ok(Some(true)) if result.exit_code == 0 => LoginState::LoggedIn,
        _ => LoginState::Unknown,
    }
}

fn clip(redactor: &dyn Redactor, text: &str) -> String {
    cut(redactor, text, MAX_ID_BYTES)
}

fn read_usage(payload: &str, redactor: &dyn Redactor) -> Read<Option<ContextUsage>> {
    let body = Obj::parse(payload)?;
    let (used, raw_window, max_window) = (body.int("totalTokens")?, body.int("rawMaxTokens")?, body.int("maxTokens")?);
    let mut percentage = body.float("percentage")?;
    let (model, auto_compact_at, auto_compact_enabled) =
        (body.str("model")?, body.int("autoCompactThreshold")?, body.bool("isAutoCompactEnabled")?);
    let mut categories = Vec::new();
    for row in body.objects("categories")? {
        let category =
            ContextCategory { name: clip(redactor, &row.str("name")?), tokens: row.int("tokens")?, deferred: row.bool("isDeferred")? };
        if !category.name.is_empty() && categories.len() < MAX_ROWS {
            categories.push(category);
        }
    }
    if used < 0 || raw_window < 0 || max_window < 0 || (used == 0 && raw_window == 0 && max_window == 0) {
        return Ok(None);
    }
    let window_tokens = if raw_window == 0 { max_window } else { raw_window };
    if percentage == 0.0 && window_tokens > 0 {
        percentage = (used as f64 / window_tokens as f64 * 100.0).round();
    }
    Ok(Some(ContextUsage {
        model: clip(redactor, &model),
        used_tokens: used,
        window_tokens,
        percentage,
        categories,
        auto_compact_enabled,
        auto_compact_at,
    }))
}

/// The `/context` breakdown of a get_context_usage answer; `None` when it has no usable numbers.
pub fn context_usage(payload: &str, redactor: &dyn Redactor) -> Option<ContextUsage> {
    let mut usage = read_usage(payload, redactor).ok().flatten()?;
    mask(redactor, &mut usage.model);
    usage.categories.iter_mut().for_each(|c| mask(redactor, &mut c.name));
    Some(usage)
}

/// The queued message ids an interrupt cancelled and kept; unreadable lists are empty.
pub fn interrupt_receipt(payload: &str) -> InterruptReceipt {
    let read = || -> Read<InterruptReceipt> {
        let body = Obj::parse(payload)?;
        let ids = |key| -> Read<Vec<String>> {
            Ok(body.strings(key)?.unwrap_or_default().into_iter().filter(|id| safe_id(id)).take(MAX_COMMANDS).collect())
        };
        Ok(InterruptReceipt { cancelled: ids("cancelled")?, still_queued: ids("still_queued")? })
    };
    read().unwrap_or_default()
}

/// The `send_now` of the answer to that interrupt. One that is missing or not known counts as delivering.
pub fn send_now_answer(payload: &str) -> SendNow {
    match Obj::parse(payload).and_then(|body| body.str("send_now")).unwrap_or_default().as_str() {
        "nothing_waiting" => SendNow::NothingWaiting,
        "stopped" => SendNow::Stopped,
        _ => SendNow::Delivering,
    }
}

fn flag(payload: &str, key: &str) -> bool {
    Obj::parse(payload).and_then(|body| body.bool(key)).unwrap_or(false)
}

/// Whether the vendor withdrew a queued message.
pub fn message_cancelled(payload: &str) -> bool {
    flag(payload, "cancelled")
}

/// Whether the vendor detached a blocking task.
pub fn task_backgrounded(payload: &str) -> bool {
    flag(payload, "background")
}

/// The MCP servers of a status answer, under either of its two spellings.
pub fn mcp_status(payload: &str, redactor: &dyn Redactor) -> Option<Vec<McpServerStatus>> {
    let read = || -> Read<Vec<McpServerStatus>> {
        let body = Obj::parse(payload)?;
        let list = |key| -> Read<Vec<McpServerStatus>> {
            body.objects(key)?
                .iter()
                .map(|s| Ok(McpServerStatus { name: clip(redactor, &s.str("name")?), status: clip(redactor, &s.str("status")?) }))
                .collect()
        };
        let (short, long) = (list("servers")?, list("mcpServers")?);
        Ok(if short.is_empty() { long } else { short })
    };
    let mut servers = read().ok()?;
    servers.retain(|s| !s.name.is_empty());
    servers.truncate(MAX_ROWS);
    for server in &mut servers {
        mask(redactor, &mut server.name);
        mask(redactor, &mut server.status);
    }
    Some(servers)
}

/// The login answer of an MCP server; an unreadable one reports no URL.
pub fn mcp_auth(payload: &str) -> McpAuth {
    let read = || -> Read<McpAuth> {
        let body = Obj::parse(payload)?;
        Ok(McpAuth { auth_url: Secret::new(body.str("authUrl")?), callback_expected: body.bool("callbackExpected")? })
    };
    read().unwrap_or_default()
}

/// The title of a generate_session_title answer: `Ok(None)` for a null one.
pub fn title_answer(payload: &str, redactor: &dyn Redactor) -> Result<Option<String>, Error> {
    let title = Obj::parse(payload)
        .and_then(|body| body.get("title").map(wire::string).transpose())
        .map_err(|_| Error::new(Code::FailedPrecondition, "claude returned no session title"))?;
    // Cleaned first, so that a hidden character does not split a secret from the mask.
    Ok(title.map(|title| {
        sanitize_title_masked(&title, |mut line| {
            mask(redactor, &mut line);
            line
        })
    }))
}

/// The effort level get_settings reads back; `None` when the answer names none.
pub fn applied_effort(payload: &str, redactor: &dyn Redactor) -> Option<String> {
    let body = Obj::parse(payload).ok()?;
    body.get("applied")?;
    let mut effort = clip(redactor, &body.obj("applied").ok()?.str("effort").ok()?);
    mask(redactor, &mut effort);
    Some(effort)
}

fn model(entry: &Obj<'_>, redactor: &dyn Redactor) -> Read<Option<Model>> {
    let id = clip(redactor, &entry.str("value")?);
    let display = clip(redactor, &entry.str("displayName")?);
    let supports = entry.opt_bool("supportsEffort")?;
    let levels = entry.strings("supportedEffortLevels")?;
    if id.is_empty() {
        return Ok(None);
    }
    // Neither field: unknown, so the capability applies.
    let efforts_known = supports.is_some() || levels.is_some();
    let levels = levels.filter(|_| supports != Some(false)).unwrap_or_default();
    Ok(Some(Model {
        label: if display.is_empty() { id.clone() } else { display },
        is_default: id == "default",
        efforts: normalize_efforts(levels.iter().map(String::as_str)),
        efforts_known,
        id,
    }))
}

/// Reads one frame of a model listing process: `None` for any frame but the answer to
/// `request_id`.
pub fn model_listing(line: &[u8], request_id: &str, redactor: &dyn Redactor) -> Option<Result<Vec<Model>, Error>> {
    let text = String::from_utf8_lossy(line);
    if !wire::depth_ok(&text) {
        return None;
    }
    let response = Obj::parse(&text).and_then(|frame| frame.obj("response")).ok()?;
    if response.str("request_id").ok()? != request_id {
        return None;
    }
    let refused = || Error::new(Code::FailedPrecondition, "claude refused the listing initialize");
    if response.str("subtype").ok()? != "success" {
        return Some(Err(refused()));
    }
    let entries = response.obj("response").and_then(|inner| inner.objects("models")).ok()?;
    let mut models: Vec<Model> = entries
        .iter()
        .map(|entry| model(entry, redactor))
        .collect::<Read<Vec<_>>>()
        .ok()?
        .into_iter()
        .flatten()
        .take(MAX_COMMANDS)
        .collect();
    for m in &mut models {
        mask(redactor, &mut m.label);
        m.label = clip(redactor, &m.label);
    }
    Some(Ok(models))
}
