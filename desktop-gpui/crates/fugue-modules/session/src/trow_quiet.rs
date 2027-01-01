//! The quiet rows of the projection (FUG-409): reasoning, a hook run, a compaction, a vendor exit, a published code
//! change, a turn's file diff and any other item the host reads as a single line. Each draws the host's own words;
//! vendor text (a compaction's summary, a stderr tail, a hook's output) is plain text, never Markdown.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, ElementId, SharedString};
use gpui_component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{RowDetail, RowsState, TranscriptRowRecord, TranscriptRowSpec};
use ui_kit::{
    chevron_slot, icon_slot, in_sight, pill, plain_text, pressable, running_dot, unfold, working_text, Tokens, LINE_CAPTION, LINE_QUIET,
    RADIUS_SM, TEXT_CAPTION, TEXT_SM,
};

use crate::trow::Ctx;
use crate::trow_elapsed::ElapsedLabel;
use ui_kit::px;

/// How a quiet row reads: neutral, or in the danger or warning tone of a failure or a wait.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    Quiet,
    Danger,
    Warning,
}

/// A small label at the end of a line, with the label a screen reader says in its place when there is one.
struct Trail {
    text: String,
    tone: Tone,
    spoken: Option<String>,
}

/// An icon, a title, an optional muted second part and optional trailing labels; `head` and `body` (vendor text) show
/// under the line when the row is open. `key` is `Some` when there is something to open.
struct Quiet<'a> {
    icon: Lucide,
    title: String,
    detail: String,
    trailing: Vec<Trail>,
    tone: Tone,
    running: bool,
    /// The sweep that crosses this row's title now (FUG-706).
    sweep: Option<u64>,
    /// A running compaction's elapsed time, after its title.
    elapsed: Option<ElapsedLabel>,
    head: Option<&'a str>,
    body: Option<&'a str>,
    key: Option<String>,
    /// What `key` opens to when the user has not chosen (the host's `open_by_default`).
    open_default: bool,
    /// Drawn under the line instead of `head` and `body`: a thought's text, built only while it is open.
    under: Option<AnyElement>,
    /// The running turn's thinking tokens, beside the title of the thought being written (FUG-559).
    tokens: Option<String>,
    /// Optional read-only row chips rendered before trailing pills (FUG-557).
    chips: Option<AnyElement>,
}

impl<'a> Quiet<'a> {
    fn new(icon: Lucide, title: impl Into<String>) -> Self {
        Self {
            icon,
            title: title.into(),
            detail: String::new(),
            trailing: Vec::new(),
            tone: Tone::Quiet,
            running: false,
            sweep: None,
            elapsed: None,
            head: None,
            body: None,
            key: None,
            open_default: false,
            under: None,
            tokens: None,
            chips: None,
        }
    }

    fn trail(&mut self, text: impl Into<String>, tone: Tone) {
        self.trailing.push(Trail { text: text.into(), tone, spoken: None });
    }
}

/// The first of the host's wordings that is not empty; empty when it sent none.
fn first_text<'a>(options: impl IntoIterator<Item = &'a str>) -> String {
    options.into_iter().find(|s| !s.is_empty()).unwrap_or_default().to_owned()
}

fn text_of(s: &str) -> Option<&str> {
    Some(s).filter(|text| !text.trim().is_empty())
}

fn draw(mut q: Quiet, ctx: &Ctx, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let open = q.key.as_ref().is_some_and(|k| ctx.state.is_open(k, q.open_default));
    // An openable line carries its chevron in the icon slot, as a group header does; a running one adds the dot after
    // the title. A line that cannot open keeps its own icon (or the dot while it runs).
    let press = q.key.as_ref().and_then(|k| ctx.state.pressed(k));
    let lead = match q.key {
        Some(_) => chevron_slot(open, press),
        None => icon_slot(q.icon, q.running, cx),
    };
    let mut line = h_flex().min_h(px(LINE_QUIET)).px_1().gap_2().items_center().child(lead);
    line = line.child(
        div().flex_shrink_0().text_size(px(TEXT_SM)).font_weight(gpui::FontWeight::MEDIUM).text_color(t.fg_muted).child(working_text(
            "quiet-sweep",
            q.title,
            q.sweep,
        )),
    );
    if q.key.is_some() && q.running {
        line = line.child(running_dot(cx));
    }
    line = line.children(q.elapsed);
    line = line.children(q.tokens.as_deref().map(|text| crate::trow_live::tokens(text, cx)));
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
    line = line.children(q.chips.take());
    for (n, trail) in q.trailing.into_iter().enumerate() {
        let (bg, fg) = match trail.tone {
            Tone::Quiet => (t.tone_neutral.bg, t.tone_neutral.fg),
            Tone::Danger => (t.tone_danger.bg, t.tone_danger.fg),
            Tone::Warning => (t.tone_warning.bg, t.tone_warning.fg),
        };
        let label = trail.spoken.map(SharedString::from);
        line = line.child(div().id(("trail", n)).when_some(label, |el, label| el.aria_label(label)).child(pill(trail.text, bg, fg, cx)));
    }
    let line = match &q.key {
        Some(key) => {
            let id = ElementId::from(SharedString::from(format!("quiet:{key}")));
            pressable(line.id(id), ctx.toggler(key, q.open_default), cx).into_any_element()
        }
        None => line.into_any_element(),
    };
    let built = in_sight(open, press);
    let held = |text: &&str| built && !text.trim().is_empty();
    // Only a line that opens has `head` or `body`, and its key tells its texts from those of other lines.
    let selectable = |part: &str, text: &str| {
        let id = SharedString::from(format!("{part}:{}", q.key.as_deref().unwrap_or_default()));
        plain_text(id, SharedString::from(text.to_owned()))
    };
    let head = q.head.filter(held).map(|text| div().text_size(px(TEXT_SM)).text_color(t.fg_subtle).child(selectable("head", text)));
    let body = q.body.filter(held).map(|text| {
        div()
            .font_family(cx.theme().mono_font_family.clone())
            .text_size(px(TEXT_SM))
            .line_height(px(LINE_CAPTION))
            .text_color(t.fg_muted)
            .child(selectable("body", text))
    });
    let detail = (head.is_some() || body.is_some())
        .then(|| v_flex().mt_1().ml_6().px_3().py_2().gap_1().rounded(px(RADIUS_SM)).bg(t.fill_soft).children(head).children(body));
    let tint = match q.tone {
        Tone::Quiet => None,
        Tone::Danger => Some(t.tone_danger.bg),
        Tone::Warning => Some(t.tone_warning.bg),
    };
    let under = q.under.take();
    // What a line that cannot open draws under itself is there for good.
    let shown = q.key.is_none() || open;
    let part = |name: &str| SharedString::from(format!("unfold-{name}:{}", q.key.as_deref().unwrap_or_default()));
    v_flex()
        .w_full()
        .rounded(px(RADIUS_SM))
        .when_some(tint, |el, bg| el.bg(bg).px_1())
        .child(line)
        .children(detail.map(|detail| unfold(part("detail"), shown, detail, press)))
        .children(under.map(|under| unfold(part("under"), shown, under, press)))
        .into_any_element()
}

/// Whether the detail of the tool row `item_id` is built: it is open, or a press has just closed it.
fn detail_built(item_id: &str, ctx: &Ctx) -> bool {
    in_sight(ctx.state.tool_is_open(item_id), ctx.state.pressed(&fugue_store::tool_toggle_key(item_id)))
}

fn spec_of<'a>(row: &TranscriptRowRecord, ctx: &'a Ctx) -> Option<&'a TranscriptRowSpec> {
    ctx.state.item(&row.item_id).map(|item| &*item.spec).filter(|spec| !spec.hidden)
}

pub fn reasoning(row: &TranscriptRowRecord, ctx: &Ctx, cx: &App) -> Option<AnyElement> {
    let spec = spec_of(row, ctx)?;
    let thought = match &spec.detail {
        Some(RowDetail::Reasoning(r)) => Some(r),
        _ => None,
    };
    let label = match thought {
        Some(r) if !r.label.is_empty() => r.label.clone(),
        _ => spec.label.clone(),
    };
    let mut q = Quiet::new(Lucide::Brain, label);
    q.running = spec.running;
    q.sweep = ctx.shimmer.row(&row.key);
    q.chips = crate::trow_plan::chips(&spec.chips, &row.item_id, cx);
    if q.title.is_empty() {
        return None;
    }
    // The last row of the transcript carries the live thinking tokens while it is a thought and a turn runs.
    if ctx.ix + 1 == ctx.state.rows().len() {
        // The host's count is of the lead's turn: a run's thought has none.
        q.tokens = ctx.model.thinking_tokens().filter(|_| ctx.run.is_none());
    }
    // A redacted thought has no body and no chevron; the text of one that opens is drawn under the line while open.
    if let Some(r) = thought.filter(|r| r.opens && !r.redacted) {
        q.key = Some(RowsState::thought_toggle_key(&row.item_id));
        q.open_default = r.open_by_default;
        let pressed = q.key.as_ref().and_then(|key| ctx.state.pressed(key));
        let built = in_sight(ctx.state.thought_is_open(&row.item_id), pressed);
        q.under = built.then(|| crate::trow_thought::body(row, ctx, cx)).flatten();
    } else if !thought.is_some_and(|r| r.redacted) {
        q.under = crate::trow_thought::locked(row, ctx, cx);
    }
    Some(draw(q, ctx, cx))
}

pub fn other(row: &TranscriptRowRecord, ctx: &Ctx, cx: &App) -> Option<AnyElement> {
    let spec = spec_of(row, ctx)?;
    let item_key = |kind: &str| Some(format!("{kind}:{}", row.item_id));
    let mut quiet = match &spec.detail {
        Some(RowDetail::Hook(h)) => {
            let mut q = Quiet::new(Lucide::Webhook, first_text([h.title.as_str(), h.name.as_str()]));
            q.detail = h.event.clone();
            q.tone = if h.outcome == "failed" { Tone::Danger } else { Tone::Quiet };
            if !h.mark.is_empty() {
                q.trailing.push(Trail { text: h.mark.clone(), tone: q.tone, spoken: text_of(&h.mark_label).map(str::to_owned) });
            }
            q.head = text_of(&h.detail);
            q.body = text_of(&h.output);
            q.key = q.head.or(q.body).or(spec.opens.then_some("1")).and(item_key("tool"));
            if spec.opens && detail_built(&row.item_id, ctx) {
                q.body = None;
                q.under = Some(crate::trow_detail::render(&row.item_id, ctx, cx));
            }
            q
        }
        Some(RowDetail::Compacted(c)) => {
            // The host's label is the words; the phase only picks the icon and the tone.
            let icon = if c.phase == "failed" { Lucide::TriangleAlert } else { Lucide::Shrink };
            let mut q = Quiet::new(icon, first_text([c.label.as_str(), c.title.as_str(), spec.label.as_str()]));
            q.running = c.phase == "running";
            q.sweep = ctx.shimmer.row(&row.key);
            if q.running {
                q.elapsed = ElapsedLabel::new(&row.item_id, c.started_unix_millis, c.updated_unix_millis);
            }
            q.tone = if c.phase == "failed" { Tone::Danger } else { Tone::Quiet };
            q.body = text_of(&c.body);
            q.key = q.body.or(spec.opens.then_some("1")).and(item_key("tool"));
            if spec.opens && detail_built(&row.item_id, ctx) {
                q.body = None;
                q.under = Some(crate::trow_detail::render(&row.item_id, ctx, cx));
            }
            q
        }
        Some(RowDetail::VendorExit(e)) => {
            let mut q = Quiet::new(Lucide::CircleAlert, e.title.clone());
            q.tone = Tone::Warning;
            q.body = text_of(&e.tail);
            q.key = q.body.or(spec.opens.then_some("1")).and(item_key("tool"));
            if e.locked && !e.locked_label.is_empty() {
                q.trail(e.locked_label.clone(), Tone::Quiet);
            }
            if spec.opens && detail_built(&row.item_id, ctx) {
                q.body = None;
                q.under = Some(crate::trow_detail::render(&row.item_id, ctx, cx));
            }
            q
        }
        Some(RowDetail::Report(r)) => return Some(crate::trow_report::line(r, row, ctx, cx)),
        Some(RowDetail::Plan(p)) => return Some(crate::trow_plan::card(p, &row.item_id, cx)),
        Some(RowDetail::Notice(n)) => return Some(crate::trow_notice::banner(n, &row.item_id, ctx, cx)),
        Some(RowDetail::CodeChange(c)) => return Some(crate::trow_pull::line(&row.item_id, c, ctx, cx)),
        Some(RowDetail::TurnDiff(d)) => {
            let mut q = Quiet::new(Lucide::FileDiff, d.label.clone());
            if d.partial && !d.partial_label.is_empty() {
                q.trail(d.partial_label.clone(), Tone::Warning);
            }
            if d.overlapped && !d.overlapped_label.is_empty() {
                q.trail(d.overlapped_label.clone(), Tone::Quiet);
            }
            return Some(turn_diff(q, &d.files, d.partial.then_some(d.files_note.as_str()), row, ctx, cx));
        }
        _ => {
            let mut q = Quiet::new(Lucide::Wrench, spec.label.clone());
            q.detail = spec.object.clone();
            q.running = spec.running;
            q.chips = crate::trow_plan::chips(&spec.chips, &row.item_id, cx);
            if !spec.result.is_empty() {
                q.trail(spec.result.clone(), if spec.result_danger { Tone::Danger } else { Tone::Quiet });
            }
            if q.title.is_empty() && q.detail.is_empty() {
                return None;
            }
            if let Some(controls) = crate::trow_tasks::row_controls(spec, &row.item_id, ctx, cx) {
                return Some(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .child(div().flex_1().min_w_0().child(draw(q, ctx, cx)))
                        .child(controls)
                        .into_any_element(),
                );
            }
            q
        }
    };
    // A failed row is open before anyone presses it, its chevron too.
    quiet.open_default = ctx.state.item(&row.item_id).is_some_and(fugue_store::tool_default_open);
    Some(draw(quiet, ctx, cx))
}

fn turn_diff(
    q: Quiet,
    files: &[fugue_store::TranscriptFileSummary],
    note: Option<&str>,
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
    let press = ctx.state.pressed(&key);
    let list = (in_sight(open, press) && !files.is_empty()).then(|| {
        let rows = files.iter().map(|f| {
            h_flex()
                .min_h(px(LINE_QUIET))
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
        let note = note
            .filter(|text| !text.is_empty())
            .map(|text| div().text_size(px(TEXT_CAPTION)).text_color(t.fg_subtle).child(SharedString::from(text.to_owned())));
        v_flex().ml_6().pl_2().border_l_1().border_color(t.border_subtle).children(rows).children(note)
    });
    let list = list.map(|list| unfold(SharedString::from(format!("unfold:{key}")), open, list, press));
    v_flex().w_full().child(head).children(list).into_any_element()
}

#[cfg(test)]
#[path = "trow_quiet_tests.rs"]
mod tests;
