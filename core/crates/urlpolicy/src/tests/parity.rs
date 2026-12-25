use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use crate::{
    classify_badge, classify_image_src, classify_link, go_url, image_host, is_blocked_address, is_invisible_rune, is_public_https_url, Kind,
};

#[derive(Deserialize)]
struct Vectors {
    urls: Vec<UrlCase>,
    addresses: Vec<AddressCase>,
}

#[derive(Debug, Default, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
struct UrlCase {
    #[serde(rename = "in")]
    input: String,
    public: bool,
    link: String,
    image: String,
    path: String,
    badge: String,
    label: String,
    host: String,
}

#[derive(Deserialize)]
struct AddressCase {
    #[serde(rename = "in")]
    input: String,
    #[serde(default)]
    parses: bool,
    #[serde(default)]
    blocked: bool,
}

fn vectors() -> Vectors {
    serde_json::from_str(include_str!("../../testdata/parity.json")).unwrap()
}

fn actual(input: &str) -> UrlCase {
    let mut case = UrlCase { input: input.to_string(), public: is_public_https_url(input), ..UrlCase::default() };
    let link = classify_link(input);
    if link.kind != Kind::Blocked {
        let flags = [(link.openable, " open"), (link.public_https, " public")];
        case.link = flags.iter().fold(link.kind.as_str().to_string(), |out, (on, word)| if *on { out + word } else { out });
    }
    let image = classify_image_src(input);
    if image.kind != Kind::Blocked {
        case.image = format!("{}{}", image.kind.as_str(), if image.allowed { " allowed" } else { "" });
        case.path = image.local_path;
    }
    if let Some(badge) = classify_badge(input) {
        case.badge = badge.kind.as_str().to_string();
        case.label = badge.label;
    }
    case.host = image_host(input).unwrap_or_default();
    case
}

/// Where this crate is stricter than the Go package on purpose (ADR 0010): Go's answer, narrowed
/// by one of four rules. Everything else matches Go exactly.
fn stricter(mut go: UrlCase) -> UrlCase {
    // A file path that does not decode to text, or holds a NUL, is no path.
    if go.path.contains(['\0', '\u{fffd}']) {
        go.path.clear();
    }
    // No invisible or control character reaches a label: a literal one is dropped, and a segment
    // that decodes to one is shown as written.
    let hidden = |c: char| c.is_control() || is_invisible_rune(c);
    if go.label.chars().any(hidden) {
        go.label = if go.input.chars().any(hidden) {
            go.label.chars().filter(|&c| !hidden(c)).collect()
        } else {
            go.input.split_once("://").map_or_else(String::new, |(_, rest)| rest.to_string())
        };
    }
    // The Kelvin sign and the dotted capital I lower-case into ASCII, which Go does before it
    // looks for letters outside ASCII.
    let folded = |text: &str| text.contains(['\u{212a}', '\u{130}']);
    if go.input.starts_with("ma\u{130}lto") {
        go.link.clear();
    }
    let trimmed = go.input.trim();
    let rest = trimmed.split_once("://").map(|(_, rest)| rest).or_else(|| trimmed.strip_prefix("//"));
    let authority = rest.and_then(|rest| rest.split(['/', '?', '#']).next()).unwrap_or("");
    let lookalike = folded(authority);
    if lookalike {
        go.badge.clear();
        go.label.clear();
        go.host.clear();
    }
    // A percent sign left in a decoded host names no host.
    if lookalike || go.host.contains('%') || authority.contains("%25") {
        go.public = false;
        go.link = go.link.replace(" public", "");
        go.image = go.image.replace(" allowed", "");
    }
    go
}

#[test]
fn every_url_vector_matches_go_or_is_stricter_as_recorded() {
    let vectors = vectors();
    assert!(vectors.urls.len() > 1000);
    let differences: Vec<String> = vectors
        .urls
        .into_iter()
        .filter_map(|go| {
            let got = actual(&go.input);
            // Whatever else differs, nothing Go refuses is accepted.
            let widened = got.public && !go.public
                || got.link.contains(" open") && !go.link.contains(" open")
                || got.image.contains(" allowed") && !go.image.contains(" allowed")
                || !got.badge.is_empty() && go.badge.is_empty()
                || !got.path.is_empty() && go.path.is_empty();
            assert!(!widened, "accepts what Go refuses: {:?}\n go {go:?}\n rust {got:?}", go.input);
            let want = stricter(go);
            (got != want).then(|| format!("{:?}\n  want {want:?}\n  got  {got:?}", got.input))
        })
        .collect();
    assert!(differences.is_empty(), "{} differences:\n{}", differences.len(), differences.join("\n"));
}

#[test]
fn every_address_vector_matches_go() {
    for case in vectors().addresses {
        let parsed: Option<(IpAddr, bool)> = go_url::parse_ip(&case.input);
        assert_eq!(parsed.is_some(), case.parses, "parses {:?}", case.input);
        if let Some((addr, zoned)) = parsed {
            // A zone always blocks a socket address, so only the unzoned ones have a range verdict.
            if !zoned {
                assert_eq!(is_blocked_address(addr), case.blocked, "blocked {:?}", case.input);
            }
        }
    }
}
