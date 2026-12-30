//! What of a text may be handed to a grammar at all. The grammars are C code in the client's process: one can stop the
//! whole process, which nothing can catch. Every user of a grammar asks here first. Found in FUG-705.

/// A text over this stays plain: a block is parsed on the UI thread.
const MAX_BYTES: usize = 96 * 1024;
/// The same for Markdown, which hands its inline text to another grammar, whose tree cannot be looked at.
const MAX_HOST_BYTES: usize = 16 * 1024;
/// The most `$` of a SQL text. tree-sitter-sequel 0.3.13 leaks a kilobyte where a `$$` or `$tag$` stands inside a text
/// of the same tag, and a streamed text is parsed again and again. Room for a migration of some thirty functions.
const MAX_SQL_DOLLARS: usize = 128;

/// True if `text` may be handed to `grammar`, the Kit's name of one.
pub fn parsable(grammar: &str, text: &str) -> bool {
    let limit = if grammar == "markdown" { MAX_HOST_BYTES } else { MAX_BYTES };
    text.len() <= limit && (grammar != "sql" || text.bytes().filter(|&byte| byte == b'$').count() <= MAX_SQL_DOLLARS)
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

    #[test]
    fn a_sql_text_with_more_dollars_than_a_migration_has_is_not_parsed() {
        let function = "create function f() returns int as $$ select 1 $$ language sql;\n";
        assert!(parsable("sql", &function.repeat(32)));
        assert!(!parsable("sql", &format!("{}$", function.repeat(32))));
        assert!(parsable("bash", &"$".repeat(1000)));
    }
}
