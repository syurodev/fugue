//! What a Markdown link or image in a transcript may do. The text comes from a model or a tool, so it is
//! untrusted: gpui-base opens any URL scheme on one click unless a handler is given, and loads any image
//! URL it is handed. Both are narrowed here, the same rule as Electron's `EXTERNAL_SCHEMES`
//! (`desktop/src/main/hardening.ts`): a click opens only `http`, `https` and `mailto`; an image shows only
//! when it is an inline `data:` image, so nothing is fetched even if an HTTP client is added later.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::io::Cursor;
use std::sync::{Arc, Mutex};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use gpui::{AnyView, App, ClickEvent, Image, ImageFormat, ImageSource, MouseButton, SharedString, SharedUri, Window};
use gpui_component::text::TextView;
use gpui_component::tooltip::Tooltip;

const EXTERNAL_SCHEMES: [&str; 3] = ["http", "https", "mailto"];
/// The most an inline image may weigh, and the largest it may decode to. A small file can claim a huge
/// canvas, so the size is read from the header before anything is decoded.
const MAX_INLINE_IMAGE_BYTES: usize = 2 * 1024 * 1024;
const MAX_SIDE: u32 = 4096;
const MAX_PIXELS: u64 = 16_000_000;
/// gpui-base asks for the source on every render and measure; each distinct image is checked once.
const CACHE_ENTRIES: usize = 32;

static CACHE: Mutex<Option<HashMap<u64, Option<Arc<Image>>>>> = Mutex::new(None);

/// True when a click may hand this URL to the system.
pub fn is_openable(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|parsed| EXTERNAL_SCHEMES.contains(&parsed.scheme()))
}

/// An inline `data:image/{png,jpeg};base64,...` image within the limits; `None` for anything else.
fn inline_image(uri: &str) -> Option<Image> {
    let rest = uri.strip_prefix("data:image/")?;
    let (head, body) = rest.split_once(',')?;
    let (kind, encoding) = head.split_once(';')?;
    if !encoding.eq_ignore_ascii_case("base64") || body.len() > MAX_INLINE_IMAGE_BYTES / 3 * 4 + 4 {
        return None;
    }
    let (format, decoder) = match kind.to_ascii_lowercase().as_str() {
        "png" => (ImageFormat::Png, image::ImageFormat::Png),
        "jpeg" | "jpg" => (ImageFormat::Jpeg, image::ImageFormat::Jpeg),
        _ => return None,
    };
    let bytes = STANDARD.decode(body.trim()).ok()?;
    if bytes.len() > MAX_INLINE_IMAGE_BYTES {
        return None;
    }
    let (w, h) = image::ImageReader::with_format(Cursor::new(&bytes), decoder).into_dimensions().ok()?;
    (w <= MAX_SIDE && h <= MAX_SIDE && u64::from(w) * u64::from(h) <= MAX_PIXELS).then(|| Image::from_bytes(format, bytes))
}

fn cached_image(uri: &str) -> Option<Arc<Image>> {
    let key = {
        let mut hasher = DefaultHasher::new();
        uri.hash(&mut hasher);
        hasher.finish()
    };
    let mut guard = CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let cache = guard.get_or_insert_with(HashMap::new);
    if let Some(hit) = cache.get(&key) {
        return hit.clone();
    }
    let image = inline_image(uri).map(Arc::new);
    if cache.len() >= CACHE_ENTRIES {
        // Simple eviction: start over; the visible images are decoded again once.
        cache.clear();
    }
    cache.insert(key, image.clone());
    image
}

fn image_source(uri: &SharedUri) -> ImageSource {
    match cached_image(uri.as_ref()) {
        Some(image) => ImageSource::Image(image),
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

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = !0u32;
        for byte in data {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }

    /// PNG signature and an IHDR claiming `w` x `h`; enough for the header read, not a decodable image.
    fn png_header(w: u32, h: u32) -> String {
        let mut ihdr = b"IHDR".to_vec();
        ihdr.extend_from_slice(&w.to_be_bytes());
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
        let mut b = b"\x89PNG\r\n\x1a\n".to_vec();
        b.extend_from_slice(&13u32.to_be_bytes());
        b.extend_from_slice(&ihdr);
        b.extend_from_slice(&crc32(&ihdr).to_be_bytes());
        // The decoder reads the header up to the first IDAT chunk; an empty one is enough.
        b.extend_from_slice(&0u32.to_be_bytes());
        b.extend_from_slice(b"IDAT");
        b.extend_from_slice(&crc32(b"IDAT").to_be_bytes());
        format!("data:image/png;base64,{}", STANDARD.encode(b))
    }

    #[test]
    fn only_small_png_and_jpeg_images_resolve() {
        assert!(inline_image(&png_header(64, 64)).is_some());
        assert!(inline_image(&png_header(4096, 4096)).is_none(), "over 16 megapixels");
        assert!(inline_image(&png_header(4097, 1)).is_none(), "side over 4096");
        assert!(inline_image(&png_header(u32::MAX, u32::MAX)).is_none());
        for bad in [
            "https://a.test/x.png",
            "file:///x.png",
            "data:image/svg+xml;base64,PHN2Zz4=",
            "data:image/gif;base64,R0lGODlhAQABAAAAACw=",
            "data:image/webp;base64,UklGRhoAAABXRUJQVlA4",
            "data:image/png,abc",
            "data:text/plain;base64,aGk=",
        ] {
            assert!(inline_image(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn a_rejected_image_is_remembered() {
        let uri = png_header(5000, 5000);
        assert!(cached_image(&uri).is_none());
        assert!(cached_image(&uri).is_none());
    }
}
