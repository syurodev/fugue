use std::net::{Ipv6Addr, SocketAddr, SocketAddrV6};

use crate::{
    classify_badge, classify_image_src, classify_link, image_host, is_blocked_socket_address, is_invisible_rune, is_public_https_url,
    BadgeKind,
};

#[test]
fn a_socket_address_with_a_zone_is_blocked() {
    let public: Ipv6Addr = "2606:4700::1".parse().unwrap();
    assert!(!is_blocked_socket_address(&SocketAddr::V6(SocketAddrV6::new(public, 443, 0, 0))));
    assert!(is_blocked_socket_address(&SocketAddr::V6(SocketAddrV6::new(public, 443, 0, 2))));
    assert!(is_blocked_socket_address(&"127.0.0.1:443".parse().unwrap()));
}

#[test]
fn no_debug_output_carries_an_address() {
    let image = classify_image_src("/home/someone/secret.png");
    assert!(!format!("{image:?}").contains("secret"));
    let badge = classify_badge("https://example.com/secret").unwrap();
    assert!(!format!("{badge:?}").contains("secret"));
    assert!(!format!("{:?}", classify_link("https://example.com/secret")).contains("secret"));
}

#[test]
fn large_and_hostile_input_is_read_without_a_panic() {
    let long = "a".repeat(1 << 20);
    let inputs = [
        format!("https://{long}.com/"),
        format!("https://example.com/{long}"),
        format!("https://{}", "[".repeat(1 << 16)),
        format!("https://[{}", "%25".repeat(1 << 16)),
        format!("https://{}", ":".repeat(1 << 16)),
        format!("https://{}@example.com", "@".repeat(1 << 16)),
        format!("mailto:a@b.c?{}", "&;".repeat(1 << 16)),
        format!("file://{}", "%".repeat(1 << 16)),
        format!("https://example.com/{}", "/".repeat(1 << 20)),
        "é".repeat(1 << 16),
    ];
    for input in &inputs {
        let _ = (is_public_https_url(input), classify_link(input), classify_image_src(input));
        let _ = (classify_badge(input), image_host(input));
    }
}

/// Go folds Unicode here, so it reads the long s as an `s` (ADR 0010).
#[test]
fn only_ascii_letters_name_the_local_host() {
    assert_eq!(classify_image_src("file://LOCALHOST/a").local_path, "/a");
    assert!(classify_image_src("file://localho\u{17f}t/a").local_path.is_empty());
}

/// Characters that change how text reads without showing, listed by hand.
const HIDDEN: &str = "\u{ad}\u{61c}\u{115f}\u{1160}\u{180e}\u{200b}\u{200f}\u{2028}\u{2029}\u{202a}\u{202e}\u{2060}\u{2061}\u{2064}\u{2066}\u{2069}\u{206a}\u{206f}\u{3164}\u{fe00}\u{fe0f}\u{feff}\u{fff9}\u{fffb}\u{e0000}\u{e0001}\u{e0041}\u{e007f}\u{e0fff}";

#[test]
fn no_hidden_character_reaches_a_badge_label() {
    for c in HIDDEN.chars() {
        assert!(is_invisible_rune(c), "U+{:04X}", u32::from(c));
        let encoded: String = c.to_string().bytes().map(|byte| format!("%{byte:02X}")).collect();
        for segment in [format!("a{c}b"), format!("a{encoded}b")] {
            let label = classify_badge(&format!("https://example.com/{segment}")).unwrap().label;
            assert!(!label.contains(c), "U+{:04X} in {label:?}", u32::from(c));
        }
    }
    for c in "a\u{e9}\u{2010}\u{2027}\u{2070}\u{3165}\u{fe10}\u{fff8}\u{fffd}\u{e1000}".chars() {
        assert!(!is_invisible_rune(c), "U+{:04X}", u32::from(c));
    }
}

#[test]
fn an_address_with_an_arabic_letter_mark_is_not_openable() {
    assert!(is_public_https_url("https://example.com/a"));
    assert!(!is_public_https_url("https://example.com/a\u{61c}"));
    assert!(!classify_link("https://example.com/a\u{61c}").openable);
}

#[test]
fn a_zone_a_long_port_and_a_leading_dash_are_refused() {
    assert!(is_public_https_url("https://[2606:4700::1]/"));
    assert!(!is_public_https_url("https://[2606:4700::1%25eth0]/"));
    assert!(is_public_https_url("https://example.com:00443/"));
    assert!(!is_public_https_url("https://example.com:000443/"));
    let kind = |url| classify_badge(url).unwrap().kind;
    assert_eq!(kind("https://a.atlassian.net/browse/AB-3"), BadgeKind::Jira);
    assert_eq!(kind("https://-a.atlassian.net/browse/AB-3"), BadgeKind::Link);
}
