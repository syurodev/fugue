//! What a Markdown link or image in a message may do (FUG-409). The text comes from a model or a tool, so it is
//! untrusted, and the host owns the policy: it read the message and listed each link target and image source with a
//! verdict (`annotations` of the item's spec). A link opens only when its destination is listed there with `openable`
//! set, and is checked again at the click; one that is not listed is drawn as plain text. No image is fetched: the
//! client has no HTTP client and no `ReadLocalImage`, so every image source is refused here.

use std::ops::Range;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{div, AnyView, App, ClickEvent, ImageSource, MouseButton, SharedString, SharedUri, Window};
use gpui_component::text::TextView;
use gpui_component::tooltip::Tooltip;

use fugue_store::TranscriptRowSpec;
use ui_kit::{language_of, px};

use crate::code_copy::{self, CodeCopy};
use crate::fences::closed_within;
use crate::file_menu;
use crate::file_refs::{self, FileTarget, OpenFile};

const EXTERNAL_SCHEMES: [&str; 3] = ["http", "https", "mailto"];

/// True when the host listed this destination as openable and its scheme is one the client hands to the system.
/// The lookup is exact, as the markdown parser yields the destination; a miss is blocked.
pub fn is_openable(spec: &TranscriptRowSpec, url: &str) -> bool {
    let listed = spec.annotations.as_ref().and_then(|notes| notes.links.iter().find(|link| link.url == url));
    listed.is_some_and(|link| link.openable) && is_web(url)
}

/// The vendor's address of a code change: opened only when it is an https URL to a public host, as the host
/// documents for `link`. The check is syntactic (no credentials, a name with a dot and no internal suffix, no IP
/// literal); it runs again at the click.
pub fn is_public_https(link: &str) -> bool {
    let Ok(parsed) = url::Url::parse(link) else { return false };
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    match parsed.host() {
        Some(url::Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            let internal = ["localhost", "local", "internal", "localdomain", "lan", "home", "corp", "intranet"];
            name.contains('.') && !internal.iter().any(|suffix| name == *suffix || name.ends_with(&format!(".{suffix}")))
        }
        _ => false,
    }
}

/// Where a click on a link of a file goes: the host is asked what each destination means.
pub type Follow = Arc<dyn Fn(&SharedString, &mut App) + Send + Sync>;

/// What a click on a link may lead to besides the web.
#[derive(Clone, Default)]
pub struct Doors {
    pub follow: Option<Follow>,
    pub files: Option<OpenFile>,
}

/// What a click on a link does.
#[derive(Debug, PartialEq, Eq)]
enum Door {
    Follow,
    File(FileTarget),
    Web,
}

/// The one answer to whether a destination is a link and where it goes. A file's text is followed one link at a time
/// (`follows`); a message opens only what the host listed, its files only where files can be shown (`files`).
fn door(follows: bool, files: bool, spec: Option<&TranscriptRowSpec>, url: &str) -> Option<Door> {
    if follows {
        return Some(Door::Follow);
    }
    let file = spec.filter(|_| files).and_then(|spec| file_refs::target(spec, url));
    file.map(Door::File).or_else(|| spec.is_some_and(|spec| is_openable(spec, url)).then_some(Door::Web))
}

/// What the tooltip of a link says. A file's private address says nothing to a person: its path does.
fn tip(spec: Option<&TranscriptRowSpec>, url: &SharedString) -> SharedString {
    let target = spec.and_then(|spec| file_refs::target(spec, url));
    target.map_or_else(|| url.clone(), |target| target.label().into())
}

fn primary(event: &ClickEvent) -> bool {
    match event {
        ClickEvent::Mouse(click) => matches!(click.up.button, MouseButton::Left | MouseButton::Middle),
        ClickEvent::Keyboard(_) => true,
        ClickEvent::Touch(click) => !click.long_press,
    }
}

/// Hands a URL to the system browser or mail client on a primary click.
fn open(url: &SharedString, event: &ClickEvent, cx: &mut App) {
    if primary(event) {
        cx.open_url(url);
    }
}

fn is_web(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|parsed| EXTERNAL_SCHEMES.contains(&parsed.scheme()))
}

/// Opens an address the host called a web address, after the client's own check of its scheme.
pub fn open_web(url: &str, cx: &mut App) {
    if is_web(url) {
        cx.open_url(url);
    }
}

/// Opens a vendor link after the same check the host asked for, on click.
pub fn open_public(link: &str, cx: &mut App) {
    if is_public_https(link) {
        cx.open_url(link);
    }
}

fn refuse_image(_: &SharedUri) -> ImageSource {
    ImageSource::from(|_: &mut Window, _: &mut App| Some(Err(gpui::ImageCacheError::Asset("images are not loaded".into()))))
}

/// What the header of a block in a list or a quote names: a bare fence is read once it is closed, as one at the margin
/// is, so an open one has no name while it streams (FUG-716). `span` is the block's place in `written`.
fn header_language(tag: Option<SharedString>, span: Option<Range<usize>>, written: &str, code: &str) -> Option<SharedString> {
    let read = tag.is_some() || span.and_then(|span| written.get(span)).is_some_and(closed_within);
    read.then(|| language_of(tag, code)).flatten()
}

/// A Markdown view with the host's link policy applied. `written` is the text the view was made with. `spec` is the item's presentation at the revision of the text;
/// `None` (a streaming text, the synthetic demo) lists nothing, so every link is plain text. `part` tells the views of
/// one message apart for the copy buttons of their code blocks.
pub fn markdown(
    view: TextView,
    written: SharedString,
    spec: Option<Arc<TranscriptRowSpec>>,
    copy: CodeCopy,
    part: usize,
    doors: Doors,
) -> TextView {
    let hold = copy.hold.clone();
    let (for_draw, for_click, for_tip) = (spec.clone(), spec.clone(), spec);
    let Doors { follow, files } = doors;
    let (follows, listed) = (follow.is_some(), files.is_some());
    view.style(code_copy::block_style())
        .code_block_actions(move |block, _, cx| {
            let place = format!("{part}:{}", block.span.map_or(0, |span| span.start));
            let code = block.code();
            let span = block.span.map(|span| span.start..span.end);
            let header = code_copy::header(&copy, place, header_language(block.lang(), span, &written, &code), code, cx);
            div().mt(px(-code_copy::KIT_LIFT)).child(header)
        })
        .link(move |link, _| door(follows, listed, for_draw.as_deref(), &link.url).map(|_| link.clone()))
        .on_link_hover(|url, _, cx| file_menu::hovered(url, cx))
        .on_link_click(move |url, event, _, cx| match door(follows, listed, for_click.as_deref(), url) {
            Some(Door::Follow) => {
                if let Some(follow) = follow.as_ref().filter(|_| primary(event)) {
                    follow(url, cx);
                }
            }
            Some(Door::File(target)) => {
                let keyed = file_menu::keyed(cx);
                if let Some(open_file) = files.as_ref().filter(|_| primary(event)) {
                    hold(cx);
                    let below = match event {
                        ClickEvent::Keyboard(press) if keyed => Some(press.bounds.bottom_left()),
                        _ => None,
                    };
                    open_file(
                        match below {
                            Some(at) => target.asking(at, false),
                            None => target,
                        },
                        cx,
                    );
                }
            }
            // The menu key opens no address.
            Some(Door::Web) if file_menu::keyed(cx) => {}
            Some(Door::Web) => {
                hold(cx);
                open(url, event, cx);
            }
            None => {}
        })
        .link_tooltip(move |url, window, cx| -> AnyView { Tooltip::new(tip(for_tip.as_deref(), url)).build(window, cx) })
        .image_source(refuse_image)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fugue_store::{TranscriptFileRefAnnotation, TranscriptLinkAnnotation, TranscriptTextAnnotations};

    fn spec(links: &[(&str, bool)]) -> TranscriptRowSpec {
        TranscriptRowSpec {
            annotations: Some(TranscriptTextAnnotations {
                links: links
                    .iter()
                    .map(|(url, openable)| TranscriptLinkAnnotation { url: (*url).into(), openable: *openable, ..Default::default() })
                    .collect(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn a_link_leads_where_its_view_and_the_host_say() {
        let mut s = spec(&[("https://a.test", true)]);
        let file =
            TranscriptFileRefAnnotation { kind: "link".into(), text: "src/a.rs".into(), path: "src/a.rs".into(), ..Default::default() };
        s.annotations.as_mut().unwrap().file_refs = vec![file];
        let shown = Some(Door::File(FileTarget::new("src/a.rs", 0, 0)));
        assert_eq!(door(false, true, Some(&s), "src/a.rs"), shown);
        assert_eq!(door(false, false, Some(&s), "src/a.rs"), None, "nothing here shows files");
        assert_eq!(door(false, true, Some(&s), "https://a.test"), Some(Door::Web));
        assert_eq!(door(false, true, Some(&s), "other.rs"), None, "not listed");
        assert_eq!(door(false, true, None, "src/a.rs"), None);
        assert_eq!(door(true, false, None, "other.rs"), Some(Door::Follow), "a file's links are asked about at the click");
    }

    #[test]
    fn the_tooltip_of_a_file_says_its_path() {
        let mut s = spec(&[]);
        let file =
            TranscriptFileRefAnnotation { kind: "link".into(), text: "a".into(), path: "src/a.rs".into(), line: 3, ..Default::default() };
        s.annotations.as_mut().unwrap().file_refs = vec![file];
        assert_eq!(tip(Some(&s), &"a".into()), "src/a.rs:3");
        assert_eq!(tip(Some(&s), &"https://a.test".into()), "https://a.test");
    }

    #[test]
    fn a_link_opens_only_when_the_host_listed_it_as_openable() {
        let s = spec(&[("https://a.test/x", true), ("https://b.test", false), ("mailto:a@b.test", true)]);
        assert!(is_openable(&s, "https://a.test/x"));
        assert!(is_openable(&s, "mailto:a@b.test"));
        assert!(!is_openable(&s, "https://b.test"), "listed but not openable");
        assert!(!is_openable(&s, "https://a.test/y"), "not listed: blocked");
        assert!(!is_openable(&s, "https://A.test/x"), "the lookup is exact");
        assert!(!is_openable(&TranscriptRowSpec::default(), "https://a.test/x"), "no annotations: blocked");
    }

    #[test]
    fn the_scheme_is_checked_again_even_for_a_listed_destination() {
        let s = spec(&[("file:///etc/passwd", true), ("javascript:alert(1)", true), ("smb://h/s", true)]);
        for url in ["file:///etc/passwd", "javascript:alert(1)", "smb://h/s"] {
            assert!(!is_openable(&s, url), "{url}");
        }
    }

    #[test]
    fn a_code_change_link_opens_only_for_a_public_https_host() {
        for ok in ["https://github.com/a/b/pull/1", "https://gitlab.example.org/x", "https://a.b.test./p"] {
            assert!(is_public_https(ok), "{ok}");
        }
        for bad in [
            "http://github.com/a",
            "https://user:pw@github.com/a",
            "https://localhost/a",
            "https://127.0.0.1/a",
            "https://[::1]/a",
            "https://10.0.0.1/a",
            "https://printer.local/a",
            "https://host.internal/a",
            "https://intranet/a",
            "javascript:alert(1)",
            "relative/path",
            "",
        ] {
            assert!(!is_public_https(bad), "{bad}");
        }
    }

    #[test]
    fn only_a_web_or_mail_address_is_handed_to_the_system() {
        assert!(is_web("https://example.com/a") && is_web("mailto:a@example.com"));
        for url in ["file:///etc/passwd", "javascript:alert(1)", "vscode://x", "notes.md", ""] {
            assert!(!is_web(url), "{url}");
        }
    }
}

#[cfg(test)]
mod header_tests {
    use super::header_language;

    #[test]
    fn an_open_bare_fence_has_no_name_in_a_list_or_a_quote_either() {
        let named = |tag: Option<&str>, written: &str| {
            header_language(tag.map(|tag| tag.to_owned().into()), Some(0..written.len()), written, "git status").map(|l| l.to_string())
        };
        assert_eq!(named(None, "```\n> git status\n> ```").as_deref(), Some("bash"));
        assert_eq!(named(None, "```\n> git status"), None);
        assert_eq!(named(Some("rust"), "```rust\n> git status").as_deref(), Some("rust"));
    }
}
