//! An address that is opened or fetched on its own keeps only a public https destination: no
//! credentials, backslashes, control or bidi characters, and no loopback, private, link-local,
//! CGNAT, multicast or internal host.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use crate::go_url;

const HTTPS_PREFIX: &str = "https://";

/// Whether `raw` is an https URL to a public host.
pub fn is_public_https_url(raw: &str) -> bool {
    let prefix = raw.as_bytes().get(..HTTPS_PREFIX.len());
    if has_unsafe_url_char(raw) || !prefix.is_some_and(|p| p.eq_ignore_ascii_case(HTTPS_PREFIX.as_bytes())) {
        return false;
    }
    let rest = raw.get(HTTPS_PREFIX.len()..).unwrap_or("");
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains(['@', '\\']) {
        return false;
    }
    let Some(parsed) = go_url::parse(raw) else { return false };
    parsed.scheme == "https" && !parsed.user && valid_port(parsed.port()) && !blocked_host(parsed.hostname())
}

/// No port, or digits only from 0 to 65535.
fn valid_port(port: &[u8]) -> bool {
    port.is_empty()
        || port.len() <= 5 && port.iter().all(u8::is_ascii_digit) && port.iter().fold(0u32, |n, d| n * 10 + u32::from(d - b'0')) <= 65_535
}

/// Whitespace, control characters and the bidi overrides and isolates.
pub(crate) fn has_unsafe_url_char(raw: &str) -> bool {
    raw.chars().any(|c| c <= ' ' || ('\u{7f}'..='\u{9f}').contains(&c) || is_bidi_control(c))
}

fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{61c}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// The characters that change how text reads without showing: the bidi controls, the direction marks,
/// the zero-width and other format characters, the line and paragraph separators, the blank fillers,
/// the variation selectors and the tags.
pub fn is_invisible_rune(c: char) -> bool {
    is_bidi_control(c)
        || matches!(c, '\u{ad}' | '\u{115f}'..='\u{1160}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{2029}')
        || matches!(c, '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}')
        || matches!(c, '\u{e0000}'..='\u{e0fff}')
}

fn blocked_host(host: &[u8]) -> bool {
    // Refused before lower-casing: some letters outside ASCII lower-case into it (the Kelvin sign
    // to `k`).
    if !host.is_ascii() {
        return true;
    }
    let Ok(host) = std::str::from_utf8(host) else { return true };
    let host = host.to_ascii_lowercase();
    let host = host.trim_end_matches('.');
    if host.is_empty() {
        return true;
    }
    if let Some((addr, zoned)) = go_url::parse_ip(host) {
        return zoned || is_blocked_address(addr);
    }
    // A name holds no percent sign or colon: either one left in a decoded host names no host a
    // resolver should see.
    if host.contains(['%', ':']) {
        return true;
    }
    // A host whose last label is a number is an address in a form (decimal, hex, octal, short) this
    // check does not read, so it is refused rather than guessed.
    let last = host.rsplit('.').next().unwrap_or("");
    if numeric_label(last) || !host.contains('.') {
        return true;
    }
    host == "home.arpa" || [".localhost", ".local", ".internal", ".home.arpa"].iter().any(|suffix| host.ends_with(suffix))
}

pub(crate) fn numeric_label(label: &str) -> bool {
    match label.strip_prefix("0x") {
        Some(hex) => hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
        None => !label.is_empty() && label.bytes().all(|b| b.is_ascii_digit()),
    }
}

/// Whether a fetch may not connect to `addr`: unspecified, loopback, private, link-local, CGNAT,
/// multicast or reserved, an IPv4-mapped one of those, or a NAT64, 6to4 or IPv4-compatible IPv6
/// address that carries one. A fetcher calls it on the final address of a connection, after DNS,
/// because the host name alone says nothing about where it points.
pub fn is_blocked_address(addr: IpAddr) -> bool {
    match addr {
        IpAddr::V4(addr) => blocked_ipv4(addr),
        IpAddr::V6(addr) => match addr.to_ipv4_mapped() {
            Some(mapped) => blocked_ipv4(mapped),
            None => blocked_ipv6(addr),
        },
    }
}

/// [`is_blocked_address`] for the address of a socket; an address with a zone is always blocked.
pub fn is_blocked_socket_address(addr: &SocketAddr) -> bool {
    matches!(addr, SocketAddr::V6(v6) if v6.scope_id() != 0) || is_blocked_address(addr.ip())
}

/// Unspecified, private, loopback, CGNAT, link-local, multicast and reserved ranges, the
/// benchmarking range, the IETF protocol block and the documentation and 6to4-relay blocks.
const BLOCKED_IPV4: [([u8; 4], u32); 14] = [
    ([0, 0, 0, 0], 8),
    ([10, 0, 0, 0], 8),
    ([100, 64, 0, 0], 10),
    ([127, 0, 0, 0], 8),
    ([169, 254, 0, 0], 16),
    ([172, 16, 0, 0], 12),
    ([192, 168, 0, 0], 16),
    ([224, 0, 0, 0], 3),
    ([198, 18, 0, 0], 15),
    ([192, 0, 0, 0], 24),
    ([192, 0, 2, 0], 24),
    ([198, 51, 100, 0], 24),
    ([203, 0, 113, 0], 24),
    ([192, 88, 99, 0], 24),
];

fn blocked_ipv4(addr: Ipv4Addr) -> bool {
    let bits = u32::from(addr);
    BLOCKED_IPV4.iter().any(|&(net, len)| (bits ^ u32::from(Ipv4Addr::from(net))) >> (32 - len) == 0)
}

/// Unique local, link-local, multicast, Teredo, documentation, the old site-local range, the
/// discard prefix and the local-use NAT64 prefix.
const BLOCKED_IPV6: [([u16; 3], u32); 8] = [
    ([0xfc00, 0, 0], 7),
    ([0xfe80, 0, 0], 10),
    ([0xff00, 0, 0], 8),
    ([0x2001, 0, 0], 32),
    ([0x2001, 0x0db8, 0], 32),
    ([0xfec0, 0, 0], 10),
    ([0x0100, 0, 0], 64),
    ([0x0064, 0xff9b, 0x0001], 48),
];

fn blocked_ipv6(addr: Ipv6Addr) -> bool {
    let bits = u128::from(addr);
    let prefixed = BLOCKED_IPV6.iter().any(|&([a, b, c], len)| {
        let net = u128::from(a) << 112 | u128::from(b) << 96 | u128::from(c) << 80;
        (bits ^ net) >> (128 - len) == 0
    });
    prefixed || embedded_ipv4(addr.octets()).is_some_and(blocked_ipv4)
}

/// The IPv4 address an IPv6 one carries as a transition address: `::/96` and `::ffff:0:0/96`
/// (`::` and `::1` land here and are refused), the NAT64 prefix `64:ff9b::/96` and 6to4 `2002::/16`.
fn embedded_ipv4(b: [u8; 16]) -> Option<Ipv4Addr> {
    let mapped = b[..10] == [0; 10] && b[10] == b[11] && (b[10] == 0 || b[10] == 0xff);
    let nat64 = b[..4] == [0x00, 0x64, 0xff, 0x9b] && b[4..12] == [0; 8];
    if mapped || nat64 {
        Some(Ipv4Addr::new(b[12], b[13], b[14], b[15]))
    } else if b[..2] == [0x20, 0x02] {
        Some(Ipv4Addr::new(b[2], b[3], b[4], b[5]))
    } else {
        None
    }
}
