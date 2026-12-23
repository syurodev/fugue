//! Prompt templates (FUG-581), ported from `promptLibraryModel.ts`: the built-in ones and the user's own, bounded in
//! count and length. A file that does not parse gives no templates.

use serde_json::{json, Value};

pub const MAX_CUSTOM_TEMPLATES: usize = 50;
pub const MAX_TEMPLATE_TITLE_CHARS: usize = 80;
pub const MAX_TEMPLATE_BODY_CHARS: usize = 8192;

/// A saved prompt. Title and body are the user's own words: `Debug` shows neither.
#[derive(Clone, PartialEq, Eq)]
pub struct PromptTemplate {
    pub id: String,
    pub title: String,
    pub body: String,
    pub builtin: bool,
}

impl std::fmt::Debug for PromptTemplate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PromptTemplate").field("builtin", &self.builtin).finish_non_exhaustive()
    }
}

const BUILTINS: [(&str, &str, &str); 4] = [
    (
        "builtin-review-pr",
        "Review PR & security",
        "Review the current changes for bugs, tech debt, edge cases, and security vulnerabilities. Propose minimal, clean fixes.",
    ),
    (
        "builtin-fix-tests",
        "Fix failing tests",
        "Run the failing tests, identify the root cause, fix the implementation or test assumptions, and re-verify until green.",
    ),
    (
        "builtin-explain-arch",
        "Explain architecture",
        "Trace the execution flow and key modules involved here, noting invariants, boundaries, and potential bottlenecks.",
    ),
    (
        "builtin-write-tests",
        "Write unit tests",
        "Add focused unit tests covering happy paths, boundary conditions, and error handling for the recently modified code.",
    ),
];

pub fn builtin_templates() -> Vec<PromptTemplate> {
    BUILTINS
        .iter()
        .map(|(id, title, body)| PromptTemplate { id: (*id).into(), title: (*title).into(), body: (*body).into(), builtin: true })
        .collect()
}

fn cut(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

/// A user's template within the limits, or nothing when it has no title or no words.
pub(crate) fn custom_template(id: &str, title: &str, body: &str) -> Option<PromptTemplate> {
    let title = cut(title.trim(), MAX_TEMPLATE_TITLE_CHARS);
    let body = cut(body, MAX_TEMPLATE_BODY_CHARS);
    (!id.is_empty() && !title.is_empty() && !body.trim().is_empty()).then(|| PromptTemplate { id: id.into(), title, body, builtin: false })
}

/// The title a template gets when none is typed: the first line with words.
pub fn default_template_title(text: &str) -> String {
    let first = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("Saved prompt");
    cut(first, MAX_TEMPLATE_TITLE_CHARS)
}

pub(crate) fn parse_templates(bytes: &[u8]) -> Vec<PromptTemplate> {
    let Ok(Value::Array(list)) = serde_json::from_slice(bytes) else { return Vec::new() };
    let field = |item: &Value, name: &str| item.get(name).and_then(Value::as_str).map(str::to_owned);
    list.iter()
        .filter_map(|item| custom_template(&field(item, "id")?, &field(item, "title")?, &field(item, "body")?))
        .take(MAX_CUSTOM_TEMPLATES)
        .collect()
}

pub(crate) fn encode_templates(templates: &[PromptTemplate]) -> Vec<u8> {
    let list: Vec<Value> = templates.iter().map(|t| json!({ "id": t.id, "title": t.title, "body": t.body })).collect();
    Value::Array(list).to_string().into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_keep_their_limits_through_the_file() {
        let many: Vec<PromptTemplate> =
            (0..60).filter_map(|i| custom_template(&i.to_string(), &"t".repeat(200), &"é".repeat(MAX_TEMPLATE_BODY_CHARS + 5))).collect();
        let read = parse_templates(&encode_templates(&many));
        assert_eq!(read.len(), MAX_CUSTOM_TEMPLATES);
        assert_eq!((read[0].title.chars().count(), read[0].body.chars().count()), (80, MAX_TEMPLATE_BODY_CHARS));
    }

    #[test]
    fn a_corrupt_or_strange_file_gives_no_templates_and_bad_entries_are_left_out() {
        for bad in [&b"not json"[..], b"{}", b"[1,2", b""] {
            assert!(parse_templates(bad).is_empty());
        }
        let mixed = br#"[1,{"id":"","title":"a","body":"b"},{"id":"x","title":" ","body":"b"},{"id":"y","title":"ok","body":"b"}]"#;
        assert_eq!(parse_templates(mixed).len(), 1);
    }

    #[test]
    fn a_title_comes_from_the_first_line_with_words_and_debug_shows_no_words() {
        assert_eq!(default_template_title("\n  fix it \nmore"), "fix it");
        assert_eq!(default_template_title(" \n"), "Saved prompt");
        let secret = custom_template("1", "secret title", "secret body").map(|t| format!("{t:?}"));
        assert!(secret.is_some_and(|s| !s.contains("secret")));
    }
}
