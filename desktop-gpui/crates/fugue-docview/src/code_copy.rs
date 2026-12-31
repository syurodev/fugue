//! The header of a fenced code block (FUG-610): its language and a copy button, in the block's top right corner. The
//! button copies the code alone, shows a check and "Copied" for two seconds, and is dimmed at rest like the copy
//! button of a message. The frame of a block that scrolls sideways is here too (`card`).

use crate::file_menu::not_a_name;
use gpui::prelude::*;
use std::sync::Arc;

use gpui::{div, AnyElement, App, Div, ElementId, SharedString, StyleRefinement};
use gpui_component::live_region::LiveRegion;
use gpui_component::text::TextViewStyle;
use gpui_component::{h_flex, ActiveTheme as _};
use gpui_kit_assets::IconName as Lucide;

use ui_kit::{
    frameless, is_hidden_char, px, swap_icon_button, ButtonKind, ControlSize, Tokens, ACTION_REST_OPACITY, LINE_CAPTION, TEXT_CAPTION,
};

/// The host sends no wording of its own for copying a code block, so the button is named here.
const COPY_NAME: &str = "Copy code";
const COPIED_NAME: &str = "Copied";

/// The room kept above the code for the header, so it never covers a line.
const HEADER_ROOM: f32 = 38.0;

/// The most of a fence's language that is shown, in characters and in design pixels. It is model output: nothing bounds
/// it, and in a list or a quote the Kit places the header by its own width, so the header must bound itself.
const LANGUAGE_CHARS: usize = 24;
const LANGUAGE_W: f32 = 96.0;

/// Keeps the view where it is while the reader uses what they pressed (FUG-644).
pub type HoldFn = Arc<dyn Fn(&mut App) + Send + Sync>;

/// Says whether the block of a key was just copied.
pub type CopiedFn = Arc<dyn Fn(&str, &App) -> bool + Send + Sync>;
/// Puts the code of the block of a key on the clipboard.
pub type CopyFn = Arc<dyn Fn(&str, String, &mut App) + Send + Sync>;

/// What the code blocks of one text need to copy: where the "Copied" state lives and how the blocks are told apart.
#[derive(Clone)]
pub struct CodeCopy {
    /// Whether the block of this key was just copied.
    pub copied: CopiedFn,
    /// Puts the code on the clipboard and notes the key as copied.
    pub copy: CopyFn,
    /// The hover group of the text: its code buttons go full with its own copy button.
    pub group: SharedString,
    /// Holds the list the text is in when one of its links is pressed.
    pub hold: HoldFn,
    /// The text the blocks are in; with the block's place in it, the key of its "Copied" state.
    pub owner: SharedString,
    /// The host's "Copied", when it sent one.
    pub copied_label: SharedString,
}

/// The style that leaves room for the header in a code block.
pub fn block_style() -> TextViewStyle {
    TextViewStyle::default().code_block(StyleRefinement::default().pt(px(HEADER_ROOM)))
}

/// The style of a block inside `card`, which has the frame: here only the code is left to scroll.
pub fn bare_block_style() -> TextViewStyle {
    TextViewStyle::default().code_block(frameless().pt(px(HEADER_ROOM)))
}

/// The style of the code of a block whose header is a row of its own (a diagram's): no room is kept for it.
pub fn headed_block_style() -> TextViewStyle {
    TextViewStyle::default().code_block(frameless().pt(px(8.0)))
}

/// The frame of a code block, as the Kit draws it. It goes around the scroll area: on the scrolled block it would be as
/// wide as the longest line, with its right side out of view (FUG-686).
pub fn card(cx: &App) -> Div {
    let theme = cx.theme();
    div().relative().w_full().min_w_0().overflow_hidden().rounded(theme.radius).border_1().border_color(theme.border).bg(theme.muted)
}

/// The language as the header shows it: without the characters that would hide or reorder text, and cut short.
fn shown_language(language: &str) -> String {
    language.chars().filter(|c| !is_hidden_char(*c)).take(LANGUAGE_CHARS).collect()
}

/// The header of one block. `place` tells the blocks of one message apart.
pub fn header(copy: &CodeCopy, place: String, language: Option<SharedString>, code: SharedString, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let key = SharedString::from(format!("code-copy:{}:{place}", copy.owner));
    let copied = (copy.copied)(&key, cx);
    let name = match (copied, copy.copied_label.is_empty()) {
        (false, _) => SharedString::from(COPY_NAME),
        (true, true) => SharedString::from(COPIED_NAME),
        (true, false) => copy.copied_label.clone(),
    };
    // A live region, so a screen reader announces "Copied" without moving the focus.
    let confirmation = copied.then(|| {
        LiveRegion::new(SharedString::from(format!("live:{key}")), name.clone())
            .text_size(px(TEXT_CAPTION))
            .line_height(px(LINE_CAPTION))
            .text_color(t.fg_muted)
    });
    // "Copied" takes the language's place, so the button stays where it is.
    let caption = language.map(|lang| shown_language(&lang)).filter(|lang| !copied && !lang.is_empty()).map(|lang| {
        let caption = div().min_w_0().max_w(px(LANGUAGE_W)).truncate();
        caption.text_size(px(TEXT_CAPTION)).line_height(px(LINE_CAPTION)).text_color(t.fg_muted).child(SharedString::from(lang))
    });
    let (put, copy_key) = (copy.copy.clone(), key.clone());
    let button = swap_icon_button(
        ElementId::from(key),
        ButtonKind::Ghost,
        (Lucide::Copy, Lucide::Check, copied),
        name,
        ControlSize::Compact,
        cx,
        move |_, _, cx| {
            put(&copy_key, code.to_string(), cx);
        },
    )
    .opacity(if copied { 1.0 } else { ACTION_REST_OPACITY })
    .group_hover(copy.group.clone(), |s| s.opacity(1.0))
    .focus_visible(|s| s.opacity(1.0));
    let header = h_flex().min_w_0().max_w_full().gap_1().items_center().children(caption).children(confirmation).child(button);
    not_a_name(header).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_language_is_shown_without_hidden_characters() {
        assert_eq!(shown_language("rust"), "rust");
        assert_eq!(shown_language("r\u{202E}us\u{2066}t\u{7}\u{200B}"), "rust");
        assert_eq!(shown_language("\u{202E}\u{FEFF}"), "");
    }

    #[test]
    fn a_long_language_is_cut() {
        assert_eq!(shown_language(&"a".repeat(300)), "a".repeat(LANGUAGE_CHARS));
        assert_eq!(shown_language(&"é".repeat(300)).chars().count(), LANGUAGE_CHARS);
    }
}
