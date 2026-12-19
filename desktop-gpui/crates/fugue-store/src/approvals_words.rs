//! The sentence a failed answer shows, chosen from the host's public error code and nothing else: the host's own message never
//! reaches a screen. These are error fallbacks, not wording about risk or about what an answer does (the host's card says that).

/// The sentence under a card for a failed answer.
pub fn answer_failure_text(code: &str) -> &'static str {
    match code {
        "unavailable" => "The host is not reachable. Click again when it is back.",
        "host.unavailable" => "The host is not ready. Try again in a moment.",
        "deadline_exceeded" => "The host is still working on this. Click again to check.",
        "interaction.not_found" | "interaction.already_answered" | "interaction.stale_incarnation" => {
            "This request is no longer waiting. It will go away."
        }
        "interaction.option_not_offered" => "The host no longer offers that answer. Choose another.",
        "vault.locked" => "The vault is locked. Unlock it, then answer again.",
        "rate_limited" | "resource_exhausted" => "Rate limit reached. Wait a moment, then try again.",
        _ => "The host refused this answer. Try again.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_call_says_to_click_again_and_an_unknown_code_blames_the_answer() {
        assert!(answer_failure_text("unavailable").contains("Click again"));
        assert!(answer_failure_text("deadline_exceeded").contains("still working"));
        assert!(answer_failure_text("interaction.already_answered").contains("no longer waiting"));
        assert!(answer_failure_text("something.new").contains("refused this answer"));
    }
}
