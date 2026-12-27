//! The part of the Go host's URL reading the policy rests on: scheme, authority, host and path,
//! with the same refusals. A parser of the web standard would rewrite numeric hosts and
//! backslashes, and so accept addresses Go refuses.
//!
//! Hosts and paths are bytes: a percent escape can decode to something that is not UTF-8.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// What the policy reads of a parsed URL.
pub(crate) struct Parsed {
    /// Lower-case; empty when there is none.
    pub scheme: String,
    /// An authority with an `@` carried user information.
    pub user: bool,
    /// The decoded host with its port and, for an IP literal, its brackets.
    pub host: Vec<u8>,
    /// The decoded path; empty for an opaque URL.
    pub path: Vec<u8>,
}

impl Parsed {
    /// The host without port and brackets.
    pub fn hostname(&self) -> &[u8] {
        split_host_port(&self.host).0
    }

    /// The digits of the port; empty when there is none.
    pub fn port(&self) -> &[u8] {
        split_host_port(&self.host).1
    }
}

/// Which bytes an escape or a literal may stand for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Host,
    Zone,
    Other,
}

/// Parses a URL as Go's `url.Parse` does; `None` where it fails.
pub(crate) fn parse(raw: &str) -> Option<Parsed> {
    let (main, fragment) = raw.split_once('#').unwrap_or((raw, ""));
    if main.bytes().any(|b| b < b' ' || b == 0x7f) {
        return None;
    }
    let mut parsed = Parsed { scheme: String::new(), user: false, host: Vec::new(), path: Vec::new() };
    if main != "*" {
        parse_main(main, &mut parsed)?;
    } else {
        parsed.path = b"*".to_vec();
    }
    // A fragment is kept by nobody here, but a bad escape in it fails the parse.
    whole_escapes(fragment.as_bytes())?;
    Some(parsed)
}

fn parse_main(main: &str, parsed: &mut Parsed) -> Option<()> {
    let (scheme, rest) = split_scheme(main)?;
    parsed.scheme = scheme.to_ascii_lowercase();
    let rest = rest.split_once('?').map_or(rest, |(before, _)| before);
    if !rest.starts_with('/') {
        if !parsed.scheme.is_empty() {
            return Some(()); // opaque
        }
        let segment = rest.split('/').next().unwrap_or("");
        if segment.contains(':') {
            return None;
        }
    }
    let mut path = rest;
    if (!parsed.scheme.is_empty() || !rest.starts_with("///")) && rest.starts_with("//") {
        let authority = rest.get(2..).unwrap_or("");
        let end = authority.find('/').unwrap_or(authority.len());
        path = authority.get(end..).unwrap_or("");
        parse_authority(authority.get(..end).unwrap_or(""), parsed)?;
    }
    parsed.path = unescape(path.as_bytes(), Part::Other)?;
    Some(())
}

fn split_scheme(raw: &str) -> Option<(&str, &str)> {
    for (i, c) in raw.bytes().enumerate() {
        match c {
            b'a'..=b'z' | b'A'..=b'Z' => {}
            b'0'..=b'9' | b'+' | b'-' | b'.' if i > 0 => {}
            b':' if i == 0 => return None,
            b':' => return Some((raw.get(..i)?, raw.get(i + 1..)?)),
            _ => break,
        }
    }
    Some(("", raw))
}

fn parse_authority(authority: &str, parsed: &mut Parsed) -> Option<()> {
    let at = authority.rfind('@');
    let host = at.map_or(authority, |at| authority.get(at + 1..).unwrap_or(""));
    parsed.host = parse_host(&parsed.scheme, host)?;
    if let Some(at) = at {
        let user = authority.get(..at).unwrap_or("");
        let allowed = |b: u8| b.is_ascii_alphanumeric() || b"-._:~!$&'()*+,;=%@".contains(&b);
        if !user.bytes().all(allowed) {
            return None;
        }
        // Not decoded: nothing here reads it, and it may hold a password.
        whole_escapes(user.as_bytes())?;
        parsed.user = true;
    }
    Some(())
}

fn parse_host(scheme: &str, host: &str) -> Option<Vec<u8>> {
    let bytes = host.as_bytes();
    match host.rfind('[') {
        Some(0) => return parse_ip_literal(host),
        Some(_) => return None,
        None => {}
    }
    if let Some(mut colon) = host.find(':') {
        let last = host.rfind(':')?;
        // Only http and https refuse a second colon.
        if last != colon && scheme != "http" && scheme != "https" {
            colon = last;
        }
        if !valid_optional_port(bytes.get(colon..)?) {
            return None;
        }
    }
    unescape(bytes, Part::Host)
}

fn parse_ip_literal(host: &str) -> Option<Vec<u8>> {
    let close = host.rfind(']')?;
    let colon_port = host.get(close + 1..)?.as_bytes();
    if !valid_optional_port(colon_port) {
        return None;
    }
    let colon_port = unescape(colon_port, Part::Host)?;
    let name = host.get(1..close)?;
    let decoded = match name.find("%25") {
        Some(zone) => {
            let mut out = unescape(name.get(..zone)?.as_bytes(), Part::Host)?;
            out.extend(unescape(name.get(zone..)?.as_bytes(), Part::Zone)?);
            out
        }
        None => unescape(name.as_bytes(), Part::Host)?,
    };
    // Only an IPv6 address may stand in brackets.
    match parse_ip(std::str::from_utf8(&decoded).ok()?)? {
        (IpAddr::V4(_), _) => None,
        (IpAddr::V6(_), _) => {
            let mut out = vec![b'['];
            out.extend(decoded);
            out.push(b']');
            out.extend(colon_port);
            Some(out)
        }
    }
}

/// An IP address as Go's `netip.ParseAddr` reads it, and whether it names a zone.
pub(crate) fn parse_ip(text: &str) -> Option<(IpAddr, bool)> {
    // The first of these decides how the whole text is read.
    match text.bytes().find(|b| matches!(b, b'.' | b':' | b'%'))? {
        b'.' => text.parse::<Ipv4Addr>().ok().map(|addr| (IpAddr::V4(addr), false)),
        b':' => {
            let (address, zone) = match text.split_once('%') {
                Some((_, "")) => return None,
                Some((address, _)) => (address, true),
                None => (text, false),
            };
            address.parse::<Ipv6Addr>().ok().map(|addr| (IpAddr::V6(addr), zone))
        }
        _ => None,
    }
}

pub(crate) fn valid_optional_port(port: &[u8]) -> bool {
    match port.split_first() {
        None => true,
        Some((b':', digits)) => digits.iter().all(u8::is_ascii_digit),
        Some(_) => false,
    }
}

fn split_host_port(host_port: &[u8]) -> (&[u8], &[u8]) {
    let (mut host, mut port): (&[u8], &[u8]) = (host_port, &[]);
    if let Some(colon) = host.iter().rposition(|&b| b == b':') {
        let (before, after) = host.split_at(colon);
        if valid_optional_port(after) {
            (host, port) = (before, after.get(1..).unwrap_or_default());
        }
    }
    let bracketed = host.strip_prefix(b"[").and_then(|h| h.strip_suffix(b"]"));
    (bracketed.unwrap_or(host), port)
}

/// Whether a byte may stand unescaped in a host.
fn host_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || b"!$&'()*+,;=:[]<>\"-_.~".contains(&c)
}

fn hex(c: u8) -> Option<u8> {
    char::from(c).to_digit(16).and_then(|d| u8::try_from(d).ok())
}

/// Whether every `%` starts an escape, which is all [`Part::Other`] refuses. It copies nothing.
fn whole_escapes(text: &[u8]) -> Option<()> {
    let mut i = 0;
    while let Some(&c) = text.get(i) {
        if c == b'%' {
            hex(*text.get(i + 1)?)?;
            hex(*text.get(i + 2)?)?;
        }
        i += 1;
    }
    Some(())
}

/// Percent decoding with the refusals of the part being read. `+` stays a `+`.
fn unescape(text: &[u8], part: Part) -> Option<Vec<u8>> {
    // Refused before a byte is copied, so that no half-decoded password is left behind.
    if part == Part::Other {
        whole_escapes(text)?;
    }
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while let Some(&c) = text.get(i) {
        if c != b'%' {
            if part != Part::Other && c < 0x80 && !host_byte(c) {
                return None;
            }
            out.push(c);
            i += 1;
            continue;
        }
        let high = hex(*text.get(i + 1)?)?;
        let value = high << 4 | hex(*text.get(i + 2)?)?;
        let percent = text.get(i..i + 3) == Some(b"%25");
        // A host may only escape bytes outside ASCII; a zone also a space or a host byte.
        if part == Part::Host && high < 8 && !percent {
            return None;
        }
        if part == Part::Zone && !percent && value != b' ' && !host_byte(value) {
            return None;
        }
        out.push(value);
        i += 3;
    }
    Some(out)
}

/// The user information and the query of `raw` as written: what the authority holds before its
/// last `@`, and what follows the first `?`. Both borrow `raw`, so the caller decides where a
/// password is copied. It refuses nothing: call it for text [`parse`] accepts.
pub(crate) fn user_and_query(raw: &str) -> (Option<&str>, &str) {
    let main = raw.split_once('#').map_or(raw, |(main, _)| main);
    let Some((scheme, rest)) = split_scheme(main) else { return (None, "") };
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let has_authority = (!scheme.is_empty() || !rest.starts_with("///")) && rest.starts_with("//");
    let authority = rest.get(2..).filter(|_| has_authority).and_then(|after| after.split('/').next());
    (authority.and_then(|authority| authority.rsplit_once('@')).map(|(user, _)| user), query)
}

/// The decoding of one path segment, as Go's `url.PathUnescape`; `None` for a bad escape.
pub fn path_unescape(segment: &str) -> Option<Vec<u8>> {
    unescape(segment.as_bytes(), Part::Other)
}

/// The decoding of one query word, as Go's `url.QueryUnescape`: `+` is a space.
pub(crate) fn query_unescape(word: &str) -> Option<Vec<u8>> {
    unescape(word.replace('+', " ").as_bytes(), Part::Other)
}
