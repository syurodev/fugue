//! What a Markdown link or image in a message may do (FUG-409). The text comes from a model or a tool, so it is
//! untrusted, and the host owns the policy: it read the message and listed each link target and image source with a
//! verdict (`annotations` of the item's spec). A link opens only when its destination is listed there with `openable`
//! set, and is checked again at the click; one that is not listed is drawn as plain text. No image is fetched: the
//! client has no HTTP client and no `ReadLocalImage`, so every image source is refused here.

use std::borrow::Cow;
use std::sync::Arc;

use gpui::{AnyView, App, ClickEvent, ImageSource, MouseButton, SharedString, SharedUri, Window};
use gpui_component::text::TextView;
use gpui_component::tooltip::Tooltip;

use fugue_store::TranscriptRowSpec;

use crate::code_copy::{self, CodeCopy};
use crate::file_refs::{self, OpenFile};
use crate::nesting;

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

/// A Markdown view with the host's link policy applied. `spec` is the item's presentation at the revision of the text;
/// `None` (a streaming text, the synthetic demo) lists nothing, so every link is plain text. `part` tells the views of
/// one message apart for the copy buttons of their code blocks.
pub fn markdown(
    id: impl Into<gpui::ElementId>,
    source: SharedString,
    spec: Option<Arc<TranscriptRowSpec>>,
    copy: CodeCopy,
    part: usize,
    doors: Doors,
) -> TextView {
    let hold = copy.hold.clone();
    let (for_draw, for_click, for_tip) = (spec.clone(), spec.clone(), spec);
    let allowed = |spec: &Option<Arc<TranscriptRowSpec>>, url: &str| spec.as_deref().is_some_and(|s| is_openable(s, url));
    let Doors { follow, files } = doors;
    let followed = follow.is_some();
    let listed = files.is_some();
    // The file a link stands for, when files can be shown at all.
    let file = move |spec: &Option<Arc<TranscriptRowSpec>>, url: &str| spec.as_deref().and_then(|s| file_refs::target(s, url));
    // Nothing nested deeper than the view can draw reaches it: see `nesting`.
    let source = match nesting::tame(&source) {
        Cow::Borrowed(_) => source,
        Cow::Owned(tamed) => tamed.into(),
    };
    TextView::markdown(id, source)
        .style(code_copy::block_style())
        .code_block_actions(move |block, _, cx| {
            let place = format!("{part}:{}", block.span.map_or(0, |span| span.start));
            code_copy::header(&copy, place, block.lang(), block.code(), cx)
        })
        .link(move |link, _| {
            let shown = followed || allowed(&for_draw, &link.url) || (listed && file(&for_draw, &link.url).is_some());
            shown.then(|| link.clone())
        })
        .on_link_click(move |url, event, _, cx| {
            if let Some(follow) = &follow {
                if primary(event) {
                    follow(url, cx);
                }
            } else if let Some((open_file, target)) = files.as_ref().zip(file(&for_click, url)) {
                if primary(event) {
                    hold(cx);
                    open_file(target, cx);
                }
            } else if allowed(&for_click, url) {
                hold(cx);
                open(url, event, cx);
            }
        })
        .link_tooltip(move |url, window, cx| -> AnyView {
            // A file's private address says nothing to a person: its path does.
            let words = file(&for_tip, url).map_or_else(|| url.clone(), |target| target.label().into());
            Tooltip::new(words).build(window, cx)
        })
        .image_source(refuse_image)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fugue_store::{TranscriptLinkAnnotation, TranscriptTextAnnotations};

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
