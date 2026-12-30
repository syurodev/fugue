//! What a click on a link of a Markdown file may do (FUG-496). The client draws the file with its own parser, so it
//! has the destination of the link as written; the host says what that means. The text is untrusted: a file is
//! looked at under the rules of any read, and a client joins and guesses no path.
//!
//! Callers: `files.rs`.

use std::path::{Component, Path, PathBuf};

use fugue_proto::generated::fugue::workspace::v1 as pb;
use fugue_transcript::split_link;
use fugue_urlpolicy::{classify_link, path_unescape, Kind as LinkKind};
use fugue_workspace::{Kind, Result, Workspace, Workspaces};

/// The longest destination looked at.
const MAX_DESTINATION: usize = 4096;

const UNUSABLE: &str = "This link is not a usable address.";
const OTHER_SCHEME: &str = "Only files and web addresses can be opened.";
const OTHER_HOME: &str = "Files in another user's home cannot be opened.";

#[derive(Debug, PartialEq, Eq)]
enum Destination {
    Web(String),
    /// A place in the file the link stands in.
    Anchor,
    File {
        path: String,
        line: i64,
        line_end: i64,
    },
    Refused(&'static str),
}

fn has_scheme(text: &str) -> bool {
    let Some((scheme, _)) = text.split_once(':') else { return false };
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic()) && chars.all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
}

fn destination(written: &str) -> Destination {
    let written = written.trim();
    if written.is_empty() || written.len() > MAX_DESTINATION || written.chars().any(char::is_control) {
        return Destination::Refused(UNUSABLE);
    }
    let web = classify_link(written);
    if web.kind != LinkKind::Blocked {
        return if web.openable { Destination::Web(written.to_owned()) } else { Destination::Refused(UNUSABLE) };
    }
    if written.starts_with('#') {
        return Destination::Anchor;
    }
    // `//host` is an address with the scheme left out, not a path.
    if written.starts_with("//") {
        return Destination::Refused(UNUSABLE);
    }
    // The line comes off first, so that `notes.md:2` is not read as a scheme.
    let (path, line, line_end) = split_link(written);
    if has_scheme(path) {
        return Destination::Refused(OTHER_SCHEME);
    }
    // Decoded once, after the `#` and the line are cut off: an escaped one is part of the name.
    let Some(path) = path_unescape(path).and_then(|bytes| String::from_utf8(bytes).ok()) else {
        return Destination::Refused(UNUSABLE);
    };
    if path.is_empty() || path.chars().any(char::is_control) {
        return Destination::Refused(UNUSABLE);
    }
    if path.starts_with('~') && path != "~" && !path.starts_with("~/") {
        return Destination::Refused(OTHER_HOME);
    }
    Destination::File { path, line, line_end }
}

/// `path` as written in a file of `folder`. An absolute or `~` path stays as it is, and the read judges it; a
/// relative one is joined to the folder, where `..` takes a name away.
fn beside(folder: &Path, path: &str) -> String {
    if path.starts_with('/') || path == "~" || path.starts_with("~/") {
        return path.to_owned();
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
    out.to_string_lossy().into_owned()
}

fn refused(sentence: &str) -> pb::LocalFileLink {
    pb::LocalFileLink { kind: "refused".to_owned(), refusal: sentence.to_owned(), ..Default::default() }
}

/// The verdict on the destination `written` in the file at `from`. It fails only when that file itself may not be
/// read.
pub(super) fn follow(model: &Workspaces, workspace: &Workspace, root: &str, from: &str, written: &str) -> Result<pb::LocalFileLink> {
    let from = model.look_local_file(workspace, root, from)?;
    let (path, line, line_end) = match destination(written) {
        Destination::Web(url) => return Ok(pb::LocalFileLink { kind: "web".to_owned(), url, ..Default::default() }),
        Destination::Anchor => return Ok(pb::LocalFileLink { kind: "anchor".to_owned(), ..Default::default() }),
        Destination::Refused(why) => return Ok(refused(why)),
        Destination::File { path, line, line_end } => (path, line, line_end),
    };
    let folder = Path::new(&from.resolved_path).parent().unwrap_or(Path::new("/"));
    Ok(match model.look_local_file(workspace, root, &beside(folder, &path)) {
        Ok(found) => pb::LocalFileLink {
            kind: "file".to_owned(),
            path: found.resolved_path,
            line: u64::try_from(line).unwrap_or(0),
            line_end: u64::try_from(line_end).unwrap_or(0),
            ..Default::default()
        },
        Err(err) => refused(match err.kind {
            Kind::FileNotFound => "The file does not exist.",
            Kind::PermissionDenied => "There is no permission to read this file.",
            Kind::PathDenied => "This file may not be read.",
            _ => "This link cannot be opened.",
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, line: i64, line_end: i64) -> Destination {
        Destination::File { path: path.to_owned(), line, line_end }
    }

    #[test]
    fn any_name_is_a_file_with_its_lines_and_decoded_once() {
        for (written, want) in [
            ("spec.md", file("spec.md", 0, 0)),
            ("LICENSE", file("LICENSE", 0, 0)),
            ("docs/", file("docs/", 0, 0)),
            ("my notes.md", file("my notes.md", 0, 0)),
            ("my%20notes.md", file("my notes.md", 0, 0)),
            ("ghi-chú.md", file("ghi-chú.md", 0, 0)),
            ("demo.mp4", file("demo.mp4", 0, 0)),
            ("notes.markdown:2", file("notes.markdown", 2, 0)),
            ("a.rs#L3-L9", file("a.rs", 3, 9)),
            ("a.rs:12:5", file("a.rs", 12, 0)),
            ("src/a.rs:12:5", file("src/a.rs", 12, 0)),
            ("a.md#setup", file("a.md", 0, 0)),
            ("~/a.md", file("~/a.md", 0, 0)),
            ("/a.md", file("/a.md", 0, 0)),
            ("a%23b.md", file("a#b.md", 0, 0)),
            // Once only.
            ("a%252e.md", file("a%2e.md", 0, 0)),
        ] {
            assert_eq!(destination(written), want, "{written}");
        }
    }

    #[test]
    fn an_address_that_is_no_file_is_web_anchor_or_refused() {
        assert_eq!(destination("https://a.test/x#y"), Destination::Web("https://a.test/x#y".to_owned()));
        assert_eq!(destination("#setup"), Destination::Anchor);
        for (written, why) in [
            ("javascript:alert(1)", OTHER_SCHEME),
            ("file:///etc/passwd", OTHER_SCHEME),
            ("data:text/html,x", OTHER_SCHEME),
            ("//host/share", UNUSABLE),
            ("~root/.ssh/key", OTHER_HOME),
            ("a%00.md", UNUSABLE),
            ("a\0.md", UNUSABLE),
            ("a%ff.md", UNUSABLE),
            ("a%2.md", UNUSABLE),
            ("mailto:a@b.test?attach=/etc/passwd", UNUSABLE),
            (" ", UNUSABLE),
        ] {
            assert_eq!(destination(written), Destination::Refused(why), "{written:?}");
        }
        assert_eq!(destination(&"a".repeat(MAX_DESTINATION + 1)), Destination::Refused(UNUSABLE));
    }

    #[test]
    fn a_relative_destination_is_joined_to_the_folder_of_the_file() {
        let folder = Path::new("/w/docs");
        for (written, want) in [("a.md", "/w/docs/a.md"), ("../src/a.rs", "/w/src/a.rs"), ("./s/b", "/w/docs/s/b")] {
            assert_eq!(beside(folder, written), want);
        }
        assert_eq!(beside(folder, &format!("{}etc/x", "../".repeat(4))), "/etc/x", "no further than the top");
        assert_eq!(beside(folder, "/a/../b"), "/a/../b", "the read refuses it");
    }
}
