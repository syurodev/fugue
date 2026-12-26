use super::*;

/// The store refuses any other word, so that only the code can be asked about one.
#[test]
fn a_mode_that_is_empty_or_unknown_asks() {
    for (word, mode) in [("plan", ApprovalMode::Plan), ("auto", ApprovalMode::Auto), ("full", ApprovalMode::Full)] {
        assert_eq!(mode_of(word), mode);
    }
    for word in ["ask", "", "sometimes", "Full", "auto "] {
        assert_eq!(mode_of(word), ApprovalMode::Ask, "{word:?}");
    }
}

#[test]
fn a_failure_is_never_answered_without_words() {
    for empty in ["", " \n"] {
        assert_eq!(stopped(empty).text, "the tool call failed", "{empty:?}");
    }
    assert_eq!(stopped("no").text, "no");
}
