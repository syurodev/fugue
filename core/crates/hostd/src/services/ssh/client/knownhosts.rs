//! `~/.ssh/known_hosts` read as `golang.org/x/crypto/ssh/knownhosts` reads it, so that both hosts
//! judge a server's key the same way. A line that does not parse refuses the whole file: to skip
//! it could drop the very key that should have matched.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use hmac::{Hmac, KeyInit, Mac};
use russh::keys::ssh_key::{Certificate, PublicKey};
use sha1::Sha1;

/// The longest line Go's scanner reads.
const MAX_LINE: usize = 64 * 1024;
const CERTIFICATE_SUFFIX: &str = "-cert-v01@openssh.com";

/// The file is refused.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Unreadable;

/// What the file says about a key a server presented.
#[derive(Debug)]
pub(super) enum Verdict<'a> {
    Match,
    Revoked,
    /// The keys on file for the host, none of them this one; empty when the host is not known.
    Other(Vec<&'a PublicKey>),
}

struct Pattern {
    negate: bool,
    host: String,
    port: String,
}

enum Hosts {
    Patterns(Vec<Pattern>),
    Hashed { salt: Vec<u8>, hash: Vec<u8> },
}

struct Line {
    hosts: Hosts,
    key: PublicKey,
    /// A certificate line never equals the plain key of a server.
    certificate: bool,
}

#[derive(Default)]
pub(super) struct KnownHosts {
    revoked: Vec<PublicKey>,
    lines: Vec<Line>,
}

fn trim(text: &[u8]) -> &[u8] {
    let start = text.iter().position(|b| !matches!(b, b' ' | b'\t')).unwrap_or(text.len());
    let end = text.iter().rposition(|b| !matches!(b, b' ' | b'\t')).map_or(start, |at| at + 1);
    &text[start..end.max(start)]
}

fn next_word(line: &[u8]) -> (&[u8], &[u8]) {
    match line.iter().position(|b| matches!(b, b' ' | b'\t')) {
        Some(at) => (&line[..at], trim(&line[at..])),
        None => (line, &[]),
    }
}

fn text(bytes: &[u8]) -> Result<&str, Unreadable> {
    std::str::from_utf8(bytes).map_err(|_| Unreadable)
}

/// The key of a line, and whether the line holds a certificate, whose certified key is given.
fn key(wanted: &str, blob: &str) -> Result<(PublicKey, bool), Unreadable> {
    if wanted.ends_with(CERTIFICATE_SUFFIX) {
        let certificate = Certificate::from_openssh(&format!("{wanted} {blob}")).map_err(|_| Unreadable)?;
        return Ok((PublicKey::from(certificate.public_key().clone()), true));
    }
    let bytes = STANDARD.decode(blob).map_err(|_| Unreadable)?;
    let key = PublicKey::from_bytes(&bytes).map_err(|_| Unreadable)?;
    if key.algorithm().as_str() != wanted {
        return Err(Unreadable);
    }
    Ok((key, false))
}

/// Go's `net.SplitHostPort`.
fn split_host_port(at: &str) -> Option<(&str, &str)> {
    let colon = at.rfind(':')?;
    let (host, open_from, close_from) = if let Some(rest) = at.strip_prefix('[') {
        let end = rest.find(']')? + 1;
        if end + 1 != colon {
            return None;
        }
        (&at[1..end], 1, end + 1)
    } else {
        let host = &at[..colon];
        if host.contains(':') {
            return None;
        }
        (host, 0, 0)
    };
    if at[open_from..].contains('[') || at[close_from..].contains(']') {
        return None;
    }
    Some((host, &at[colon + 1..]))
}

fn patterns(list: &str) -> Result<Hosts, Unreadable> {
    let mut found = Vec::new();
    for mut name in list.split(',').filter(|name| !name.is_empty()) {
        let negate = name.starts_with('!');
        if negate {
            name = &name[1..];
        }
        if name.is_empty() {
            return Err(Unreadable);
        }
        let (host, port) = match split_host_port(name) {
            Some(parts) => parts,
            None if name.starts_with('[') => return Err(Unreadable),
            None => (name, "22"),
        };
        found.push(Pattern { negate, host: host.to_owned(), port: port.to_owned() });
    }
    Ok(Hosts::Patterns(found))
}

fn hashed(encoded: &str) -> Result<Hosts, Unreadable> {
    let parts: Vec<&str> = encoded.split('|').collect();
    let ["", "1", salt, hash] = parts[..] else { return Err(Unreadable) };
    let decode = |part: &str| STANDARD.decode(part).map_err(|_| Unreadable);
    Ok(Hosts::Hashed { salt: decode(salt)?, hash: decode(hash)? })
}

/// Go's matching of `*` and `?`, where a last `*` needs at least one character. It takes time
/// linear in the product of the two lengths.
fn wildcard(pattern: &str, host: &str) -> bool {
    let mut pattern = pattern.as_bytes().to_vec();
    if pattern.last() == Some(&b'*') {
        pattern.insert(pattern.len() - 1, b'?');
    }
    let host = host.as_bytes();
    let (mut p, mut h) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while h < host.len() {
        match pattern.get(p) {
            Some(b'*') => {
                star = Some((p, h));
                p += 1;
            }
            Some(&c) if c == b'?' || c == host[h] => (p, h) = (p + 1, h + 1),
            _ => match star {
                Some((at, taken)) => {
                    star = Some((at, taken + 1));
                    (p, h) = (at + 1, taken + 1);
                }
                None => return false,
            },
        }
    }
    // A `*` that was inserted behind, or stands last, may match nothing.
    pattern[p..].iter().all(|&c| c == b'*')
}

impl Hosts {
    fn matches(&self, host: &str, port: u16) -> bool {
        match self {
            Self::Patterns(patterns) => {
                let port = port.to_string();
                let mut matched = false;
                for pattern in patterns.iter().filter(|p| p.port == port && wildcard(&p.host, host)) {
                    if pattern.negate {
                        return false;
                    }
                    matched = true;
                }
                matched
            }
            Self::Hashed { salt, hash } => {
                // The name OpenSSH hashes: bare on port 22, `[host]:port` otherwise.
                let name = if port == 22 { host.to_owned() } else { format!("[{host}]:{port}") };
                Hmac::<Sha1>::new_from_slice(salt).is_ok_and(|mut mac| {
                    mac.update(name.as_bytes());
                    mac.finalize().into_bytes().as_slice() == hash.as_slice()
                })
            }
        }
    }
}

impl KnownHosts {
    pub(super) fn parse(data: &[u8]) -> Result<Self, Unreadable> {
        let mut known = Self::default();
        for line in data.split(|b| *b == b'\n') {
            if line.len() >= MAX_LINE {
                return Err(Unreadable);
            }
            let line = trim(line.strip_suffix(b"\r").unwrap_or(line));
            if line.is_empty() || line[0] == b'#' {
                continue;
            }
            known.add(line)?;
        }
        Ok(known)
    }

    fn add(&mut self, mut line: &[u8]) -> Result<(), Unreadable> {
        let (first, rest) = next_word(line);
        let (revoked, authority) = (first == b"@revoked", first == b"@cert-authority");
        if revoked || authority {
            line = rest;
        }
        let (hosts, line) = next_word(line);
        // A second marker or an unknown one.
        if hosts.is_empty() || hosts[0] == b'@' || line.is_empty() {
            return Err(Unreadable);
        }
        let (wanted, line) = next_word(line);
        if line.is_empty() {
            return Err(Unreadable);
        }
        let (key, certificate) = key(text(wanted)?, text(next_word(line).0)?)?;
        if revoked {
            self.revoked.push(key);
            return Ok(());
        }
        let hosts = text(hosts)?;
        let hosts = if hosts.starts_with('|') { hashed(hosts)? } else { patterns(hosts)? };
        // The key of a certificate authority is no host's key, and no certificate is offered.
        if !authority {
            self.lines.push(Line { hosts, key, certificate });
        }
        Ok(())
    }

    /// What the file says about `key` for `host`:`port`. A revoked key is revoked for every host.
    pub(super) fn check(&self, host: &str, port: u16, key: &PublicKey) -> Verdict<'_> {
        if self.revoked.iter().any(|revoked| revoked.key_data() == key.key_data()) {
            return Verdict::Revoked;
        }
        let mut other = Vec::new();
        for line in self.lines.iter().filter(|line| line.hosts.matches(host, port)) {
            if !line.certificate && line.key.key_data() == key.key_data() {
                return Verdict::Match;
            }
            other.push(&line.key);
        }
        Verdict::Other(other)
    }

    /// The keys on file for `host`:`port`, in file order.
    pub(super) fn on_file(&self, host: &str, port: u16) -> impl Iterator<Item = &PublicKey> {
        let host = host.to_owned();
        self.lines.iter().filter(move |line| line.hosts.matches(&host, port)).map(|line| &line.key)
    }
}

#[cfg(test)]
mod tests {
    use russh::keys::ssh_key::{Certificate, PublicKey};

    use super::{wildcard, KnownHosts, Verdict};

    const CA: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOPD1pCiS1IhPtb28o/oXQYNwQNEWbR9mDLEIri7ZuvA";
    const HOST: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIP87J52O2V9mG3AB/CGWn757koFWyH37pw8Hxf4nu5Zq";
    const CERTIFICATE: &str = "ssh-ed25519-cert-v01@openssh.com AAAAIHNzaC1lZDI1NTE5LWNlcnQtdjAxQG9wZW5zc2guY29tAAAAIDSiPB9SG20yXlGb3zUgN4yZ4CxtPJNQKf1StyawvkSTAAAAIP87J52O2V9mG3AB/CGWn757koFWyH37pw8Hxf4nu5ZqAAAAAAAAAAAAAAACAAAAAmlkAAAACAAAAARob3N0AAAAAAAAAAD//////////wAAAAAAAAAAAAAAAAAAADMAAAALc3NoLWVkMjU1MTkAAAAg48PWkKJLUiE+1vbyj+hdBg3BA0RZtH2YMsQiuLtm68AAAABTAAAAC3NzaC1lZDI1NTE5AAAAQKQ5mIFAv2t/7FJ8tla4M/PjYJj/UyKqvZvzWw0TaY8NQtI6WszGPm2fYPhVeaVWJf7jmSMHoinqNAc0dZ6lcAk=";

    fn key(line: &str) -> PublicKey {
        PublicKey::from_openssh(line).unwrap()
    }

    fn matches(file: &str, host: &str, port: u16) -> bool {
        let known = KnownHosts::parse(file.as_bytes()).unwrap();
        matches!(known.check(host, port, &key(HOST)), Verdict::Match)
    }

    #[test]
    fn a_negated_name_takes_the_whole_line_away() {
        let file = format!("!db.example,*.example {HOST}");
        assert!(matches(&file, "web.example", 22));
        assert!(!matches(&file, "db.example", 22));
    }

    #[test]
    fn a_line_holds_for_its_port_only() {
        let plain = format!("db {HOST}");
        assert!(matches(&plain, "db", 22) && !matches(&plain, "db", 2222));
        let other = format!("[db]:2222 {HOST}");
        assert!(matches(&other, "db", 2222) && !matches(&other, "db", 22));
    }

    #[test]
    fn a_certificate_authority_is_no_key_of_a_host() {
        let known = KnownHosts::parse(format!("@cert-authority * {CA}").as_bytes()).unwrap();
        assert!(matches!(known.check("db", 22, &key(CA)), Verdict::Other(keys) if keys.is_empty()));
        assert_eq!(known.on_file("db", 22).count(), 0);
    }

    #[test]
    fn a_certificate_line_never_equals_the_plain_key_of_its_server() {
        assert_eq!(Certificate::from_openssh(CERTIFICATE).unwrap().public_key(), key(HOST).key_data());
        assert!(!matches(&format!("db {CERTIFICATE}"), "db", 22));
    }

    #[test]
    fn a_pattern_matches_what_go_matches() {
        for (pattern, host, matches) in [
            ("host", "host", true),
            ("host", "hosts", false),
            ("*", "host", true),
            ("*", "", false),
            ("x*", "x", false),
            ("x*", "xa", true),
            ("x**", "x", false),
            ("x**", "xa", true),
            ("*x", "x", true),
            ("*.example", "a.b.example", true),
            ("*.example", "example", false),
            ("h?st", "host", true),
            ("h?st", "hst", false),
            ("*a*a*a*a*a*a*a*a*b", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", false),
        ] {
            assert_eq!(wildcard(pattern, host), matches, "{pattern} {host}");
        }
    }
}
