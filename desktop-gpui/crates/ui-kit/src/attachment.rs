//! The chip of an attached file (FUG-580), over the Kit's `Attachment`: a thumbnail or a file icon, the name with its
//! end kept, the size or what is happening, and the caller's remove button (the Kit's own appears on hover only, so it
//! cannot be reached by keyboard).

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{ElementId, ImageSource, RenderImage, SharedString};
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
    let head = max.saturating_sub(tail + 1);
    let start: String = name.chars().take(head).collect();
    let end: String = name.chars().skip(count - tail).collect();
    format!("{start}\u{2026}{end}")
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
    // A failed chip with a thumbnail would cover it with the Kit's scrim, which is the point: it cannot be sent.
    Attachment::new()
        .id(id)
        .with_size(Size::Small)
        .status(status)
        .tooltip(face.tip.unwrap_or_else(|| face.name.clone()))
        .media(media)
        .content(
            AttachmentContent::new()
                // Cut by the room there is, not by a count: the middle goes, the end with the extension stays.
                .title(AttachmentTitle::new(face.name).text_ellipsis_middle())
                .description(AttachmentDescription::new(face.detail)),
        )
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
    fn sizes_are_worded_as_the_host_words_them() {
        assert_eq!([size_label(12), size_label(2048), size_label(3 * 1024 * 1024 + 104_858)], ["12 B", "2 KB", "3.1 MB"]);
    }
}
