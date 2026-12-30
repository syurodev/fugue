//! Which grammar colours a piece of code (FUG-705): by the tag of a fenced block, or by the name of a file.
//! One table for the transcript and the Code slot. What is not in it is drawn plain.

use std::sync::Once;

use gpui_component::highlighter::{GrammarConfig, LanguageRegistry};

/// One grammar of the Kit: its name there, the tags that ask for it, the extensions and the whole file names.
struct Grammar {
    name: &'static str,
    tags: &'static [&'static str],
    extensions: &'static [&'static str],
    files: &'static [&'static str],
}

const fn grammar(
    name: &'static str,
    tags: &'static [&'static str],
    extensions: &'static [&'static str],
    files: &'static [&'static str],
) -> Grammar {
    Grammar { name, tags, extensions, files }
}

const GRAMMARS: [Grammar; 17] = [
    grammar("bash", &["bash", "sh", "shell", "zsh"], &["sh", "bash", "zsh"], &[".bashrc", ".bash_profile", ".profile", ".zshrc"]),
    grammar("css", &["css"], &["css"], &[]),
    grammar("go", &["go", "golang"], &["go"], &[]),
    grammar("html", &["html", "htm", "xhtml"], &["html", "htm", "xhtml"], &[]),
    grammar("java", &["java"], &["java"], &[]),
    grammar("javascript", &["javascript", "js", "jsx", "mjs", "cjs", "node"], &["js", "jsx", "mjs", "cjs"], &[]),
    grammar("json", &["json", "jsonc"], &["json", "jsonc"], &[".babelrc", ".eslintrc"]),
    grammar("lua", &["lua"], &["lua"], &[]),
    grammar("markdown", &["markdown", "md", "mdx"], &["md", "markdown", "mdx"], &[]),
    grammar("python", &["python", "python3", "py", "pyi"], &["py", "pyi"], &[]),
    grammar("rust", &["rust", "rs"], &["rs"], &[]),
    grammar("sql", &["sql", "mysql", "postgresql", "postgres", "plpgsql", "sqlite"], &["sql"], &[]),
    grammar("toml", &["toml"], &["toml"], &["cargo.lock", "poetry.lock"]),
    grammar("tsx", &["tsx"], &["tsx"], &[]),
    grammar("typescript", &["typescript", "ts", "mts", "cts"], &["ts", "mts", "cts"], &[]),
    grammar("yaml", &["yaml", "yml"], &["yaml", "yml"], &[]),
    grammar("text", &["text", "plain", "plaintext", "txt"], &["txt"], &[]),
];

/// Registers the grammars that are ours and not the Kit's, newer releases of the same libraries: the shell scanner of
/// tree-sitter-bash 0.23.3 and the YAML scanner of tree-sitter-yaml 0.7.2 overflow their state and stop the process.
pub(crate) fn register_newer_grammars() {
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
    });
}

/// The grammar of a fenced block's tag, whatever its case and whatever follows a comma or a brace
/// (`rust,ignore`, `ts{1-3}`). `None`: the block is plain.
pub fn grammar_of_tag(tag: &str) -> Option<&'static str> {
    let tag = tag.split([',', '{']).next().unwrap_or_default().trim().to_ascii_lowercase();
    GRAMMARS.iter().find(|g| g.tags.contains(&tag.as_str())).map(|g| g.name).filter(|name| *name != "text")
}

/// The grammar of a file by its path: by its whole name first, then its extension. `None`: the file is plain.
pub fn grammar_of_file(path: &str) -> Option<&'static str> {
    let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
    let extension = name.rsplit_once('.').map(|(_, extension)| extension);
    let by_name = GRAMMARS.iter().find(|g| g.files.contains(&name.as_str()));
    let found = by_name.or_else(|| GRAMMARS.iter().find(|g| extension.is_some_and(|e| g.extensions.contains(&e))));
    found.map(|g| g.name).filter(|name| *name != "text")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_names_its_grammar_and_an_unknown_one_is_plain() {
        for (tag, name) in [("Java", "java"), ("jsx", "javascript"), ("ts{1,3}", "typescript"), ("yml", "yaml"), ("rust,ignore", "rust")] {
            assert_eq!(grammar_of_tag(tag), Some(name), "{tag}");
        }
        for tag in ["", "text", "mermaid", "dockerfile", "brainfuck"] {
            assert_eq!(grammar_of_tag(tag), None, "{tag}");
        }
    }

    #[test]
    fn a_file_is_known_by_its_name_or_its_extension() {
        let cases = [("src/App.TSX", "tsx"), ("a/Cargo.lock", "toml"), ("/home/x/.zshrc", "bash"), ("templates/d.yaml", "yaml")];
        for (path, name) in cases {
            assert_eq!(grammar_of_file(path), Some(name), "{path}");
        }
        for path in ["go.mod", "Makefile", "Dockerfile", "a.java/README", "notes.txt", ""] {
            assert_eq!(grammar_of_file(path), None, "{path}");
        }
    }

    /// Each tag, extension and file name asks for one grammar only, and the build has that grammar.
    #[test]
    fn the_table_has_no_duplicate_and_names_built_grammars() {
        let lists: [fn(&Grammar) -> &'static [&'static str]; 3] = [|g| g.tags, |g| g.extensions, |g| g.files];
        for list in lists {
            let mut all: Vec<&str> = GRAMMARS.iter().flat_map(|g| list(g).iter().copied()).collect();
            let count = all.len();
            all.sort_unstable();
            all.dedup();
            assert_eq!(all.len(), count);
        }
        register_newer_grammars();
        for g in &GRAMMARS {
            let built = LanguageRegistry::singleton().language(g.name).map(|config| config.name);
            assert_eq!(built.as_deref(), Some(g.name), "{}", g.name);
        }
    }
}
