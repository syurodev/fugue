//! The strict boundary for links that come from outside: CLI login output and an MCP server's sign-in address (DA-E18,
//! ES-04). Ported from `loginUrls.ts`
//! and `safeUrls.ts` with the SSRF host filter of `shared/remoteImage.ts`. Only a public `https:` address
//! may be opened, and only by an explicit click: no credentials, no loopback, private, link-local or
//! internal host, no control or bidi characters. The URL parser has already turned every IPv4 spelling
//! into dotted decimal, so the filter reads typed addresses.

use std::net::{Ipv4Addr, Ipv6Addr};

use url::{Host, Url};

pub const BLOCKED_HTTPS_URL_ERROR: &str = "Only valid public https URLs may be opened.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoginUrl {
    pub url: String,
    pub hostname: String,
}

fn has_unsafe_char(raw: &str) -> bool {
    raw.chars().any(|c| {
        let code = c as u32;
        code <= 0x20 || (0x7f..=0x9f).contains(&code) || (0x202a..=0x202e).contains(&code) || (0x2066..=0x2069).contains(&code)
    })
}

fn blocked_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 0
        || a == 10
        || a == 127
        || (a == 100 && (64..=127).contains(&b))
        || (a == 169 && b == 254)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && b == 168)
        || (224..=239).contains(&a)
        || ip.is_broadcast()
}

fn blocked_ipv6(ip: Ipv6Addr) -> bool {
    let g = ip.segments();
    if ip.is_unspecified() || ip.is_loopback() || (g[0] & 0xfe00) == 0xfc00 || (g[0] & 0xffc0) == 0xfe80 || (g[0] & 0xff00) == 0xff00 {
        return true;
    }
    let embedded = |hi: u16, lo: u16| blocked_ipv4(Ipv4Addr::new((hi >> 8) as u8, (hi & 0xff) as u8, (lo >> 8) as u8, (lo & 0xff) as u8));
    // IPv4-mapped and -compatible, NAT64 and 6to4 carry an IPv4 address that must be public too.
    if g[..5] == [0; 5] && (g[5] == 0xffff || g[5] == 0) {
        return embedded(g[6], g[7]);
    }
    if g[0] == 0x0064 && g[1] == 0xff9b && g[2..6] == [0; 4] {
        return embedded(g[6], g[7]);
    }
    g[0] == 0x2002 && embedded(g[1], g[2])
}

fn blocked_domain(domain: &str) -> bool {
    let host = domain.to_ascii_lowercase();
    let host = host.trim_end_matches('.');
    host.is_empty()
        || !host.contains('.')
        || host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || host == "home.arpa"
        || host.ends_with(".home.arpa")
}

fn parse_safe(raw: &str) -> Option<Url> {
    if raw.is_empty() || has_unsafe_char(raw) || !raw.get(..8)?.eq_ignore_ascii_case("https://") {
        return None;
    }
    let after = &raw[8..];
    let authority = after.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    let public = match url.host()? {
        Host::Domain(domain) => !blocked_domain(domain),
        Host::Ipv4(ip) => !blocked_ipv4(ip),
        Host::Ipv6(ip) => !blocked_ipv6(ip),
    };
    (url.scheme() == "https" && url.username().is_empty() && url.password().is_none() && public).then_some(url)
}

pub fn is_safe_https_url(raw: &str) -> bool {
    parse_safe(raw).is_some()
}

/// The normalised address to open, or the error to show when it is not a public `https:` URL.
pub fn safe_https_target(raw: &str) -> Result<String, &'static str> {
    let normalized = parse_safe(raw).map(String::from).ok_or(BLOCKED_HTTPS_URL_ERROR)?;
    if is_safe_https_url(&normalized) {
        Ok(normalized)
    } else {
        Err(BLOCKED_HTTPS_URL_ERROR)
    }
}

/// The deduplicated public `https:` URLs in untrusted CLI output, in order, with their hostnames. Other
/// schemes, loopback, private and malformed tokens are ignored.
pub fn extract_login_urls(prompt: &str) -> Vec<LoginUrl> {
    let mut out: Vec<LoginUrl> = Vec::new();
    for token in prompt.split(|c: char| c.is_whitespace() || "\"'<>()[]{}".contains(c)) {
        let candidate = token.trim_end_matches(['.', ',', ';', ':', '!', '?']);
        if out.iter().any(|u| u.url == candidate) {
            continue;
        }
        if let Some(url) = parse_safe(candidate) {
            out.push(LoginUrl { url: candidate.to_owned(), hostname: url.host_str().unwrap_or_default().to_owned() });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_public_https_including_oauth_urls_with_a_localhost_redirect() {
        for ok in [
            "https://claude.ai/oauth/authorize?code=true",
            "HTTPS://claude.ai/oauth/authorize?redirect_uri=http://localhost:54545/callback&state=abc",
            "https://auth.openai.com/device",
        ] {
            assert!(is_safe_https_url(ok), "{ok}");
        }
    }

    #[test]
    fn rejects_unsafe_or_non_public_urls() {
        for bad in [
            "",
            "http://claude.ai/login",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,<script>1</script>",
            "vscode://open",
            "https://localhost/login",
            "https://localhost:8443/login",
            "https://sub.localhost/login",
            "https://127.0.0.1/login",
            "https://127.0.0.1:8443/callback",
            "https://[::1]/login",
            "https://[::ffff:127.0.0.1]/login",
            "https://10.0.0.1/admin",
            "https://172.16.0.5/login",
            "https://192.168.1.1/router",
            "https://169.254.169.254/latest/meta-data/",
            "https://100.64.0.1/internal",
            "https://[fe80::1]/login",
            "https://[fc00::1]/login",
            "https://intranet/login",
            "https://printer.local/login",
            "https://service.internal/login",
            "https://box.home.arpa/login",
            "https://user@claude.ai/login",
            "https://claude.ai\\path",
            "https://claude.ai/\u{202E}spoof",
            "https://claude.ai/\nline",
            "not a url",
        ] {
            assert!(!is_safe_https_url(bad), "{bad:?}");
        }
    }

    #[test]
    fn extracts_only_deduplicated_public_https_urls_with_hostnames_in_order() {
        let prompt = [
            "Visit \"https://claude.ai/oauth/authorize?redirect_uri=http://localhost:54545/cb.\"",
            "Blocked loopback: https://127.0.0.1:8080/steal",
            "Blocked private: https://192.168.1.10/login",
            "Blocked scheme: http://claude.ai/insecure javascript:alert(1) file:///etc/passwd",
            "Second host: (https://console.anthropic.com/login)",
            "Duplicate: https://claude.ai/oauth/authorize?redirect_uri=http://localhost:54545/cb",
        ]
        .join("\n");
        let found = extract_login_urls(&prompt);
        let shape: Vec<_> = found.iter().map(|u| (u.url.as_str(), u.hostname.as_str())).collect();
        assert_eq!(
            shape,
            [
                ("https://claude.ai/oauth/authorize?redirect_uri=http://localhost:54545/cb", "claude.ai"),
                ("https://console.anthropic.com/login", "console.anthropic.com")
            ]
        );
    }

    #[test]
    fn refuses_to_open_a_blocked_address_and_normalises_a_public_one() {
        for bad in
            ["javascript:alert(1)", "https://127.0.0.1:8443/steal", "https://169.254.169.254/latest/meta-data/", "http://claude.ai/login"]
        {
            assert_eq!(safe_https_target(bad), Err(BLOCKED_HTTPS_URL_ERROR), "{bad}");
        }
        assert_eq!(
            safe_https_target("https://claude.ai/oauth/authorize?code=true").as_deref(),
            Ok("https://claude.ai/oauth/authorize?code=true")
        );
    }
}
