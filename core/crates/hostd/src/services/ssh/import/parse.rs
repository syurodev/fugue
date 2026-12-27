//! The `ssh_config` text the importer reads (`sshconfig.go`): six keywords. Every other line is
//! skipped without being looked at, `ProxyCommand`, `LocalCommand`, `Match` and `IdentityAgent`
//! among them, so nothing in a file can make the importer run a command (SSH-09).

use super::{Candidate, Imported};
use crate::services::ssh::model::{
    is_host_byte, validate_host, validate_key_path, validate_name, validate_port, validate_user, DEFAULT_PORT,
};

/// The longest line the importer accepts.
const MAX_LINE_BYTES: usize = 4 * 1024;
/// The longest jump hop: a host, a user and `@:65535`.
const MAX_HOP_BYTES: usize = 253 + 128 + 8;

/// What `%d`, `%u` and `~` expand to in `IdentityFile`.
pub(super) struct Env {
    pub(super) home: String,
    pub(super) user: String,
}

/// The keywords of one `Host` block. The first value wins, as in OpenSSH.
#[derive(Default)]
pub(super) struct Block {
    line: u32,
    aliases: Vec<String>,
    host_name: Option<String>,
    port: Option<String>,
    user: Option<String>,
    identity: Option<String>,
    proxy_jump: Option<String>,
}

/// The lines of a file, or the number of the first one that is too long.
pub(super) fn lines(data: &[u8]) -> Result<Vec<&[u8]>, u32> {
    let lines: Vec<&[u8]> = data.split(|b| *b == b'\n').collect();
    match lines.iter().position(|line| line.len() > MAX_LINE_BYTES) {
        Some(at) => Err(number(at)),
        None => Ok(lines),
    }
}

/// The line number of index `at`.
pub(super) fn number(at: usize) -> u32 {
    u32::try_from(at + 1).unwrap_or(u32::MAX)
}

/// Text as Go reads it rune by rune: every byte that is not UTF-8 is one U+FFFD.
fn text(raw: &[u8]) -> String {
    let mut out = String::with_capacity(raw.len());
    for chunk in raw.utf8_chunks() {
        out.push_str(chunk.valid());
        out.extend(std::iter::repeat_n('\u{fffd}', chunk.invalid().len()));
    }
    out
}

/// The lowercased keyword and the rest of a line, or `None` for a blank or comment line. They
/// are parted by space or `=`.
pub(super) fn directive(raw: &[u8]) -> Option<(String, String)> {
    let line = text(raw.strip_suffix(b"\r").unwrap_or(raw));
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let Some(end) = line.find([' ', '\t', '=']) else { return Some((line.to_ascii_lowercase(), String::new())) };
    let rest = line[end..].trim_start_matches([' ', '\t']);
    let rest = rest.strip_prefix('=').unwrap_or(rest);
    Some((line[..end].to_ascii_lowercase(), rest.trim().to_owned()))
}

/// A value split on space, honoring double quotes.
pub(super) fn tokens(value: &str) -> Vec<String> {
    let (mut out, mut current) = (Vec::new(), String::new());
    let (mut quoted, mut has) = (false, false);
    for c in value.chars() {
        match c {
            '"' => (quoted, has) = (!quoted, true),
            ' ' | '\t' if !quoted => {
                if has {
                    out.push(std::mem::take(&mut current));
                    has = false;
                }
            }
            c => {
                current.push(c);
                has = true;
            }
        }
    }
    if has {
        out.push(current);
    }
    out
}

fn first(value: &str) -> String {
    tokens(value).into_iter().next().unwrap_or_default()
}

/// `[user@]host[:port]` with the host characters; `none` and a leading `-` are refused.
fn is_jump_hop(hop: &str) -> bool {
    !hop.is_empty()
        && !hop.eq_ignore_ascii_case("none")
        && !hop.starts_with('-')
        && hop.len() <= MAX_HOP_BYTES
        && hop.bytes().all(|b| is_host_byte(b) || matches!(b, b'@' | b'[' | b']'))
}

/// `%d`, `%u` and a leading `~` expanded, when the result is a key path. Other tokens stay.
fn key_path(value: &str, env: &Env) -> Option<String> {
    let mut path = value.replace("%d", &env.home).replace("%u", &env.user);
    if path == "~" || path.starts_with("~/") {
        path = format!("{}{}", env.home, &path[1..]);
    }
    validate_key_path(&path).ok().map(|()| path)
}

impl Block {
    /// The block of a `Host` line, or `None` when every pattern is a wildcard or a negation.
    pub(super) fn start(line: u32, rest: &str) -> Option<Self> {
        let mut aliases = tokens(rest);
        aliases.retain(|alias| !alias.is_empty() && !alias.contains(['*', '?', '!']));
        (!aliases.is_empty()).then(|| Self { line, aliases, ..Self::default() })
    }

    pub(super) fn set(&mut self, keyword: &str, rest: &str) {
        let slot = match keyword {
            "hostname" => &mut self.host_name,
            "port" => &mut self.port,
            "user" => &mut self.user,
            "identityfile" => &mut self.identity,
            "proxyjump" => &mut self.proxy_jump,
            _ => return,
        };
        if slot.is_none() {
            // Only the first hop of a jump chain.
            let value = if keyword == "proxyjump" { rest.split(',').next().unwrap_or_default() } else { rest };
            *slot = Some(first(value));
        }
    }

    /// Adds one candidate per alias. A hostile host, user or port refuses the candidate with a
    /// reason; a bad key path or jump only drops that field.
    pub(super) fn finish(self, env: &Env, file: u32, out: &mut Imported) {
        let report = |out: &mut Imported, reason| out.report(file, self.line, reason);
        let set = |value: &Option<String>| value.clone().filter(|v| !v.is_empty());
        let (identity, jump) = (set(&self.identity), set(&self.proxy_jump));
        let path = identity.as_deref().and_then(|value| key_path(value, env));
        for alias in &self.aliases {
            match self.candidate(alias) {
                Ok(candidate) => {
                    let key_path = path.clone().unwrap_or_default();
                    let proxy_jump = jump.clone().filter(|hop| is_jump_hop(hop)).unwrap_or_default();
                    out.add(Candidate { key_path, proxy_jump, ..candidate }, file, self.line);
                }
                Err(reason) => report(out, reason),
            }
        }
        // A dropped field is reported once per block.
        if identity.is_some() && path.is_none() {
            report(out, "invalid_key_path");
        }
        if jump.is_some_and(|hop| !hop.eq_ignore_ascii_case("none") && !is_jump_hop(&hop)) {
            report(out, "invalid_proxy_jump");
        }
    }

    fn candidate(&self, alias: &str) -> Result<Candidate, &'static str> {
        validate_name(alias).map_err(|_| "invalid_name")?;
        let host = self.host_name.as_deref().filter(|v| !v.is_empty()).unwrap_or(alias);
        validate_host(host).map_err(|_| "invalid_host")?;
        let port = match self.port.as_deref().filter(|v| !v.is_empty()) {
            None => DEFAULT_PORT,
            Some(value) => {
                let port = value.parse::<u32>().ok().filter(|port| validate_port(*port).is_ok());
                port.ok_or("invalid_port")?
            }
        };
        let user = self.user.as_deref().unwrap_or_default();
        if !user.is_empty() {
            validate_user(user).map_err(|_| "invalid_user")?;
        }
        Ok(Candidate {
            alias: alias.to_owned(),
            host: host.to_owned(),
            port,
            user: user.to_owned(),
            key_path: String::new(),
            proxy_jump: String::new(),
        })
    }
}
