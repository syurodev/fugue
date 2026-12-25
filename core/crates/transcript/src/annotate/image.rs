//! The wording a client shows in place of an image it cannot draw, and on the click that loads a
//! remote one. The host writes it so the client writes no words.

use fugue_urlpolicy::{image_host, is_invisible_rune, Image, Kind};

use crate::text::prefix;

pub(super) const FALLBACK_TOOLTIP: &str = "This image could not be shown";
/// Stands in for an image with no description.
const NO_ALT: &str = "no description";
/// The most bytes of description carried into the label.
const MAX_ALT: usize = 120;
/// The most characters of the tail of a path in the label.
const MAX_SHORT_PATH: usize = 48;

/// The line shown for an image that cannot be drawn. Only a local image names its path, because a
/// remote address is not shown to the reader in the line.
pub(super) fn fallback_label(alt: &str, kind: Kind, path: &str) -> String {
    let mut label = clean_alt(alt);
    if label.is_empty() {
        label = NO_ALT.to_string();
    }
    if kind == Kind::Local && !path.is_empty() {
        label.push_str(" · ");
        label.push_str(&short_path(path));
    }
    format!("[image: {label}]")
}

/// The label names the host only, never the whole address, and the tooltip says what loading tells that
/// host. Both are empty for an image a client never fetches.
pub(super) fn load_wording(class: &Image, src: &str) -> (String, String) {
    let host = (class.kind == Kind::Remote && class.allowed).then(|| image_host(src)).flatten();
    host.map_or_else(Default::default, |host| {
        let tooltip = format!("This image is fetched from {host} through Fugue; that site learns your IP address and when you looked.");
        (format!("Load image from {host}"), tooltip)
    })
}

/// Trims the description, folds line breaks and control characters to spaces and cuts it on a character.
fn clean_alt(alt: &str) -> String {
    let shown: String =
        alt.chars().filter_map(|c| if c < ' ' || c == '\u{7f}' { Some(' ') } else { (!is_invisible_rune(c)).then_some(c) }).collect();
    let words: Vec<&str> = shown.split_whitespace().collect();
    let joined = words.join(" ");
    if joined.len() <= MAX_ALT {
        return joined;
    }
    format!("{}…", prefix(&joined, MAX_ALT).trim())
}

/// The last two segments of a path, cut at 48 characters, with a leading ellipsis when segments were
/// dropped or the path is absolute.
fn short_path(path: &str) -> String {
    let kept: Vec<&str> = path.split(['/', '\\']).filter(|part| !part.is_empty() && *part != ".").collect();
    let mut tail = kept.get(kept.len().saturating_sub(2)..).unwrap_or_default().join("/");
    if tail.chars().count() > MAX_SHORT_PATH {
        tail = tail.chars().take(MAX_SHORT_PATH - 1).chain(['…']).collect();
    }
    if kept.len() > 2 || path.starts_with('/') {
        return format!("…/{tail}");
    }
    tail
}
