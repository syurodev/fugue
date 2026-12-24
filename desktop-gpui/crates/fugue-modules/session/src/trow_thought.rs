//! The text of a reasoning row (FUG-552): what is drawn under the thought's header line while it is open. The text is
//! plain, with its line breaks and spaces kept (a thought is not Markdown), in the small secondary type; the note under
//! a cut text and its "Show more" are the message path's own.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, SharedString};
use gpui_component::v_flex;

use fugue_store::TranscriptRowRecord;
use ui_kit::{plain_text, Tokens, LINE_SM, TEXT_SM};

use crate::trow::Ctx;
use crate::trow_message::{cut_note, shown};
use ui_kit::px;

/// The thought's text, or the host's placeholder while it is not held yet. `None` when the item is hidden.
pub fn body(row: &TranscriptRowRecord, ctx: &Ctx, cx: &App) -> Option<AnyElement> {
    let shown = shown(row, ctx)?;
    let t = Tokens::of(cx);
    let color = if shown.placeholder { t.fg_subtle } else { t.fg_muted };
    let text = div()
        .w_full()
        .min_w_0()
        .text_size(px(TEXT_SM))
        .line_height(px(LINE_SM))
        .text_color(color)
        .child(plain_text(SharedString::from(format!("thought-text:{}", row.item_id)), shown.text.clone()));
    Some(v_flex().w_full().mt_1().ml_6().px_1().child(text).children(cut_note(&shown, row, ctx, cx)).into_any_element())
}

/// The host's placeholder of a thought the vault holds back, shown with no chevron. `None` for any other thought.
pub fn locked(row: &TranscriptRowRecord, ctx: &Ctx, cx: &App) -> Option<AnyElement> {
    let item = ctx.state.item(&row.item_id)?;
    let words = item.message.as_deref().filter(|m| m.locked && !m.placeholder.is_empty())?;
    let t = Tokens::of(cx);
    let text = SharedString::from(words.placeholder.clone());
    Some(div().mt_1().ml_6().px_1().text_size(px(TEXT_SM)).line_height(px(LINE_SM)).text_color(t.fg_subtle).child(text).into_any_element())
}
