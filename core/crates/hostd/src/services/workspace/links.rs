//! What a click in a Markdown file may do (FUG-496). The text is untrusted, so the host reads it as it reads a
//! message, with the same policy and the same bounds, and names every target itself: a client joins and guesses
//! no path.
//!
//! Callers: `files.rs`.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use fugue_proto::generated::fugue::workspace::v1 as pb;
use fugue_transcript::{annotate_text, FileRef, FILE_REF_LINK};
use fugue_workspace::files::{LocalContent, LocalFile};

/// The links and file references of `file`; empty for anything but the text of a Markdown file.
pub(super) fn of(file: &LocalFile) -> Vec<pb::LocalFileLink> {
    let LocalContent::Text { content, .. } = &file.content else { return Vec::new() };
    if file.language != "markdown" {
        return Vec::new();
    }
    let Some(found) = annotate_text(content, false) else { return Vec::new() };
    let folder = Path::new(&file.resolved_path).parent().unwrap_or(Path::new("/"));
    let web = found.links.iter().filter(|link| link.kind != "blocked").map(|link| pb::LocalFileLink {
        kind: "web".to_owned(),
        text: link.url.clone(),
        openable: link.openable,
        ..Default::default()
    });
    let mut seen = HashSet::new();
    let files = found.file_refs.iter().filter_map(|named| {
        let kind = if named.kind == FILE_REF_LINK { "file" } else { "code" };
        seen.insert((kind, &named.text)).then(|| target(folder, kind, &named.text, &named.file)).flatten()
    });
    web.chain(files).collect()
}

fn target(folder: &Path, kind: &str, text: &str, file: &FileRef) -> Option<pb::LocalFileLink> {
    Some(pb::LocalFileLink {
        kind: kind.to_owned(),
        text: text.to_owned(),
        path: beside(folder, &file.path)?,
        line: u64::try_from(file.line).unwrap_or(0),
        line_end: u64::try_from(file.line_end).unwrap_or(0),
        ..Default::default()
    })
}

/// `path` as written in a file of `folder`. An absolute or `~` path stays as it is, and the read judges it; a
/// relative one is joined to the folder, where `..` takes a name away.
fn beside(folder: &Path, path: &str) -> Option<String> {
    if path.starts_with('/') || path.starts_with("~/") {
        return Some(path.to_owned());
    }
    let mut out = PathBuf::from(folder);
    for part in Path::new(path).components() {
        match part {
            Component::Normal(name) => out.push(name),
            Component::ParentDir => {
                out.pop();
            }
            _ => {}
        }
    }
    out.into_os_string().into_string().ok()
}

#[cfg(test)]
mod tests {
    use fugue_workspace::files::OpenAction;

    use super::*;

    fn file(language: &'static str, content: &str) -> LocalFile {
        LocalFile {
            content: LocalContent::Text { content: content.to_owned(), total_lines: 1, truncated: false },
            mtime_ns: 1,
            open_action: OpenAction::Open,
            size: 1,
            language,
            resolved_path: "/w/docs/plan.md".to_owned(),
            root_relative_path: String::new(),
        }
    }

    fn listed(text: &str) -> Vec<(String, String, bool, String, u64, u64)> {
        of(&file("markdown", text)).into_iter().map(|l| (l.kind, l.text, l.openable, l.path, l.line, l.line_end)).collect()
    }

    #[test]
    fn a_target_is_resolved_against_the_folder_of_the_file() {
        let row =
            |kind: &str, text: &str, path: &str, line, line_end| (kind.to_owned(), text.to_owned(), false, path.to_owned(), line, line_end);
        let found = listed("[a](other.md) [b](../src/a.rs#L3-L9) [c](~/d/n.md:7) `./sub/b.toml:2` [d](/etc/x.conf) `./sub/b.toml:2`");
        assert_eq!(
            found,
            [
                row("file", "other.md", "/w/docs/other.md", 0, 0),
                row("file", "../src/a.rs#L3-L9", "/w/src/a.rs", 3, 9),
                row("file", "~/d/n.md:7", "~/d/n.md", 7, 0),
                row("file", "/etc/x.conf", "/etc/x.conf", 0, 0),
                row("code", "./sub/b.toml:2", "/w/docs/sub/b.toml", 2, 0),
            ]
        );
        assert_eq!(listed("[up](../../../../../a.md)")[0].3, "/a.md", "no further than the top");
    }

    #[test]
    fn only_a_web_or_mail_link_is_openable_and_a_blocked_one_is_not_listed() {
        let found = listed("[a](https://a.test/x) [b](javascript:alert(1)) [c](file:///etc/passwd) [d](#top) ![i](p.png)");
        assert_eq!(found, [("web".to_owned(), "https://a.test/x".to_owned(), true, String::new(), 0, 0)]);
    }

    #[test]
    fn only_a_markdown_file_is_read_for_links() {
        assert!(of(&file("rust", "[a](other.md)")).is_empty());
    }

    #[test]
    fn a_file_full_of_links_gives_a_bounded_list() {
        let text: String = (0..).map(|i| format!("[a](f{i}.md) `g{i}.md` [w](https://a.test/{i}) ")).take(30_000).collect();
        assert!(text.len() > 1 << 20);
        let found = of(&file("markdown", &text));
        // The caps of a message: 64 links and 128 names of files.
        assert!(found.len() <= 64 + 128, "{}", found.len());
    }
}
