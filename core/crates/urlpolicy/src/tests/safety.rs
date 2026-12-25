use std::net::{Ipv6Addr, SocketAddr, SocketAddrV6};

use crate::{classify_badge, classify_image_src, classify_link, image_host, is_blocked_socket_address, is_public_https_url};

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
