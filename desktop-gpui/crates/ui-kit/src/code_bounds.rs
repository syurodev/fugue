//! What of a text may be handed to a grammar at all. The grammars are C code in the client's process: one can stop the
//! whole process, which nothing can catch. Every user of a grammar asks here first. Found in FUG-705.

/// A text over this stays plain: a block is parsed on the UI thread.
const MAX_BYTES: usize = 96 * 1024;

/// True if `text` may be handed to `grammar`, the Kit's name of one.
///
/// A shell text with `<<` is never parsed. The shell scanner of tree-sitter-bash 0.23.3 saves its open here-documents
/// in 1024 bytes and checks four bytes short. Its list grows when the parser reads one `<<` again, and nothing but the
/// end of a here-document shortens it, so no count of the `<<` in a text bounds it. Without `<<` the list stays empty.
pub fn parsable(grammar: &str, text: &str) -> bool {
    text.len() <= MAX_BYTES && (grammar != "bash" || !text.contains("<<"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_over_its_limit_is_not_parsed() {
        assert!(parsable("rust", &"a".repeat(MAX_BYTES)));
        assert!(!parsable("rust", &"a".repeat(MAX_BYTES + 1)));
    }

    #[test]
    fn a_shell_text_that_could_open_a_here_document_is_not_parsed() {
        assert!(parsable("bash", "cat < a > b; echo $((1 < 2))"));
        for text in ["cat <<EOF", "cat <<-'END'", "x=$(cat <<\"E\")", "`cat <<\\E`", "cat <<\n E", "cat <<< a", "echo $((1<<2))"] {
            assert!(!parsable("bash", text), "{text}");
        }
        assert!(parsable("rust", "let a = 1 << 2;"));
    }
}
