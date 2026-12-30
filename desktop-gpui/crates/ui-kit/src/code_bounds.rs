//! What of a text may be handed to a grammar at all. The grammars are C code in the client's process: one can stop the
//! whole process, which nothing can catch. Every user of a grammar asks here first. Found in FUG-705.

/// A text over this stays plain: a block is parsed on the UI thread.
const MAX_BYTES: usize = 96 * 1024;
/// The same for a grammar that hands parts of its text to other grammars, whose trees cannot be looked at.
const MAX_HOST_BYTES: usize = 16 * 1024;

/// True if `text` may be handed to `grammar`, the Kit's name of one.
pub fn parsable(grammar: &str, text: &str) -> bool {
    let limit = if matches!(grammar, "markdown" | "html") { MAX_HOST_BYTES } else { MAX_BYTES };
    text.len() <= limit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_over_its_limit_is_not_parsed() {
        assert!(parsable("rust", &"a".repeat(MAX_BYTES)));
        assert!(!parsable("rust", &"a".repeat(MAX_BYTES + 1)));
        for host in ["markdown", "html"] {
            assert!(!parsable(host, &"a".repeat(MAX_HOST_BYTES + 1)), "{host}");
        }
    }
}
