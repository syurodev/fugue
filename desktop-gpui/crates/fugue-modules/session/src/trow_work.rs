//! A work group (FUG-409): the "Worked for ..." header, or the step in progress while it runs, the failed count, the
//! entries, and the folds of four or more neighbours. Open by the host's `open_by_default` until the user chooses.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, Div, ElementId, SharedString, Stateful};
use gpui_component::{h_flex, v_flex};

use fugue_store::{TranscriptGroupEntry, TranscriptRowRecord};
use ui_kit::{arriving, chevron_slot, in_sight, pill, pressable, running_dot, unfold, working_text, Press, Tokens, LINE_QUIET, TEXT_SM};

use crate::trow::Ctx;
use crate::trow_line::{line, line_with_children};
use ui_kit::px;

/// A header that opens and closes what is under it: the chevron sits in the icon slot, every line's own place.
fn trigger(
    id: impl Into<ElementId>,
    (open, press): (bool, Option<Press>),
    (running, sweep): (bool, Option<u64>),
    title: SharedString,
    on_toggle: impl Fn(&mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let t = Tokens::of(cx);
    let id = id.into();
    let said = arriving((id.clone(), "words"), title.clone(), working_text("work-sweep", title, sweep));
    let head = h_flex().id(id).min_h(px(LINE_QUIET)).px_1().gap_2().items_center().child(chevron_slot(open, press)).child(
        div()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(px(TEXT_SM))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(if running { t.fg } else { t.fg_muted })
            .child(said),
    );
    pressable(head, on_toggle, cx).children(running.then(|| running_dot(cx)))
}

fn fold(group_key: &str, entry: &TranscriptGroupEntry, ctx: &Ctx, cx: &App) -> AnyElement {
    let key = fugue_store::fold_key(group_key, entry);
    let default = ctx.state.fold_default(entry);
    let open = ctx.state.is_open(&key, default);
    let press = ctx.state.pressed(&key);
    let head = trigger(
        SharedString::from(format!("fold:{key}")),
        (open, press),
        (false, None),
        entry.label.clone().into(),
        ctx.toggler(&key, default),
        cx,
    );
    let t = Tokens::of(cx);
    let members = in_sight(open, press).then(|| {
        v_flex().ml_3().pl_2().border_l_1().border_color(t.border_subtle).children(entry.item_ids.iter().filter_map(|id| line(id, ctx, cx)))
    });
    let members = members.map(|members| unfold(SharedString::from(format!("unfold:{key}")), open, members, press));
    v_flex().child(head).children(members).into_any_element()
}

pub fn group(row: &TranscriptRowRecord, ctx: &Ctx, cx: &App) -> Option<AnyElement> {
    let group = row.group.as_ref()?;
    let open = ctx.state.is_open(&row.key, group.open_by_default);
    let t = Tokens::of(cx);
    let press = ctx.state.pressed(&row.key);
    let mut head = trigger(
        SharedString::from(format!("work:{}", row.key)),
        (open, press),
        (group.running, ctx.shimmer.row(&row.key)),
        group.header.clone().into(),
        ctx.toggler(&row.key, group.open_by_default),
        cx,
    );
    if group.failed > 0 && !group.failed_label.is_empty() {
        head = head.child(pill(group.failed_label.clone(), t.tone_danger.bg, t.tone_danger.fg, cx));
    }
    let entries = in_sight(open, press).then(|| {
        let lines = group.entries.iter().filter_map(|entry| {
            if entry.summary {
                Some(fold(&row.key, entry, ctx, cx))
            } else {
                line_with_children(&entry.item_id, &entry.child_item_ids, &entry.nested_label, entry.nested_open_by_default, ctx, cx)
            }
        });
        v_flex().ml_3().pl_2().border_l_1().border_color(t.border_subtle).children(lines)
    });
    let entries = entries.map(|entries| unfold(SharedString::from(format!("unfold:{}", row.key)), open, entries, press));
    Some(v_flex().w_full().child(head).children(entries).into_any_element())
}
