//! The chip of an attached file (FUG-580), over the Kit's `Attachment`: a thumbnail or a file icon, the name with its
//! end kept, the size or what is happening, and the caller's remove button (the Kit's own appears on hover only, so it
//! cannot be reached by keyboard).

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    canvas, div, App, ElementId, FontWeight, ImageSource, Pixels, RenderImage, SharedString, TextAlign, TextStyle, TruncateFrom, Window,
};
use gpui_component::attachment::{
    Attachment, AttachmentActions, AttachmentContent, AttachmentDescription, AttachmentMedia, AttachmentStatus, AttachmentTitle,
};
use gpui_component::button::Button;
use gpui_component::{Icon, Sizable as _, Size};
use gpui_kit_assets::IconName as Lucide;

use crate::px;
use crate::widgets::ICON_MD;

/// The width of one chip, and the room it takes beside and under it.
pub const ATTACHMENT_CHIP_W: f32 = 232.0;
pub const ATTACHMENT_GAP: f32 = 6.0;
/// The tallest a strip of chips grows before it scrolls: three rows and a part of the fourth, so more is in sight.
pub const ATTACHMENT_STRIP_MAX_H: f32 = 164.0;

/// What a chip shows.
pub struct ChipFace {
    pub name: SharedString,
    pub detail: SharedString,
    pub icon: Lucide,
    pub thumb: Option<Arc<RenderImage>>,
    pub busy: bool,
    pub refused: bool,
    /// What the tooltip says; `None` for the name.
    pub tip: Option<SharedString>,
}

/// The icon of a file or folder that goes by its path, by what its name says it is.
pub fn path_icon(name: &str, folder: bool) -> Lucide {
    let extension = name.rsplit_once('.').map_or(String::new(), |(_, e)| e.to_ascii_lowercase());
    match extension.as_str() {
        _ if folder => Lucide::Folder,
        "md" | "markdown" | "txt" | "rst" | "log" | "csv" => Lucide::FileText,
        "rs" | "go" | "ts" | "tsx" | "js" | "jsx" | "java" | "kt" | "py" | "lua" | "sh" | "c" | "h" | "cpp" | "css" | "html" | "sql"
        | "json" | "toml" | "yaml" | "yml" | "xml" | "proto" => Lucide::FileCode,
        _ => Lucide::File,
    }
}

/// `name` cut in the middle to at most `max` characters: the extension, and what stands before it, stay.
pub fn middle(name: &str, max: usize) -> String {
    let count = name.chars().count();
    if count <= max {
        return name.to_owned();
    }
    let extension = name.rfind('.').map_or(0, |at| name[at..].chars().count());
    // At least three characters before the extension, never more than the room less a start.
    let tail = (extension + 3).max(max / 3).min(max.saturating_sub(3));
    // In a very short cut the extension still stands.
    let tail = tail.max(extension.min(max.saturating_sub(2)));
    let head = max.saturating_sub(tail + 1);
    let start: String = name.chars().take(head).collect();
    let end: String = name.chars().skip(count - tail).collect();
    format!("{start}\u{2026}{end}")
}

/// Past this the text after the last dot is not an extension.
const LONGEST_EXTENSION: usize = 16;

/// A name as a chip shows it: one of only spaces in quotes, so that the chip is not blank.
pub fn shown_name(name: &str) -> String {
    if name.trim().is_empty() {
        format!("\"{name}\"")
    } else {
        name.to_owned()
    }
}

/// The stem, and the extension that is never cut (empty when there is none).
fn stem_and_extension(name: &str) -> (&str, &str) {
    let (stem, extension) = name.split_at(name.rfind('.').unwrap_or(name.len()));
    if stem.is_empty() || extension.chars().count() > LONGEST_EXTENSION {
        (name, "")
    } else {
        (stem, extension)
    }
}

/// `name` as it fits in `width`: the stem loses its middle, the extension stays whole.
fn fitted(name: &str, width: Pixels, style: &TextStyle, window: &mut Window, cx: &mut App) -> SharedString {
    let size = style.font_size.to_pixels(window.rem_size());
    let measure = |text: &str| window.text_system().shape_line(text.to_owned().into(), size, &[style.to_run(text.len())], None).width;
    if measure(name) <= width {
        return name.to_owned().into();
    }
    let (stem, extension) = stem_and_extension(name);
    let room = width - measure(extension);
    let mut wrapper = cx.text_system().line_wrapper(style.font(), size);
    let (stem, _) = wrapper.truncate_line(stem.to_owned().into(), room, "\u{2026}", &[style.to_run(stem.len())], TruncateFrom::Middle);
    format!("{stem}{extension}").into()
}

/// The name line, cut by the room it is laid out in. Painted here: GPUI's own middle cut keeps a third of the room for
/// the end, which loses the start of a long extension.
fn name_line(name: String) -> impl IntoElement {
    let line = canvas(
        move |bounds, window, cx| {
            let style = window.text_style();
            let text = fitted(&name, bounds.size.width, &style, window, cx);
            let size = style.font_size.to_pixels(window.rem_size());
            window.text_system().shape_line(text.clone(), size, &[style.to_run(text.len())], None)
        },
        |bounds, line, window, cx| {
            // A line that cannot be painted is left out; the tooltip still has the name.
            line.paint(bounds.origin, bounds.size.height, TextAlign::Left, None, window, cx).ok();
        },
    );
    // The space gives the line its height.
    div().relative().w_full().font_weight(FontWeight::MEDIUM).child("\u{a0}").child(line.absolute().top_0().left_0().size_full())
}

/// The chip. `id` names the file; `remove` is the caller's button.
pub fn attachment_chip(id: impl Into<ElementId>, face: ChipFace, remove: Button) -> Attachment {
    let media = match face.thumb {
        Some(thumb) => AttachmentMedia::new().src(ImageSource::Render(thumb)),
        None => AttachmentMedia::new().child(Icon::new(face.icon).with_size(Size::Size(px(ICON_MD)))),
    };
    let status = match (face.refused, face.busy) {
        (true, _) => AttachmentStatus::Failed,
        (false, true) => AttachmentStatus::Processing,
        (false, false) => AttachmentStatus::Complete,
    };
    let name = shown_name(&face.name);
    // While it is busy the Kit's title, which shimmers, draws it.
    let content = if face.busy {
        AttachmentContent::new().title(AttachmentTitle::new(name).text_ellipsis_middle())
    } else {
        AttachmentContent::new().child(name_line(name))
    };
    // A failed chip with a thumbnail would cover it with the Kit's scrim, which is the point: it cannot be sent.
    Attachment::new()
        .id(id)
        .with_size(Size::Small)
        .status(status)
        .tooltip(face.tip.unwrap_or_else(|| face.name.clone()))
        .media(media)
        .content(content.description(AttachmentDescription::new(face.detail)))
        .actions(AttachmentActions::new().child(remove))
        .w(px(ATTACHMENT_CHIP_W))
}

/// A byte count as the host words one: B, KB or MB.
pub fn size_label(bytes: u64) -> String {
    if bytes < 1 << 10 {
        format!("{bytes} B")
    } else if bytes < 1 << 20 {
        format!("{} KB", (bytes + 512) >> 10)
    } else {
        format!("{:.1} MB", bytes as f64 / f64::from(1 << 20))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_name_loses_its_middle_and_keeps_its_extension() {
        assert_eq!(middle("notes.md", 18), "notes.md");
        let cut = middle("quarterly-report-final-v2.pdf", 18);
        assert_eq!(cut.chars().count(), 18);
        assert!(cut.starts_with("quar") && cut.ends_with("v2.pdf") && cut.contains('\u{2026}'), "{cut}");
        let wide = middle(&format!("{}.markdown", "é".repeat(40)), 18);
        assert!(wide.ends_with(".markdown") && wide.chars().count() <= 18, "{wide}");
    }

    #[test]
    fn the_extension_is_apart_from_the_stem_that_is_cut() {
        assert_eq!(stem_and_extension("application-production-config.properties"), ("application-production-config", ".properties"));
        assert_eq!(stem_and_extension("report.final.yaml"), ("report.final", ".yaml"));
        for whole in [".properties", "Makefile", "a.not an extension at all"] {
            assert_eq!(stem_and_extension(whole), (whole, ""), "{whole}");
        }
    }

    #[test]
    fn a_name_of_only_spaces_is_shown_in_quotes() {
        assert_eq!(shown_name("   "), "\"   \"");
        assert_eq!(shown_name(" a "), " a ");
    }

    #[test]
    fn sizes_are_worded_as_the_host_words_them() {
        assert_eq!([size_label(12), size_label(2048), size_label(3 * 1024 * 1024 + 104_858)], ["12 B", "2 KB", "3.1 MB"]);
    }
}
