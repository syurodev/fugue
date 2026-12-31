//! What of a text may be handed to a grammar at all. The grammars are C code: one can stop the whole process, which
//! nothing can catch. A block of the chat is parsed in the client's own, a file of the Code slot in a child that may
//! die. Every user of a grammar asks here first. Found in FUG-705.

/// A block over this stays plain: it is parsed on the UI thread. Counted after `code_cut`.
pub(crate) const MAX_BYTES: usize = 96 * 1024;
/// A file in the Code slot over this stays plain: it is read by a child process, but the app holds the text and its
/// colours.
pub(crate) const MAX_FILE_BYTES: usize = 512 * 1024;
/// A TypeScript block over this stays plain: of `a<a,` repeated the grammar takes memory with the square of its
/// length, and stops asking the time (FUG-714; 8 KiB of it measured, 64 KiB took 5 GB).
const MAX_TYPED_BLOCK_BYTES: usize = 8 * 1024;

/// What a block of the chat may be, in bytes.
pub(crate) fn block_limit(grammar: &str) -> usize {
    if matches!(grammar, "typescript" | "tsx") {
        MAX_TYPED_BLOCK_BYTES
    } else {
        MAX_BYTES
    }
}

/// The same for Markdown, which hands its inline text to another grammar, whose tree cannot be looked at.
const MAX_HOST_BYTES: usize = 16 * 1024;
/// The most `$` of a SQL text. tree-sitter-sequel 0.3.13 leaks a kilobyte where a `$$` or `$tag$` stands inside a text
/// of the same tag, and a streamed text is parsed again and again. Room for a migration of some thirty functions.
const MAX_SQL_DOLLARS: usize = 128;

/// Why a text stays plain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plain {
    TooLarge,
    /// Its parse was given up.
    TooSlow,
    /// A node of its tree is too wide or too deep to colour.
    Shape,
    Dollars,
    TooMuchMemory,
    /// The process that reads files ended, or answered what cannot be right.
    Failed,
}

/// Every reason, for its number on the wire: one more than its place here.
const REASONS: [Plain; 6] = [Plain::TooLarge, Plain::TooSlow, Plain::Shape, Plain::Dollars, Plain::TooMuchMemory, Plain::Failed];

impl Plain {
    pub(crate) fn code(self) -> u8 {
        REASONS.iter().position(|reason| *reason == self).map_or(0, |at| at as u8 + 1)
    }

    pub(crate) fn of_code(code: u8) -> Option<Self> {
        REASONS.get(usize::from(code).checked_sub(1)?).copied()
    }

    pub(crate) fn said(self) -> &'static str {
        match self {
            Self::TooLarge => "No colours: the file is too large.",
            Self::TooSlow => "No colours: the file takes too long to read.",
            Self::Shape => "No colours: the file is nested too deeply or has too many parts in one place.",
            Self::Dollars => "No colours: the file has too many $ quotes.",
            Self::TooMuchMemory => "No colours: reading the file takes too much memory.",
            Self::Failed => "No colours: the file could not be read.",
        }
    }
}

/// Whether `text` may be handed to `grammar`, the Kit's name of one, up to `limit` bytes.
pub(crate) fn allowed(grammar: &str, text: &str, limit: usize) -> Result<(), Plain> {
    let limit = if grammar == "markdown" { MAX_HOST_BYTES } else { limit };
    if text.len() > limit {
        return Err(Plain::TooLarge);
    }
    if grammar == "sql" && text.bytes().filter(|&byte| byte == b'$').count() > MAX_SQL_DOLLARS {
        return Err(Plain::Dollars);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsable(grammar: &str, text: &str) -> bool {
        allowed(grammar, text, MAX_BYTES).is_ok()
    }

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
