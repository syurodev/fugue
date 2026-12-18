//! The quiet rows of the projection (FUG-409): reasoning, a hook run, a compaction, a vendor exit, a published code
//! change, a turn's file diff and any other item the host reads as a single line. Each draws the host's own words;
//! vendor text (a compaction's summary, a stderr tail, a hook's output) is plain text, never Markdown.

use gpui::prelude::*;
use gpui::{div, px, AnyElement, App, ElementId, SharedString};
use gpui_component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit_assets::IconName as Lucide;

use fugue_kit::{lucide, pill, Tokens, ICON_SM, RADIUS_SM, TEXT_CAPTION, TEXT_SM};
use fugue_store::{RowDetail, TranscriptRowRecord, TranscriptRowSpec};

use crate::trow::Ctx;
use crate::trow_line::LINE_H;

/// How a quiet row reads: neutral, or in the danger or warning tone of a failure or a wait.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    Quiet,
    Danger,
    Warning,
}

/// An icon, a title, an optional muted second part and an optional trailing label; `body` (vendor text) shows
/// under the line when the row is open. `key` is `Some` when there is something to open.
struct Quiet<'a> {
    icon: Lucide,
    title: String,
    detail: String,
    trailing: Vec<(String, Tone)>,
    tone: Tone,
    body: Option<&'a str>,
    key: Option<String>,
}

impl<'a> Quiet<'a> {
    fn new(icon: Lucide, title: impl Into<String>) -> Self {
        Self { icon, title: title.into(), detail: String::new(), trailing: Vec::new(), tone: Tone::Quiet, body: None, key: None }
    }
}

fn draw(q: Quiet, ctx: &Ctx, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let open = q.key.as_ref().is_some_and(|k| ctx.state.is_open(k, false));
    let mut line = h_flex().min_h(px(LINE_H)).px_1().gap_2().items_center().child(lucide(q.icon, ICON_SM, cx));
    line = line.child(
        div()
            .flex_shrink_0()
            .text_size(px(TEXT_SM))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(t.fg_muted)
            .child(SharedString::from(q.title)),
    );
    line = line.child(
        div()
            .min_w_0()
            .flex_1()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(px(TEXT_SM))
            .text_color(t.fg_subtle)
            .child(SharedString::from(q.detail)),
    );
    for (label, tone) in q.trailing {
        let color = match tone {
            Tone::Quiet => (t.tone_neutral.bg, t.tone_neutral.fg),
            Tone::Danger => (t.tone_danger.bg, t.tone_danger.fg),
            Tone::Warning => (t.tone_warning.bg, t.tone_warning.fg),
        };
        line = line.child(pill(label, color.0, color.1, cx));
    }
    let line = match &q.key {
        Some(key) => {
            let chevron = if open { Lucide::ChevronDown } else { Lucide::ChevronRight };
            h_flex()
                .id(ElementId::from(SharedString::from(format!("quiet:{key}"))))
                .cursor_pointer()
                .rounded(px(RADIUS_SM))
                .hover(|s| s.bg(t.fill_soft))
                .on_click({
                    let toggle = ctx.toggler(key, false);
                    move |_, _, cx| toggle(cx)
                })
                .child(lucide(chevron, ICON_SM, cx))
                .child(line.flex_1().min_w_0())
                .into_any_element()
        }
        None => line.into_any_element(),
    };
    let body = q.body.filter(|text| open && !text.trim().is_empty()).map(|text| {
        div()
            .mt_1()
            .ml_6()
            .px_3()
            .py_2()
            .rounded(px(RADIUS_SM))
            .bg(t.fill_soft)
            .font_family(cx.theme().mono_font_family.clone())
            .text_size(px(TEXT_SM))
            .line_height(px(16.0))
            .text_color(t.fg_muted)
            .child(SharedString::from(text.to_owned()))
    });
    let tint = match q.tone {
        Tone::Quiet => None,
        Tone::Danger => Some(t.tone_danger.bg),
        Tone::Warning => Some(t.tone_warning.bg),
    };
    v_flex().w_full().rounded(px(RADIUS_SM)).when_some(tint, |el, bg| el.bg(bg).px_1()).child(line).children(body).into_any_element()
}

fn spec_of<'a>(row: &TranscriptRowRecord, ctx: &'a Ctx) -> Option<&'a TranscriptRowSpec> {
    ctx.state.item(&row.item_id).map(|item| &*item.spec).filter(|spec| !spec.hidden)
}

pub fn reasoning(row: &TranscriptRowRecord, ctx: &Ctx, cx: &App) -> Option<AnyElement> {
    let spec = spec_of(row, ctx)?;
    let label = match &spec.detail {
        Some(RowDetail::Reasoning(r)) if !r.label.is_empty() => r.label.clone(),
        _ => spec.label.clone(),
    };
    (!label.is_empty()).then(|| draw(Quiet::new(Lucide::Brain, label), ctx, cx))
}

pub fn other(row: &TranscriptRowRecord, ctx: &Ctx, cx: &App) -> Option<AnyElement> {
    let spec = spec_of(row, ctx)?;
    let item_key = |kind: &str| Some(format!("{kind}:{}", row.item_id));
    let quiet = match &spec.detail {
        Some(RowDetail::Hook(h)) => {
            let failed = h.outcome == "failed";
            let mut q = Quiet::new(Lucide::Webhook, "Hook");
            q.detail = format!("{} {}{}", h.name, h.mark, if h.failure.is_empty() { String::new() } else { format!(" {}", h.failure) });
            q.tone = if failed { Tone::Danger } else { Tone::Quiet };
            q.body = Some(&h.output).filter(|o| !o.trim().is_empty()).map(String::as_str);
            q.key = q.body.and(item_key("hook"));
            q
        }
        Some(RowDetail::Compacted(c)) => {
            let (icon, title) = match c.phase.as_str() {
                "running" => (Lucide::Shrink, "Compacting context\u{2026}".to_owned()),
                "failed" => (Lucide::TriangleAlert, "Compaction did not finish".to_owned()),
                _ => (Lucide::Shrink, if c.title.is_empty() { "Context compacted".to_owned() } else { c.title.clone() }),
            };
            let mut q = Quiet::new(icon, title);
            q.tone = if c.phase == "failed" { Tone::Danger } else { Tone::Quiet };
            q.body = Some(&c.body).filter(|b| !b.trim().is_empty()).map(String::as_str);
            q.key = q.body.and(item_key("compacted"));
            q
        }
        Some(RowDetail::VendorExit(e)) => {
            let mut q = Quiet::new(Lucide::CircleAlert, e.title.clone());
            q.tone = Tone::Warning;
            q.body = Some(&e.tail).filter(|b| !b.trim().is_empty()).map(String::as_str);
            q.key = q.body.and(item_key("exit"));
            if e.locked {
                q.trailing.push(("locked".to_owned(), Tone::Quiet));
            }
            q
        }
        Some(RowDetail::CodeChange(c)) => return Some(code_change(c, ctx, cx)),
        Some(RowDetail::TurnDiff(d)) => {
            let mut q = Quiet::new(Lucide::FileDiff, d.label.clone());
            if d.partial {
                q.trailing.push(("partial".to_owned(), Tone::Warning));
            }
            if d.overlapped {
                q.trailing.push(("overlapped".to_owned(), Tone::Quiet));
            }
            return Some(turn_diff(q, &d.files, d.partial, row, ctx, cx));
        }
        _ => {
            let mut q = Quiet::new(Lucide::Wrench, spec.label.clone());
            q.detail = spec.object.clone();
            if !spec.result.is_empty() {
                q.trailing.push((spec.result.clone(), if spec.result_danger { Tone::Danger } else { Tone::Quiet }));
            }
            if q.title.is_empty() && q.detail.is_empty() {
                return None;
            }
            q
        }
    };
    Some(draw(quiet, ctx, cx))
}

fn code_change(c: &fugue_store::TranscriptCodeChangeRow, ctx: &Ctx, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let mut q = Quiet::new(Lucide::GitPullRequest, c.text.clone());
    let link = c.link.clone();
    let openable = crate::links::is_public_https(&link);
    if openable {
        q.trailing.push(("Open".to_owned(), Tone::Quiet));
    }
    let row = draw(q, ctx, cx);
    if !openable {
        return row;
    }
    let id = SharedString::from(format!("code-change:{link}"));
    div()
        .id(ElementId::from(id))
        .cursor_pointer()
        .hover(|s| s.bg(t.fill_soft))
        .on_click(move |_, _, cx| crate::links::open_public(&link, cx))
        .child(row)
        .into_any_element()
}

fn turn_diff(
    q: Quiet,
    files: &[fugue_store::TranscriptFileSummary],
    partial: bool,
    row: &TranscriptRowRecord,
    ctx: &Ctx,
    cx: &App,
) -> AnyElement {
    let t = Tokens::of(cx);
    let key = format!("turn-diff:{}", row.item_id);
    let open = ctx.state.is_open(&key, false);
    let mut q = q;
    q.key = (!files.is_empty()).then(|| key.clone());
    let head = draw(q, ctx, cx);
    let list = (open && !files.is_empty()).then(|| {
        let rows = files.iter().map(|f| {
            h_flex()
                .min_h(px(LINE_H))
                .gap_2()
                .items_center()
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(TEXT_SM))
                        .text_color(t.fg_muted)
                        .child(f.header.clone()),
                )
                .child(div().text_size(px(TEXT_SM)).text_color(t.status_success).child(format!("+{}", f.added)))
                .child(div().text_size(px(TEXT_SM)).text_color(t.status_danger).child(format!("\u{2212}{}", f.removed)))
        });
        let note = partial.then(|| {
            div()
                .text_size(px(TEXT_CAPTION))
                .text_color(t.fg_subtle)
                .child("The list is shorter than the count: the snapshot left files out.")
        });
        v_flex().ml_6().pl_2().border_l_1().border_color(t.border_subtle).children(rows).children(note)
    });
    v_flex().w_full().child(head).children(list).into_any_element()
}
