//! Markdown images in transcript messages (FUG-554).
//!
//! Security policy:
//! - The host annotates every image in `TranscriptRowSpec.annotations.images`.
//! - Unannotated or untrusted markdown (`spec == None` or missing from annotations) never fetches
//!   anything; it shows only the alt text fallback.
//! - Local images (`kind == "local"`, `!local_path.is_empty()`) auto-load through `ReadLocalImage`.
//! - Remote allowed images (`kind == "remote" && allowed`) are STRICTLY click-to-load: a keyboard-
//!   focusable `pressable` button shows the host's `load_label` and `load_tooltip` until clicked.
//! - Blocked or failed images render the host's `fallback_label` and `fallback_tooltip` with no
//!   raw error codes and no raw URL in the label.

use crate::file_menu::not_a_name;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{div, img, AnyElement, App, ElementId, ImageSource, ObjectFit, SharedString};
use gpui_component::h_flex;
use gpui_component::tooltip::Tooltip;
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{ImageState, TranscriptImageAnnotation, TranscriptRowSpec};
use ui_kit::px;
use ui_kit::{lucide, pressable, Tokens, COLUMN, CONTROL_H, ICON_SM, LINE_CAPTION, RADIUS_MD, TEXT_CAPTION, TEXT_SM};

/// A piece of prose separated at markdown image syntax `![alt](src)`.
#[derive(Debug, PartialEq, Eq)]
pub enum ImageOrProse<'a> {
    Prose(&'a str),
    Image { alt: &'a str, src: &'a str },
}

/// Splits prose at markdown images `![alt](src)` outside inline code spans.
pub fn split_images(source: &str) -> Vec<ImageOrProse<'_>> {
    let mut out = Vec::new();
    let bytes = source.as_bytes();
    let (mut start, mut i) = (0usize, 0usize);
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let ticks = bytes[i..].iter().take_while(|&&b| b == b'`').count();
            i += ticks;
            while i < bytes.len() {
                if bytes[i] == b'`' && bytes[i..].iter().take_while(|&&b| b == b'`').count() == ticks {
                    i += ticks;
                    break;
                }
                i += 1;
            }
            continue;
        }
        // A picture that is the words of a link stays in its link: cut out, it would leave the link's brackets bare.
        if bytes[i] == b'!' && bytes.get(i + 1) == Some(&b'[') && !source[..i].ends_with('[') && !escaped(&source[..i]) {
            if let Some((alt, src, end)) = parse_image(&source[i..]) {
                let before = &source[start..i];
                if !before.trim().is_empty() {
                    out.push(ImageOrProse::Prose(before));
                }
                out.push(ImageOrProse::Image { alt, src });
                i += end;
                start = i;
                continue;
            }
        }
        i += 1;
    }
    let rest = &source[start..];
    if !rest.trim().is_empty() {
        out.push(ImageOrProse::Prose(rest));
    }
    out
}

/// Whether what follows `before` is taken as written: an odd number of backslashes stands in front of it.
pub(crate) fn escaped(before: &str) -> bool {
    (before.len() - before.trim_end_matches('\\').len()) % 2 == 1
}

fn parse_image(s: &str) -> Option<(&str, &str, usize)> {
    let after_bang = s.strip_prefix("![")?;
    let alt_end = after_bang.find(']')?;
    let alt = &after_bang[..alt_end];
    let after_bracket = after_bang[alt_end + 1..].strip_prefix('(')?;
    let (src, consumed) = parse_destination(after_bracket)?;
    let total = 2 + alt_end + 1 + 1 + consumed;
    Some((alt, src, total))
}

fn parse_destination(s: &str) -> Option<(&str, usize)> {
    if let Some(inner) = s.strip_prefix('<') {
        let close = inner.find('>')?;
        let dest = inner[..close].trim();
        let after = &inner[close + 1..];
        let paren = after.find(')')?;
        return Some((dest, 1 + close + 1 + paren + 1));
    }
    let close = s.find(')')?;
    let raw = s[..close].trim();
    if raw.contains('\n') {
        return None;
    }
    let dest = raw.split_whitespace().next().unwrap_or("");
    Some((dest, close + 1))
}

/// Exact lookup of a markdown image source in the host's annotations.
pub fn find_annotation<'a>(spec: &'a TranscriptRowSpec, src: &str) -> Option<&'a TranscriptImageAnnotation> {
    spec.annotations.as_ref()?.images.iter().find(|img| img.src == src)
}

pub type LoadLocalFn = Arc<dyn Fn(Vec<String>, &mut App)>;
pub type LoadRemoteFn = Arc<dyn Fn(&str, &mut App)>;

/// What `md_blocks` passes to render a single image node with live store state.
#[derive(Clone)]
pub struct ImageContext {
    /// Asks for the local images of these paths.
    pub load_local: LoadLocalFn,
    /// Asks for the remote image of this source; only a click does.
    pub load_remote: LoadRemoteFn,
    pub local: Vec<(String, ImageState)>,
    pub remote: Vec<(String, ImageState)>,
}

impl ImageContext {
    fn local_state(&self, path: &str) -> ImageState {
        self.local.iter().find(|(p, _)| p == path).map(|(_, s)| s.clone()).unwrap_or(ImageState::Idle)
    }

    fn remote_state(&self, src: &str) -> ImageState {
        self.remote.iter().find(|(s, _)| s == src).map(|(_, st)| st.clone()).unwrap_or(ImageState::Idle)
    }
}

/// Collects local image paths in `spec` that are still `Idle` so the caller can auto-load them.
pub fn idle_local_paths(spec: &TranscriptRowSpec, local_states: &[(String, ImageState)]) -> Vec<String> {
    let Some(notes) = spec.annotations.as_ref() else { return Vec::new() };
    notes
        .images
        .iter()
        .filter(|note| note.kind == "local" && !note.local_path.is_empty())
        .filter(|note| {
            let state = local_states.iter().find(|(p, _)| p == &note.local_path).map(|(_, s)| s);
            matches!(state, None | Some(ImageState::Idle))
        })
        .map(|note| note.local_path.clone())
        .collect()
}

pub fn render_image(
    id: ElementId,
    alt: SharedString,
    src: SharedString,
    spec: Option<&TranscriptRowSpec>,
    ctx: Option<&ImageContext>,
    cx: &App,
) -> AnyElement {
    let Some(note) = spec.and_then(|s| find_annotation(s, &src)) else {
        return unannotated_fallback(&alt, cx);
    };
    if note.kind == "local" && !note.local_path.is_empty() {
        let state = ctx.map(|c| c.local_state(&note.local_path)).unwrap_or(ImageState::Idle);
        return match state {
            ImageState::Loaded { image, width, height } => loaded_image(image, width, height, cx),
            ImageState::Idle | ImageState::Loading => loading_box(alt, cx),
            ImageState::Failed | ImageState::Held | ImageState::Thumb { .. } => {
                host_fallback(id, &note.fallback_label, &note.fallback_tooltip, cx)
            }
        };
    }
    if note.kind == "remote" && note.allowed {
        let state = ctx.map(|c| c.remote_state(&note.src)).unwrap_or(ImageState::Idle);
        return match state {
            ImageState::Loaded { image, width, height } => loaded_image(image, width, height, cx),
            ImageState::Loading => loading_box(SharedString::from(note.load_label.clone()), cx),
            ImageState::Idle => match ctx {
                Some(img_ctx) => click_to_load(id, note, img_ctx, cx),
                None => host_fallback(id, &note.fallback_label, &note.fallback_tooltip, cx),
            },
            ImageState::Failed | ImageState::Held | ImageState::Thumb { .. } => {
                host_fallback(id, &note.fallback_label, &note.fallback_tooltip, cx)
            }
        };
    }
    host_fallback(id, &note.fallback_label, &note.fallback_tooltip, cx)
}

fn loaded_image(image: Arc<gpui::Image>, width: u32, height: u32, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let mut el = img(ImageSource::Image(image)).max_w(px(COLUMN)).object_fit(ObjectFit::Contain);
    if width > 0 && height > 0 {
        let display_w = (width as f32).min(COLUMN);
        let display_h = display_w * (height as f32 / width as f32);
        el = el.w(px(display_w)).h(px(display_h));
    }
    let frame =
        div().max_w(px(COLUMN)).rounded(px(RADIUS_MD)).border_1().border_color(t.border_subtle).overflow_hidden().bg(t.fill_soft).child(el);
    div().flex().child(frame).into_any_element()
}

fn click_to_load(id: ElementId, note: &TranscriptImageAnnotation, ctx: &ImageContext, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let label = SharedString::from(note.load_label.clone());
    let tip = SharedString::from(note.load_tooltip.clone());
    let (load, src) = (ctx.load_remote.clone(), note.src.clone());
    let on_press = move |cx: &mut App| load(&src, cx);
    let inner = div()
        .id(id)
        .min_h(px(CONTROL_H))
        .px_3()
        .py_1()
        .flex()
        .items_center()
        .gap_2()
        .text_size(px(TEXT_SM))
        .text_color(t.fg)
        .child(lucide(Lucide::Image, ICON_SM, cx).text_color(t.fg_muted))
        .child(label);
    let el = pressable(inner, on_press, cx).rounded(px(RADIUS_MD)).border_color(t.border_subtle).bg(t.fill_soft);
    let el = if tip.is_empty() { el } else { el.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx)) };
    not_a_name(div().flex()).child(el).into_any_element()
}

fn loading_box(label: SharedString, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    h_flex()
        .min_h(px(CONTROL_H))
        .px_3()
        .py_1()
        .gap_2()
        .items_center()
        .rounded(px(RADIUS_MD))
        .border_1()
        .border_color(t.border_subtle)
        .bg(t.fill_soft)
        .text_size(px(TEXT_CAPTION))
        .line_height(px(LINE_CAPTION))
        .text_color(t.fg_muted)
        .child(lucide(Lucide::Image, ICON_SM, cx).text_color(t.fg_subtle))
        .when(!label.is_empty(), |el| el.child(label))
        .into_any_element()
}

fn host_fallback(id: ElementId, label: &str, tooltip: &str, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let text = SharedString::from(label.to_owned());
    let tip = SharedString::from(tooltip.to_owned());
    let el = div()
        .id(id)
        .min_h(px(24.0))
        .px_2()
        .py_1()
        .flex()
        .items_center()
        .gap_1()
        .rounded(px(RADIUS_MD))
        .border_1()
        .border_color(t.border_subtle)
        .bg(t.fill_soft)
        .text_size(px(TEXT_CAPTION))
        .line_height(px(LINE_CAPTION))
        .text_color(t.fg_muted)
        .child(lucide(Lucide::ImageOff, ICON_SM, cx).text_color(t.fg_subtle))
        .child(text);
    let el = if tip.is_empty() { el } else { el.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx)) };
    div().flex().child(el).into_any_element()
}

fn unannotated_fallback(alt: &str, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let text = if alt.is_empty() { "[image]".to_owned() } else { format!("[image: {alt}]") };
    div().text_size(px(TEXT_CAPTION)).line_height(px(LINE_CAPTION)).text_color(t.fg_muted).child(text).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_markdown_images_outside_inline_code() {
        let src = "Before\n\n![diagram](docs/arch.png)\n\nUse `![ignored](x.png)` inline.\n![chart](<https://example.com/a.png> \"title\")";
        let parts = split_images(src);
        assert_eq!(parts.len(), 4);
        assert!(matches!(parts[0], ImageOrProse::Prose(_)));
        assert_eq!(parts[1], ImageOrProse::Image { alt: "diagram", src: "docs/arch.png" });
        assert!(matches!(parts[2], ImageOrProse::Prose(_)));
        assert_eq!(parts[3], ImageOrProse::Image { alt: "chart", src: "https://example.com/a.png" });
    }

    #[test]
    fn finds_exact_image_annotation() {
        let spec = TranscriptRowSpec {
            annotations: Some(fugue_store::TranscriptTextAnnotations {
                images: vec![TranscriptImageAnnotation {
                    src: "https://example.com/a.png".into(),
                    kind: "remote".into(),
                    allowed: true,
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(find_annotation(&spec, "https://example.com/a.png").is_some());
        assert!(find_annotation(&spec, "https://example.com/b.png").is_none());
        assert!(find_annotation(&spec, "https://EXAMPLE.com/a.png").is_none());
    }
}

#[cfg(test)]
mod badge_tests {
    use super::*;

    #[test]
    fn a_picture_inside_a_link_is_left_to_the_link() {
        let badge = "[![CI](https://a.test/b.png)](https://a.test)";
        assert_eq!(split_images(badge), [ImageOrProse::Prose(badge)]);
    }
}
