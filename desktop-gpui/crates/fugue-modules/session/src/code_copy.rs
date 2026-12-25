//! The header of a fenced code block (FUG-610): its language and a copy button, in the block's top right corner. The
//! button copies the code alone, shows a check and "Copied" for two seconds, and is dimmed at rest like the copy
//! button of a message.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, ElementId, SharedString, StyleRefinement, WeakEntity};
use gpui_component::h_flex;
use gpui_component::live_region::LiveRegion;
use gpui_component::text::TextViewStyle;
use gpui_kit_assets::IconName as Lucide;

use fugue_store::Transcript;
use ui_kit::{px, swap_icon_button, ButtonKind, ControlSize, Tokens, ACTION_REST_OPACITY, LINE_CAPTION, TEXT_CAPTION};

/// The host sends no wording of its own for copying a code block, so the button is named here.
const COPY_NAME: &str = "Copy code";
const COPIED_NAME: &str = "Copied";

/// The room kept above the code for the header, so it never covers a line.
const HEADER_ROOM: f32 = 38.0;

/// What the code blocks of one message need to copy: where the "Copied" state lives and how the blocks are told apart.
#[derive(Clone)]
pub struct CodeCopy {
    pub transcript: WeakEntity<Transcript>,
    /// Holds the list the message is in when one of its links is pressed.
    pub hold: crate::trow::HoldFn,
    /// The message the blocks are in; with the block's place in it, the key of its "Copied" state.
    pub owner: SharedString,
    /// The host's "Copied", when it sent one.
    pub copied_label: SharedString,
}

impl CodeCopy {
    /// The hover group of the message: its code buttons go full with its own copy button.
    fn group(&self) -> SharedString {
        crate::trow_actions::group_name(&self.owner)
    }
}

/// The style that leaves room for the header in a code block.
pub fn block_style() -> TextViewStyle {
    TextViewStyle::default().code_block(StyleRefinement::default().pt(px(HEADER_ROOM)))
}

/// The header of one block. `place` tells the blocks of one message apart.
pub fn header(copy: &CodeCopy, place: String, language: Option<SharedString>, code: SharedString, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let key = SharedString::from(format!("code-copy:{}:{place}", copy.owner));
    let copied = copy.transcript.upgrade().is_some_and(|transcript| transcript.read(cx).is_copied(&key));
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
    let caption = language
        .filter(|lang| !copied && !lang.is_empty())
        .map(|lang| div().text_size(px(TEXT_CAPTION)).line_height(px(LINE_CAPTION)).text_color(t.fg_muted).child(lang));
    let (transcript, copy_key) = (copy.transcript.clone(), key.clone());
    let button = swap_icon_button(
        ElementId::from(key),
        ButtonKind::Ghost,
        (Lucide::Copy, Lucide::Check, copied),
        name,
        ControlSize::Compact,
        cx,
        move |_, _, cx| {
            transcript.update(cx, |t, cx| t.copy_text(&copy_key, code.to_string(), cx)).ok();
        },
    )
    .opacity(if copied { 1.0 } else { ACTION_REST_OPACITY })
    .group_hover(copy.group(), |s| s.opacity(1.0))
    .focus_visible(|s| s.opacity(1.0));
    h_flex().gap_1().items_center().children(caption).children(confirmation).child(button).into_any_element()
}
