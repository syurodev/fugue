//! What of a text may be handed to a grammar at all. The grammars are C code in the client's process: one can stop the
//! whole process, which nothing can catch. Every user of a grammar asks here first. Found in FUG-705.

/// A text over this stays plain: a block is parsed on the UI thread.
const MAX_BYTES: usize = 96 * 1024;
/// The same for Markdown, which hands its inline text to another grammar, whose tree cannot be looked at.
const MAX_HOST_BYTES: usize = 16 * 1024;

/// True if `text` may be handed to `grammar`, the Kit's name of one.
pub fn parsable(grammar: &str, text: &str) -> bool {
    let limit = if grammar == "markdown" { MAX_HOST_BYTES } else { MAX_BYTES };
    text.len() <= limit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_over_its_limit_is_not_parsed() {
        assert!(parsable("rust", &"a".repeat(MAX_BYTES)));
        assert!(!parsable("rust", &"a".repeat(MAX_BYTES + 1)));
        assert!(!parsable("markdown", &"a".repeat(MAX_HOST_BYTES + 1)));
    }
}
