//! What a Markdown link or image in a transcript may do. The text comes from a model or a tool, so it is
//! untrusted: gpui-base opens any URL scheme on one click unless a handler is given, and loads any image
//! URL it is handed. Both are narrowed here, the same rule as Electron's `EXTERNAL_SCHEMES`
//! (`desktop/src/main/hardening.ts`): a click opens only `http`, `https` and `mailto`; an image shows only
//! when it is an inline `data:` image, so nothing is fetched even if an HTTP client is added later.

use std::sync::Arc;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use gpui::{AnyView, App, ClickEvent, Image, ImageFormat, ImageSource, MouseButton, SharedString, SharedUri, Window};
use gpui_component::text::TextView;
use gpui_component::tooltip::Tooltip;

const EXTERNAL_SCHEMES: [&str; 3] = ["http", "https", "mailto"];
/// The most an inline image may decode to; a longer one is shown as a failed image.
const MAX_INLINE_IMAGE_BYTES: usize = 8 * 1024 * 1024;

/// True when a click may hand this URL to the system.
pub fn is_openable(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|parsed| EXTERNAL_SCHEMES.contains(&parsed.scheme()))
}

/// An inline `data:image/{png,jpeg,gif,webp};base64,...` image; `None` for anything else.
fn inline_image(uri: &str) -> Option<Image> {
    let rest = uri.strip_prefix("data:image/")?;
    let (head, body) = rest.split_once(',')?;
    let (kind, encoding) = head.split_once(';')?;
    if !encoding.eq_ignore_ascii_case("base64") || body.len() > MAX_INLINE_IMAGE_BYTES / 3 * 4 + 4 {
        return None;
    }
    let format = match kind.to_ascii_lowercase().as_str() {
        "png" => ImageFormat::Png,
        "jpeg" | "jpg" => ImageFormat::Jpeg,
        "gif" => ImageFormat::Gif,
        "webp" => ImageFormat::Webp,
        _ => return None,
    };
    let bytes = STANDARD.decode(body.trim()).ok()?;
    (bytes.len() <= MAX_INLINE_IMAGE_BYTES).then(|| Image::from_bytes(format, bytes))
}

fn image_source(uri: &SharedUri) -> ImageSource {
    match inline_image(uri.as_ref()) {
        Some(image) => ImageSource::Image(Arc::new(image)),
        None => ImageSource::from(|_: &mut Window, _: &mut App| Some(Err(gpui::ImageCacheError::Asset("images are not loaded".into())))),
    }
}

fn open(url: &SharedString, event: &ClickEvent, _: &mut Window, cx: &mut App) {
    let primary = match event {
        ClickEvent::Mouse(click) => matches!(click.up.button, MouseButton::Left | MouseButton::Middle),
        ClickEvent::Keyboard(_) => true,
        ClickEvent::Touch(click) => !click.long_press,
    };
    if primary && is_openable(url) {
        cx.open_url(url);
    }
}

fn tooltip(url: &SharedString, window: &mut Window, cx: &mut App) -> AnyView {
    Tooltip::new(url.clone()).build(window, cx)
}

/// A Markdown view with the link and image policy applied.
pub fn markdown(id: impl Into<gpui::ElementId>, source: SharedString) -> TextView {
    TextView::markdown(id, source).on_link_click(open).link_tooltip(tooltip).image_source(image_source)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_and_mail_links_open() {
        for ok in ["http://a.test/x", "https://a.test", "HTTPS://A.TEST", "mailto:a@b.test"] {
            assert!(is_openable(ok), "{ok}");
        }
        for bad in ["file:///etc/passwd", "smb://h/s", "vscode://x", "javascript:alert(1)", "data:text/html,x", "relative/path", ""] {
            assert!(!is_openable(bad), "{bad}");
        }
    }

    #[test]
    fn only_inline_images_resolve() {
        assert!(inline_image("data:image/png;base64,iVBORw0KGgo=").is_some());
        for bad in [
            "https://a.test/x.png",
            "file:///x.png",
            "data:image/svg+xml;base64,PHN2Zz4=",
            "data:image/png,abc",
            "data:text/plain;base64,aGk=",
        ] {
            assert!(inline_image(bad).is_none(), "{bad}");
        }
    }
}
