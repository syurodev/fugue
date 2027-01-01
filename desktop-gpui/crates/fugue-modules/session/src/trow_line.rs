//! One line of a work group (FUG-409): the host's `label`, `object` and right-hand cell of an item, with its edit counts,
//! its subagent status line and tally, and the label of an action it waits for. Nothing here words or classifies.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, ElementId, IntoElement, SharedString};
use gpui_component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{tool_default_open, tool_toggle_key, TranscriptRowSpec};
use ui_kit::{chevron_slot, icon_slot, in_sight, pill, pressable, running_dot, tabular_figures, unfold, Tokens, LINE_QUIET, TEXT_SM};

use crate::trow::Ctx;
use crate::trow_detail;
use ui_kit::px;

/// The glyph of a verb. The verb is the host's word; this only picks a picture for it.
fn icon(verb: &str) -> Lucide {
    match verb {
        "read" => Lucide::FileText,
        "edited" => Lucide::FilePen,
        "created" => Lucide::FilePlus,
        "deleted" => Lucide::FileMinus,
        "searched" => Lucide::Search,
        "listed" => Lucide::Folder,
        "ran" => Lucide::Terminal,
        "fetched" | "web" => Lucide::Globe,
        "subagent" => Lucide::Bot,
        "plan" => Lucide::ListTodo,
        "approval" => Lucide::CircleQuestionMark,
        "question" => Lucide::MessageCircleQuestionMark,
        "hook" => Lucide::Webhook,
        _ => Lucide::Wrench,
    }
}

fn right_cell(spec: &TranscriptRowSpec, item_id: &str, cx: &App) -> Vec<AnyElement> {
    let t = Tokens::of(cx);
    let mut cells: Vec<AnyElement> = Vec::new();
    if spec.added > 0 || spec.removed > 0 {
        let counts = h_flex()
            .gap_1()
            .text_size(px(TEXT_SM))
            .font_features(tabular_figures())
            .child(div().text_color(t.status_success).child(format!("+{}", spec.added)))
            .child(div().text_color(t.status_danger).child(format!("\u{2212}{}", spec.removed)));
        cells.push(counts.into_any_element());
    }
    if let Some(chips) = crate::trow_plan::chips(&spec.chips, item_id, cx) {
        cells.push(chips);
    }
    let text = |s: &str, color| div().flex_shrink_0().text_size(px(TEXT_SM)).text_color(color).child(SharedString::from(s.to_owned()));
    if !spec.status_line.is_empty() {
        cells.push(text(&spec.status_line, t.fg_muted).into_any_element());
    } else if !spec.result.is_empty() {
        cells.push(text(&spec.result, if spec.result_danger { t.status_danger } else { t.fg_subtle }).into_any_element());
    }
    if spec.tally > 0 {
        cells.push(pill(spec.tally.to_string(), t.tone_neutral.bg, t.tone_neutral.fg, cx).into_any_element());
    }
    cells
}

/// The line of one item, or `None` for a hidden item or one the lists do not name.
pub fn line(item_id: &str, ctx: &Ctx, cx: &App) -> Option<AnyElement> {
    let item = ctx.state.item(item_id)?;
    let spec = &item.spec;
    if spec.hidden {
        return None;
    }
    if let (false, Some(open_run)) = (spec.resumed_run_id.is_empty(), ctx.open_run.clone()) {
        return Some(crate::trow_resumed::line(item_id, item, open_run, ctx, cx));
    }
    let t = Tokens::of(cx);
    let mono = !spec.command.is_empty() || !spec.path.is_empty();
    let mut object =
        div().min_w_0().flex_1().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(TEXT_SM)).text_color(t.fg_subtle);
    if mono {
        object = object.font_family(cx.theme().mono_font_family.clone());
    }
    let label_color = if spec.running { t.fg } else { t.fg_muted };
    let open = spec.opens && ctx.state.tool_is_open(item_id);
    let press = ctx.state.pressed(&tool_toggle_key(item_id));
    let lead = if spec.opens { chevron_slot(open, press) } else { icon_slot(icon(&spec.verb), spec.running, cx) };
    let mut row = h_flex().min_h(px(LINE_QUIET)).px_1().gap_2().items_center().child(lead).child(
        div()
            .flex_shrink_0()
            .text_size(px(TEXT_SM))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(label_color)
            .child(spec.label.clone()),
    );
    if spec.opens && spec.running {
        row = row.child(running_dot(cx));
    }
    let words = SharedString::from(spec.object.clone());
    let named = crate::trow_file::target(spec);
    if let Some(file) = named.clone() {
        row = fugue_docview::menu_on_press(row, file, false, fugue_docview::named_by(ctx.open_file.clone(), item_id));
    }
    let object = match named {
        // As wide as its words: a press beside the name is the row's, which folds the detail.
        Some(file) => {
            object.flex().child(crate::trow_file::link(item_id, words, file, fugue_docview::named_by(ctx.open_file.clone(), item_id), cx))
        }
        None => object.child(words),
    };
    row = row.child(object).children(right_cell(spec, item_id, cx));
    let controls = crate::trow_tasks::row_controls(spec, item_id, ctx, cx);
    if !spec.opens {
        if let Some(controls) = controls {
            return Some(
                h_flex().w_full().min_w_0().gap_2().items_center().child(row.flex_1().min_w_0()).child(controls).into_any_element(),
            );
        }
        return Some(row.into_any_element());
    }
    let key = tool_toggle_key(item_id);
    let default_open = tool_default_open(item);
    let trigger =
        pressable(row.id(ElementId::from(SharedString::from(key.clone()))).flex_1().min_w_0(), ctx.toggler(&key, default_open), cx);
    let header = match controls {
        Some(controls) => h_flex().w_full().min_w_0().gap_2().items_center().child(trigger).child(controls).into_any_element(),
        None => trigger.into_any_element(),
    };
    let detail = in_sight(open, press).then(|| {
        let id = SharedString::from(format!("unfold:{key}"));
        unfold(id, open, trow_detail::render(item_id, ctx, cx), press)
    });
    Some(v_flex().w_full().min_w_0().child(header).children(detail).into_any_element())
}

/// A line and, under a subagent line, the items nested in it. When the host supplies `nested_label`
/// (e.g. "3 nested actions"), the nested items fold behind a collapsible row using `nested_open_by_default`.
pub fn line_with_children(
    item_id: &str,
    children: &[String],
    nested_label: &str,
    nested_open_by_default: bool,
    ctx: &Ctx,
    cx: &App,
) -> Option<AnyElement> {
    let head = line(item_id, ctx, cx)?;
    let nested_ids: Vec<&String> = children.iter().filter(|id| ctx.state.item(id).is_some_and(|i| !i.spec.hidden)).collect();
    if nested_ids.is_empty() {
        return Some(head);
    }
    let t = Tokens::of(cx);
    if !nested_label.is_empty() {
        let key = fugue_store::nested_key(item_id);
        let open = ctx.state.is_open(&key, nested_open_by_default);
        let press = ctx.state.pressed(&key);
        let trigger = h_flex()
            .id(ElementId::from(SharedString::from(key.clone())))
            .min_h(px(LINE_QUIET))
            .px_1()
            .gap_2()
            .items_center()
            .child(chevron_slot(open, press))
            .child(div().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(SharedString::from(nested_label.to_owned())));
        let trigger = pressable(trigger, ctx.toggler(&key, nested_open_by_default), cx);
        let body = in_sight(open, press).then(|| {
            let nested: Vec<AnyElement> = nested_ids.iter().filter_map(|id| line(id, ctx, cx)).collect();
            v_flex().ml_3().pl_2().border_l_1().border_color(t.border_subtle).children(nested)
        });
        return Some(
            v_flex()
                .child(head)
                .child(
                    v_flex()
                        .ml_3()
                        .pl_2()
                        .border_l_1()
                        .border_color(t.border_subtle)
                        .child(trigger)
                        .children(body.map(|body| unfold(SharedString::from(format!("unfold:{key}")), open, body, press))),
                )
                .into_any_element(),
        );
    }
    let nested: Vec<AnyElement> = nested_ids.iter().filter_map(|id| line(id, ctx, cx)).collect();
    if nested.is_empty() {
        return Some(head);
    }
    Some(v_flex().child(head).child(v_flex().ml_3().pl_2().border_l_1().border_color(t.border_subtle).children(nested)).into_any_element())
}
