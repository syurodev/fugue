//! Annotations of message text. The host reads the text of a user or assistant message once, with one
//! policy, and says which links a click may open, which remote images may load, how a bare link reads
//! as a badge and which code spans and `@mentions` name a file. A target that is not annotated is one a
//! client treats as not openable and not allowed.
//!
//! The scan is a small inline reader, not a markdown parser. It is bounded: it reads at most
//! [`MAX_ANNOTATED_TEXT`] bytes, spends at most a few steps per byte and keeps at most the per-kind
//! caps, and `truncated` says any limit was hit.

mod folders;
mod image;
mod scan;

pub use folders::folders_named;

use std::borrow::Cow;
use std::collections::HashSet;

use fugue_urlpolicy::{classify_badge, classify_image_src, classify_link, Kind};

use crate::fileref::{find_mentions, parse_link_file, FileRef};
use crate::text::{opaque_debug, prefix};

/// How many bytes of one message the scan reads.
const MAX_ANNOTATED_TEXT: usize = 256 << 10;
const MAX_LINKS: usize = 64;
const MAX_IMAGES: usize = 32;
const MAX_FILE_REFS: usize = 128;
/// The longest link or image target annotated.
const MAX_TARGET_LEN: usize = 2048;
/// Steps of work per byte of text one message may spend.
const BUDGET_PER_BYTE: i64 = 4;

/// An inline code span that names a file.
pub const FILE_REF_CODE: &str = "code";
/// An `@path` in a user's message.
pub const FILE_REF_MENTION: &str = "mention";
/// A markdown link whose target names a file. It is looked up by its text, the target: it has no range.
pub const FILE_REF_LINK: &str = "link";

/// The verdict on one link target, listed once, in order of first appearance. A client looks its link
/// up by the exact target.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct LinkAnnotation {
    pub url: String,
    /// `web`, `mail` or `blocked`.
    pub kind: &'static str,
    pub openable: bool,
    pub public_https: bool,
    pub badge_kind: &'static str,
    pub badge_label: String,
}

/// The verdict on one image source, listed once, looked up by the exact source.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct ImageAnnotation {
    pub src: String,
    /// `remote`, `local` or `blocked`.
    pub kind: &'static str,
    /// True only for a remote image on a public host.
    pub allowed: bool,
    pub local_path: String,
    /// The host's wording for an image the client cannot draw.
    pub fallback_label: String,
    pub fallback_tooltip: &'static str,
    /// The wording of the click that loads a remote image; empty unless it is remote and allowed.
    pub load_label: String,
    pub load_tooltip: String,
}

/// A file named in the text: the byte range of the code or of the `@mention`.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct FileRefAnnotation {
    pub kind: &'static str,
    pub start: usize,
    pub end: usize,
    pub text: String,
    #[cfg_attr(test, serde(flatten))]
    pub file: FileRef,
}

/// Everything found in the text of one message item.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, PartialEq, Eq, Default)]
#[allow(missing_docs)]
pub struct TextAnnotations {
    pub links: Vec<LinkAnnotation>,
    pub images: Vec<ImageAnnotation>,
    pub file_refs: Vec<FileRefAnnotation>,
    pub truncated: bool,
}

opaque_debug!(LinkAnnotation, ImageAnnotation, FileRefAnnotation, TextAnnotations);

impl TextAnnotations {
    /// Nothing was found and nothing was cut.
    pub fn is_empty(&self) -> bool {
        self.links.is_empty() && self.images.is_empty() && self.file_refs.is_empty() && !self.truncated
    }
}

/// Reads the text of a message. A user's message is plain text with `@path` mentions and nothing else;
/// an assistant's is markdown, read for links, images and file references in code spans. `None` when
/// there is nothing to say.
pub fn annotate_text(text: &str, user: bool) -> Option<TextAnnotations> {
    annotate_counted(text, user).0
}

/// [`annotate_text`] that also says how many steps the scan spent.
pub(crate) fn annotate_counted(text: &str, user: bool) -> (Option<TextAnnotations>, i64) {
    if text.is_empty() {
        return (None, 0);
    }
    let mut collected = Collected::default();
    let mut read = Cow::Borrowed(text);
    if text.len() > MAX_ANNOTATED_TEXT {
        let mut cut = prefix(text, MAX_ANNOTATED_TEXT).to_string();
        // A character the cut splits stays as one that no path or host accepts.
        if cut.len() < MAX_ANNOTATED_TEXT {
            cut.push('\u{fffd}');
        }
        read = Cow::Owned(cut);
        collected.out.truncated = true;
    }
    let read = read.as_ref();
    let budget = budget(text.len());
    let spent = if user {
        let (found, more) = find_mentions(read, MAX_FILE_REFS);
        for mention in found {
            let shown = read.get(mention.start..mention.end).unwrap_or("").to_string();
            collected.add_file_ref(FILE_REF_MENTION, mention.start, mention.end, shown, mention.file);
        }
        collected.out.truncated |= more;
        0
    } else {
        scan::scan_text(&mut collected, read, budget)
    };
    collected.out.file_refs.sort_by_key(|file_ref| file_ref.start);
    let out = (!collected.out.is_empty()).then_some(collected.out);
    (out, spent)
}

/// The steps the scan of a message of `len` bytes may spend.
fn budget(len: usize) -> i64 {
    BUDGET_PER_BYTE * i64::try_from(len.min(MAX_ANNOTATED_TEXT)).unwrap_or(i64::MAX / 8) + 1024
}

#[derive(Default)]
struct Collected {
    out: TextAnnotations,
    /// The code spans and link targets written as folders.
    folders: Vec<String>,
    seen_links: HashSet<String>,
    seen_images: HashSet<String>,
}

impl Collected {
    /// Each folder once, under a cap of their own: the caps on links and files do not drop one.
    fn add_folder(&mut self, written: &str) {
        let Some(folder) = folders::folder_of(written) else { return };
        if self.folders.len() < MAX_FILE_REFS && !self.folders.iter().any(|kept| kept == folder) {
            self.folders.push(folder.to_owned());
        }
    }

    fn add_link(&mut self, target: &str) {
        let target = target.trim();
        self.add_folder(target);
        if target.is_empty() || self.seen_links.contains(target) {
            return;
        }
        if target.len() > MAX_TARGET_LEN || self.out.links.len() >= MAX_LINKS {
            self.out.truncated = true;
            return;
        }
        self.seen_links.insert(target.to_string());
        let class = classify_link(target);
        if class.kind == Kind::Blocked {
            if let Some(file) = parse_link_file(target) {
                self.add_file_ref(FILE_REF_LINK, 0, 0, target.to_string(), file);
            }
        }
        let badge = classify_badge(target).filter(|_| class.openable);
        self.out.links.push(LinkAnnotation {
            url: target.to_string(),
            kind: class.kind.as_str(),
            openable: class.openable,
            public_https: class.public_https,
            badge_kind: badge.as_ref().map_or("", |b| b.kind.as_str()),
            badge_label: badge.map(|b| b.label).unwrap_or_default(),
        });
    }

    fn add_image(&mut self, src: &str, alt: &str) {
        let src = src.trim();
        if src.is_empty() || self.seen_images.contains(src) {
            return;
        }
        if src.len() > MAX_TARGET_LEN || self.out.images.len() >= MAX_IMAGES {
            self.out.truncated = true;
            return;
        }
        self.seen_images.insert(src.to_string());
        let class = classify_image_src(src);
        let path = if class.local_path.is_empty() { src } else { &class.local_path };
        let (load_label, load_tooltip) = image::load_wording(&class, src);
        self.out.images.push(ImageAnnotation {
            src: src.to_string(),
            kind: class.kind.as_str(),
            allowed: class.allowed,
            fallback_label: image::fallback_label(alt, class.kind, path),
            fallback_tooltip: image::FALLBACK_TOOLTIP,
            local_path: class.local_path,
            load_label,
            load_tooltip,
        });
    }

    fn add_file_ref(&mut self, kind: &'static str, start: usize, end: usize, text: String, file: FileRef) {
        if self.out.file_refs.len() >= MAX_FILE_REFS {
            self.out.truncated = true;
            return;
        }
        self.out.file_refs.push(FileRefAnnotation { kind, start, end, text, file });
    }
}
