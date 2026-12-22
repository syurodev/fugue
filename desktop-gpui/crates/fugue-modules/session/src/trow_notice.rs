//! Plain-text host/vendor notice banner for `TranscriptNoticeRow` (FUG-556).
//!
//! Draws a soft-tinted banner keyed by `level` (`info`, `warning`, `danger`) with a distinct
//! non-color Lucide icon (`Info`, `TriangleAlert`, `CircleAlert`), optional repeat pill
//! (`count_label`), optional vault-locked pill (`locked_label`) hiding `text` completely,
//! and an optional `Stop` action calling session `Interrupt` (e.g. `answer_unacknowledged`).

use gpui::prelude::*;
use gpui::{div, AnyElement, App, ElementId, SharedString};
use gpui_component::h_flex;
use gpui_kit_assets::IconName as Lucide;

use fugue_store::TranscriptNoticeRow;
use ui_kit::{lucide, pill, pill_with_icon, Tokens, Tone, ICON_SM, LINE_SM, RADIUS_ROW, TEXT_SM};

use crate::trow::Ctx;
use crate::trow_tasks::action_button;
use ui_kit::px;

/// Visual classification of a notice row's `level` string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoticeLevel {
    Info,
    Warning,
    Danger,
}

pub(crate) fn notice_level(level: &str) -> NoticeLevel {
    match level {
        "danger" | "error" => NoticeLevel::Danger,
        "warning" => NoticeLevel::Warning,
        _ => NoticeLevel::Info,
    }
}

pub(crate) fn notice_icon(level: NoticeLevel) -> Lucide {
    match level {
        NoticeLevel::Info => Lucide::Info,
        NoticeLevel::Warning => Lucide::TriangleAlert,
        NoticeLevel::Danger => Lucide::CircleAlert,
    }
}

fn notice_tone(level: NoticeLevel, tokens: &Tokens) -> Tone {
    match level {
        NoticeLevel::Info => tokens.tone_info,
        NoticeLevel::Warning => tokens.tone_warning,
        NoticeLevel::Danger => tokens.tone_danger,
    }
}

/// Renders a `TranscriptNoticeRow` banner.
///
/// Security: `notice.text` is ALWAYS rendered as plain text (never Markdown).
/// When `notice.locked` is true, zero `notice.text` is rendered and `notice.locked_label` is shown.
pub fn banner(notice: &TranscriptNoticeRow, item_id: &str, ctx: &Ctx, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let level = notice_level(&notice.level);
    let tone = notice_tone(level, t);
    let icon = lucide(notice_icon(level), ICON_SM, cx).text_color(tone.fg).flex_shrink_0();

    let mut content = h_flex().min_w_0().flex_1().flex_wrap().gap_2().items_center();
    if notice.locked {
        let label = if notice.locked_label.is_empty() { "Locked".to_owned() } else { notice.locked_label.clone() };
        content = content.child(pill_with_icon(label, Lucide::Lock, t.tone_neutral.bg, t.tone_neutral.fg, cx));
    } else if !notice.text.is_empty() {
        content = content.child(
            div()
                .min_w_0()
                .text_size(px(TEXT_SM))
                .line_height(px(LINE_SM))
                .text_color(t.fg)
                .child(SharedString::from(notice.text.clone())),
        );
    }
    if !notice.locked && !notice.count_label.is_empty() {
        content = content.child(pill(notice.count_label.clone(), t.tone_neutral.bg, t.tone_neutral.fg, cx));
    }

    let stop_btn = (notice.stop && !notice.stop_label.is_empty() && !ctx.state.locked()).then(|| {
        let id = ElementId::from(SharedString::from(format!("notice-stop:{item_id}")));
        let disabled = ctx.state.interrupt_pending();
        let on_stop = ctx.interrupt_session();
        action_button(id, notice.stop_label.clone(), disabled, level == NoticeLevel::Warning, on_stop, cx)
    });

    h_flex()
        .id(ElementId::from(SharedString::from(format!("notice:{item_id}"))))
        .w_full()
        .min_w_0()
        .gap_2()
        .px_3()
        .py_2()
        .items_center()
        .rounded(px(RADIUS_ROW))
        .border_1()
        .border_color(tone.fg.opacity(0.24))
        .bg(tone.bg)
        .child(icon)
        .child(content)
        .children(stop_btn)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{notice_icon, notice_level, NoticeLevel};
    use gpui_kit_assets::IconName as Lucide;

    #[test]
    fn notice_levels_map_to_distinct_tones_and_icons() {
        assert_eq!(notice_level("info"), NoticeLevel::Info);
        assert_eq!(notice_level(""), NoticeLevel::Info);
        assert_eq!(notice_level("warning"), NoticeLevel::Warning);
        assert_eq!(notice_level("danger"), NoticeLevel::Danger);
        assert_eq!(notice_level("error"), NoticeLevel::Danger);

        assert!(matches!(notice_icon(NoticeLevel::Info), Lucide::Info));
        assert!(matches!(notice_icon(NoticeLevel::Warning), Lucide::TriangleAlert));
        assert!(matches!(notice_icon(NoticeLevel::Danger), Lucide::CircleAlert));
    }
}
