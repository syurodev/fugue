//! The verdicts on the target of a link and the source of an image.

use std::fmt;

use crate::go_url::{self, Parsed};
use crate::public::{has_unsafe_url_char, is_public_https_url};

/// What an address in a message is.
#[cfg_attr(test, derive(serde::Serialize))]
#[cfg_attr(test, serde(rename_all = "lowercase"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// An http or https address; it leaves the app when opened.
    Web,
    /// A mailto address.
    Mail,
    /// A path on this machine; only an image source has it, and it is read through the host.
    Local,
    /// Any other scheme (`javascript:`, `data:`, `ftp:`, ...) or an unusable address.
    Blocked,
    /// The https address of an image.
    Remote,
}

impl Kind {
    /// The wire value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Mail => "mail",
            Self::Local => "local",
            Self::Blocked => "blocked",
            Self::Remote => "remote",
        }
    }
}

/// The verdict on the target of a link.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Link {
    /// Web, mail or blocked.
    pub kind: Kind,
    /// A click may hand the address to the system browser or mail client.
    pub openable: bool,
    /// The only kind the host treats as safe to act on without a click.
    pub public_https: bool,
}

/// What a click on the link target `raw` may do.
pub fn classify_link(raw: &str) -> Link {
    let trimmed = raw.trim();
    let starts = |prefix: &str| trimmed.as_bytes().get(..prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(prefix.as_bytes()));
    let kind = if starts("https://") || starts("http://") {
        Kind::Web
    } else if starts("mailto:") {
        Kind::Mail
    } else {
        return Link { kind: Kind::Blocked, openable: false, public_https: false };
    };
    let openable = !has_unsafe_url_char(trimmed) && (kind != Kind::Mail || !mail_attaches(trimmed));
    Link { kind, openable, public_https: is_public_https_url(trimmed) }
}

/// Whether a mailto address asks the mail client to attach a file.
fn mail_attaches(raw: &str) -> bool {
    let Some((_, query)) = raw.split_once('?') else { return false };
    let query = query.split('#').next().unwrap_or("");
    query.split(['&', ';']).filter(|pair| !pair.is_empty()).any(|pair| {
        let name = pair.split('=').next().unwrap_or("");
        let decoded = go_url::query_unescape(name);
        let name = decoded.as_deref().map_or_else(|| name.into(), String::from_utf8_lossy);
        let name = name.trim();
        name.eq_ignore_ascii_case("attach") || name.eq_ignore_ascii_case("attachment")
    })
}

/// The verdict on the source of a markdown image.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, PartialEq, Eq)]
pub struct Image {
    /// Remote, local or blocked.
    pub kind: Kind,
    /// True only for a remote image on a public host: the one kind a client may fetch.
    pub allowed: bool,
    /// The path to ask the host for when the image is local and a path could be read; else empty.
    pub local_path: String,
}

impl fmt::Debug for Image {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Image").field("kind", &self.kind).field("allowed", &self.allowed).finish_non_exhaustive()
    }
}

impl Image {
    fn of(kind: Kind) -> Self {
        Self { kind, allowed: false, local_path: String::new() }
    }
}

/// Classifies a markdown image source: https is remote, a path or a `file:` URL is local, and
/// everything else is blocked.
pub fn classify_image_src(raw: &str) -> Image {
    let trimmed = raw.trim();
    // A control character other than whitespace is refused like any other.
    if trimmed.is_empty() || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f) || trimmed.starts_with("//") {
        return Image::of(Kind::Blocked);
    }
    match scheme_of(trimmed).as_deref() {
        Some("https") => match go_url::parse(trimmed) {
            Some(parsed) if parsed.scheme == "https" && !parsed.hostname().is_empty() => {
                Image { allowed: is_public_https_url(trimmed), ..Image::of(Kind::Remote) }
            }
            _ => Image::of(Kind::Blocked),
        },
        Some("file") => Image { local_path: local_file_path(trimmed).unwrap_or_default(), ..Image::of(Kind::Local) },
        Some(_) => Image::of(Kind::Blocked),
        None => Image { local_path: trimmed.to_string(), ..Image::of(Kind::Local) },
    }
}

/// The host of an https address, lower-cased, for the wording of a load; `None` when it has none
/// that is plain ASCII.
pub fn image_host(src: &str) -> Option<String> {
    let parsed = go_url::parse(src)?;
    let host = parsed.hostname();
    (!host.is_empty() && host.is_ascii()).then(|| String::from_utf8_lossy(host).to_ascii_lowercase())
}

/// A leading `scheme:`: a letter, then letters, digits, `+`, `-` or `.`.
fn scheme_of(value: &str) -> Option<String> {
    let (scheme, _) = value.split_once(':')?;
    let mut bytes = scheme.bytes();
    let first = bytes.next()?.is_ascii_alphabetic();
    let rest = bytes.all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b));
    (first && rest).then(|| scheme.to_ascii_lowercase())
}

/// The path of a `file:` URL. A host other than none or `localhost` is refused, and so is a path
/// that does not decode to text or holds a NUL.
fn local_file_path(raw: &str) -> Option<String> {
    let parsed: Parsed = go_url::parse(raw)?;
    let host = parsed.hostname();
    if !parsed.port().is_empty() || !host.is_empty() && !host.eq_ignore_ascii_case(b"localhost") {
        return None;
    }
    let path = String::from_utf8(parsed.path).ok()?;
    (!path.is_empty() && !path.contains('\0')).then_some(path)
}
