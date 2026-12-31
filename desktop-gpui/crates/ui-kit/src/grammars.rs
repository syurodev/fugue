//! What the client changes of the Kit's grammars before one is used (FUG-705).

use std::sync::Once;

use gpui_component::highlighter::{GrammarConfig, LanguageRegistry};

/// A grammar that would hand parts of its text to other grammars does not: the Kit colours those trees with no look at
/// their shape, and one wide tree holds the UI thread for most of a second. A page's parts are read by `code_html.rs`.
const NO_INJECTIONS: [&str; 5] = ["html", "javascript", "rust", "tsx", "typescript"];
/// Markdown keeps this one: emphasis, links and code spans are read by its inline grammar. A fence stays uncoloured.
const MARKDOWN_INLINE: &str = "((inline) @injection.content (#set! injection.language \"markdown_inline\") (#set! injection.combined))";

/// Rust alone keeps its injection, for small texts, under a second name: without it the calls inside `println!`, `vec!`
/// and `assert!` are not coloured. A hostile text of this size takes about 100 ms, at twice it more.
pub(crate) const RUST_WITH_MACROS: &str = "rust_with_macros";
const MAX_MACRO_BYTES: usize = 8 * 1024;

/// The name `text_len` bytes of `grammar` are parsed under. Every parse asks here, so none can come before the grammars
/// are registered: under a name not yet there a text is plain, which tests that run side by side met.
pub(crate) fn parser_name(grammar: &str, text_len: usize) -> &str {
    register_grammars();
    if grammar == "rust" && text_len <= MAX_MACRO_BYTES {
        RUST_WITH_MACROS
    } else {
        grammar
    }
}

/// Registers the grammars as the client uses them. Bash and YAML are newer releases than the Kit's: the shell scanner
/// of tree-sitter-bash 0.23.3 and the YAML scanner of tree-sitter-yaml 0.7.2 overflow their state and stop the process.
pub(crate) fn register_grammars() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let registry = LanguageRegistry::singleton();
        let newer = [
            ("bash", tree_sitter_bash::LANGUAGE, tree_sitter_bash::HIGHLIGHT_QUERY),
            ("yaml", tree_sitter_yaml::LANGUAGE, tree_sitter_yaml::HIGHLIGHTS_QUERY),
        ];
        for (name, language, highlights) in newer {
            registry.register(name, &GrammarConfig::new(name, language.into(), Vec::new(), highlights, "", ""));
        }
        if let Some(whole) = registry.language("rust") {
            registry.register(RUST_WITH_MACROS, &whole);
        }
        for name in NO_INJECTIONS {
            change(registry, name, |config| {
                config.injections = "".into();
                config.injection_languages.clear();
            });
        }
        if let Some(mut xml) = registry.language("html") {
            xml.name = "xml".into();
            registry.register("xml", &xml);
        }
        change(registry, "markdown", |config| {
            config.injections = MARKDOWN_INLINE.into();
            config.injection_languages = vec!["markdown_inline".into()];
        });
        // The Kit keeps the first capture of a node; these queries are written for the last one.
        change(registry, "lua", |config| config.highlights = last(&config.highlights, "(identifier) @variable\n").into());
        change(registry, "java", |config| config.highlights = last(&config.highlights, "(identifier) @variable\n").into());
        change(registry, "sql", |config| config.highlights = sql(&config.highlights).into());
    });
}

fn change(registry: &LanguageRegistry, name: &str, edit: impl FnOnce(&mut GrammarConfig)) {
    if let Some(mut config) = registry.language(name) {
        edit(&mut config);
        registry.register(name, &config);
    }
}

/// `query` with `pattern` moved to its end, so that every other pattern of the node wins over it.
fn last(query: &str, pattern: &str) -> String {
    match query.find(pattern) {
        Some(at) => format!("{}{}\n{pattern}", &query[..at], &query[at + pattern.len()..]),
        None => query.to_owned(),
    }
}

/// The library's query with numbers over the string that every literal is, and with names the themes have.
fn sql(query: &str) -> String {
    let named = query.replace("@float", "@number").replace("@conditional", "@keyword").replace("@storageclass", "@keyword");
    last(&named, "(literal) @string\n")
}
