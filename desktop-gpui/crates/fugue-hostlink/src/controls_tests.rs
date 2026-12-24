use super::*;

#[test]
fn outside_names_are_bounded_and_a_name_the_host_would_refuse_cannot_be_sent() {
    let long = "x".repeat(4000);
    let server = McpServer::new(&long, "connected");
    assert_eq!(server.name, "", "over the host's limit: listed, never sent back");
    assert_eq!(server.label.chars().count(), MAX_LABEL_CHARS + 1);
    let broken = McpServer::new("a\nb\u{7}", "failed");
    assert_eq!((broken.name.as_str(), broken.label.as_str()), ("", "a b "));
    assert_eq!(McpServer::new("git hub", "x").name, "git hub");
}

#[test]
fn the_server_and_category_lists_are_capped() {
    let many = (0..500).map(|i| pb::McpServerStatus { name: format!("s{i}"), status: "connected".into() }).collect();
    assert_eq!(servers(many).len(), MAX_MCP_SERVERS);
    let categories = (0..500).map(|i| pb::ContextUsageCategory { name: format!("c{i}"), tokens: -5, deferred: false }).collect();
    let usage = ContextUsage::from(pb::GetContextUsageResponse { categories, ..Default::default() });
    assert_eq!(usage.categories.len(), MAX_CONTEXT_CATEGORIES);
    assert_eq!(usage.categories[0].tokens, 0);
}

#[test]
fn a_status_word_maps_to_a_state_and_an_unknown_one_is_not_kept() {
    for (word, state) in [
        ("connected", McpState::Connected),
        ("PENDING", McpState::Connecting),
        ("needs_auth", McpState::NeedsAuth),
        ("needs-authentication", McpState::NeedsAuth),
        ("error", McpState::Failed),
        ("disabled", McpState::Disabled),
        ("<script>", McpState::Unknown),
    ] {
        assert_eq!(McpState::parse(word), state, "{word}");
    }
}

#[test]
fn the_percentage_is_the_hosts_else_the_share_of_the_window_and_stays_in_range() {
    assert_eq!(percent(41.6, 0, 0), 42);
    assert_eq!(percent(0.0, 50_000, 200_000), 25);
    assert_eq!(percent(f64::NAN, 1, 0), 0);
    assert_eq!(percent(900.0, 0, 0), 100);
    let off = ContextUsage::from(pb::GetContextUsageResponse { auto_compact_at: 10, ..Default::default() });
    assert_eq!(off.auto_compact_at, 0, "auto compact is off");
}

#[test]
fn the_callback_and_the_sign_in_address_never_show_in_a_debug_line() {
    let secret = "http://localhost:1/cb?code=SECRET";
    let callback = CallbackUrl::new(format!("  {secret}\n"));
    assert!(callback.is_valid());
    let request = pb::SubmitSessionMcpOAuthCallbackRequest { callback_url: secret.into(), ..Default::default() };
    let response = pb::AuthenticateSessionMcpResponse { auth_url: secret.into(), callback_expected: true };
    let auth = McpAuth::new(secret.into(), true);
    for shown in [format!("{callback:?}"), format!("{request:?}"), format!("{response:?}"), format!("{auth:?}")] {
        assert!(!shown.contains("SECRET"), "{shown}");
    }
}

#[test]
fn a_callback_over_the_hosts_limit_or_with_a_control_character_is_refused_before_sending() {
    assert!(!CallbackUrl::new("   ".into()).is_valid());
    assert!(!CallbackUrl::new("a".repeat(MAX_CALLBACK_URL_BYTES + 1)).is_valid());
    assert!(!CallbackUrl::new("a\tb".into()).is_valid());
    assert!(McpAuth::new("u".repeat(MAX_AUTH_URL_BYTES + 1), false).url.is_empty());
}
