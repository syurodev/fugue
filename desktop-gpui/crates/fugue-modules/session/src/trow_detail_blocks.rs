//! Text, terminal (with safe ANSI span colouring), entries, and fetched URL blocks for tool details (FUG-553).

use gpui::prelude::*;
use std::ops::Range;

use gpui::{div, AnyElement, App, Div, FontWeight, HighlightStyle, SharedString};
use gpui_component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit_assets::IconName as Lucide;

use fugue_docview::{confirmation, HEADER_H};
use fugue_store::{DetailLabels, EntriesBody, FetchedBody, TerminalBody, TerminalSpan};
use ui_kit::{
    h_scroll, header_copy_button, plain_text, pressable, scroll_y, toggle_icon_button, PlainText, Tokens, H_SCROLL_BAR_H, LINE_CAPTION,
    RADIUS_MD, RADIUS_SM, SCROLL_MAX_TEXT, TEXT_CAPTION, TEXT_SM,
};

use crate::trow::Ctx;
use crate::trow_colours::{self, Spans};
use ui_kit::px;

/// Shared small card header with label, optional wrap toggle, and optional copy button: as high as a code block's
/// header, with the same icon buttons (FUG-716). Both say their name in a tooltip and to a screen reader.
pub fn block_header(
    item_id: &str,
    label: &str,
    copy_text: Option<&str>,
    labels: &DetailLabels,
    show_wrap: bool,
    ctx: &Ctx,
    cx: &App,
) -> AnyElement {
    let t = Tokens::of(cx);
    let group = SharedString::from(format!("card-header:{item_id}"));
    let title = div()
        .min_w_0()
        .flex_1()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(TEXT_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(t.fg_muted)
        .child(SharedString::from(label.to_owned()));
    let mut header = h_flex()
        .group(group.clone())
        .h(px(HEADER_H))
        .pl_3()
        .pr_1()
        .gap_1()
        .items_center()
        .border_b_1()
        .border_color(t.border_subtle)
        .child(title);

    let copy_key = SharedString::from(format!("detail-copy:{item_id}"));
    let copy = copy_text.filter(|_| !labels.copy.is_empty()).map(|text| {
        let copied = ctx.is_copied(&copy_key);
        let name = if copied && !labels.copied.is_empty() { labels.copied.as_str() } else { labels.copy.as_str() };
        (text, copied, SharedString::from(name.to_owned()))
    });
    // Ahead of the buttons, so that neither moves when it comes.
    header = header.children(copy.as_ref().filter(|(_, copied, _)| *copied).map(|(_, _, name)| confirmation(&copy_key, name.clone(), cx)));

    if show_wrap && !labels.wrap.is_empty() {
        let wrapped = ctx.state.detail_cache().is_wrapped(item_id);
        let id = SharedString::from(format!("wrap:{item_id}"));
        let toggle = ctx.toggle_detail_wrap(item_id);
        let name = SharedString::from(labels.wrap.clone());
        header = header.child(toggle_icon_button(id, Lucide::TextWrap, name, wrapped, cx, move |_, _, cx| toggle(cx)));
    }

    if let Some((text, copied, name)) = copy {
        let put = ctx.copy_text(&copy_key, text.to_owned());
        header = header.child(header_copy_button(copy_key, copied, name, group, cx, move |_, _, cx| put(cx)));
    }

    header.into_any_element()
}

/// The card of a tool's output. Nothing is clipped here: the focus ring of the header's buttons reaches past its edge.
pub(crate) fn tool_card(t: &Tokens) -> Div {
    v_flex().w_full().min_w_0().rounded(px(RADIUS_MD)).border_1().border_color(t.border_subtle).bg(t.surface_base)
}

/// Plain monospace block with header, copy, optional wrap, and bounded height.
pub fn text_block(item_id: &str, label: &str, text: &str, labels: &DetailLabels, ctx: &Ctx, cx: &App) -> AnyElement {
    shown_block(item_id, label, text, shown_text(item_id, text), labels, ctx, cx)
}

fn shown_text(item_id: &str, text: &str) -> PlainText {
    plain_text(SharedString::from(format!("text:{item_id}")), SharedString::from(text.to_owned()))
}

/// The output of a tool that answers in text. That of a read is the file, unless the read failed: it gets the file's
/// colours.
pub(crate) fn read_text(item_id: &str, verb: &str, path: &str, reason: &str, text: &str, cx: &App) -> PlainText {
    let read = verb == "read" && reason.is_empty();
    let spans = if read { trow_colours::file(item_id, path, text, cx) } else { Spans::new() };
    shown_text(item_id, text).highlights(spans)
}

/// `text_block` around a `text` the caller has made ready to be shown.
pub(crate) fn shown_block(
    item_id: &str,
    label: &str,
    text: &str,
    shown: PlainText,
    labels: &DetailLabels,
    ctx: &Ctx,
    cx: &App,
) -> AnyElement {
    let t = Tokens::of(cx);
    let mono = cx.theme().mono_font_family.clone();
    let wrapped = ctx.state.detail_cache().is_wrapped(item_id);
    let copy = (!text.is_empty()).then_some(text);
    let header = block_header(item_id, label, copy, labels, true, ctx, cx);
    let inner = div()
        .px_3()
        .py_2()
        .font_family(mono)
        .text_size(px(TEXT_SM))
        .line_height(px(LINE_CAPTION))
        .text_color(t.fg)
        .when(!wrapped, |el| el.whitespace_nowrap())
        .child(shown);
    let body = if wrapped {
        scroll_y(SharedString::from(format!("text-y:{item_id}")), px(SCROLL_MAX_TEXT)).child(inner).into_any_element()
    } else {
        let scrolled = scroll_y(SharedString::from(format!("text-y:{item_id}")), px(SCROLL_MAX_TEXT))
            .child(div().min_w_full().pb(px(H_SCROLL_BAR_H)).child(inner));
        h_scroll(SharedString::from(format!("text-x:{item_id}")), scrolled).into_any_element()
    };
    tool_card(t).child(header).child(body).into_any_element()
}

/// Terminal command + output styled with validated ANSI foreground spans.
pub fn terminal(item_id: &str, title: &str, body: &TerminalBody, labels: &DetailLabels, ctx: &Ctx, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let mono = cx.theme().mono_font_family.clone();
    let wrapped = ctx.state.detail_cache().is_wrapped(item_id);
    let copy = (!body.output.is_empty()).then_some(body.output.as_str());
    let header = block_header(item_id, title, copy, labels, true, ctx, cx);

    let mut content =
        v_flex().w_full().min_w_0().px_3().py_2().gap_2().font_family(mono).text_size(px(TEXT_SM)).line_height(px(LINE_CAPTION));
    if !body.command.is_empty() {
        content = content.child(
            div().font_weight(FontWeight::MEDIUM).text_color(t.fg).when(!wrapped, |el| el.whitespace_nowrap()).child(command_text(
                item_id,
                &body.command_prefix,
                &body.command,
                cx,
            )),
        );
    }
    if !body.output.is_empty() {
        let spans = safe_highlights(&body.output, &body.spans, cx);
        let styled = plain_text(SharedString::from(format!("output:{item_id}")), body.output.clone()).highlights(spans);
        content = content.child(div().text_color(t.fg).when(!wrapped, |el| el.whitespace_nowrap()).child(styled));
    }

    let scrolled = if wrapped {
        scroll_y(SharedString::from(format!("term-y:{item_id}")), px(SCROLL_MAX_TEXT)).child(content).into_any_element()
    } else {
        let y = scroll_y(SharedString::from(format!("term-y:{item_id}")), px(SCROLL_MAX_TEXT))
            .child(div().min_w_full().pb(px(H_SCROLL_BAR_H)).child(content));
        h_scroll(SharedString::from(format!("term-x:{item_id}")), y).into_any_element()
    };

    tool_card(t).child(header).child(scrolled).into_any_element()
}

/// A command after its prompt, in its colours.
fn command_text(item_id: &str, prompt: &str, command: &str, cx: &App) -> PlainText {
    let spans = trow_colours::command(item_id, command, prompt.len(), cx);
    plain_text(SharedString::from(format!("command:{item_id}")), format!("{prompt}{command}")).highlights(spans)
}

/// Converts host `TerminalSpan` byte ranges into highlights with strict bounds and UTF-8 boundary checks.
fn safe_highlights(output: &str, spans: &[TerminalSpan], cx: &App) -> Vec<(Range<usize>, HighlightStyle)> {
    let t = Tokens::of(cx);
    let len = output.len();
    let mut valid: Vec<(usize, usize, &TerminalSpan)> = spans
        .iter()
        .filter_map(|s| {
            let start = s.start as usize;
            let end = s.end as usize;
            (start < end && end <= len && output.is_char_boundary(start) && output.is_char_boundary(end)).then_some((start, end, s))
        })
        .collect();
    valid.sort_by_key(|(start, _, _)| *start);

    let mut highlights = Vec::with_capacity(valid.len());
    let mut cursor = 0usize;
    for (start, end, span) in valid {
        if start < cursor {
            continue; // skip overlapping span safely
        }
        let color = if span.dim && span.fg == 0 { t.fg_muted } else { t.ansi_fg(span.fg) };
        let font_weight = span.bold.then_some(FontWeight::BOLD);
        highlights.push((start..end, HighlightStyle { color: Some(color), font_weight, ..Default::default() }));
        cursor = end;
    }
    highlights
}

/// Up to 200 `path:line` entries, one per line of a text that can be selected, plus an optional truncation note.
pub fn entries(item_id: &str, body: &EntriesBody, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let (mut text, mut lines) = (String::new(), Vec::new());
    for entry in body.entries.iter().take(200) {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&entry.path);
        if entry.line > 0 {
            let start = text.len();
            text.push_str(&format!(":{}", entry.line));
            lines.push((start..text.len(), HighlightStyle { color: Some(t.fg_muted), ..Default::default() }));
        }
    }
    let list = div()
        .min_w_full()
        .px_2()
        .py_1()
        .whitespace_nowrap()
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(px(TEXT_SM))
        .line_height(px(LINE_CAPTION))
        .text_color(t.fg)
        .child(plain_text(SharedString::from(format!("entries:{item_id}")), text).highlights(lines));
    let scrolled = h_scroll(
        SharedString::from(format!("entries-x:{item_id}")),
        scroll_y(SharedString::from(format!("entries-y:{item_id}")), px(SCROLL_MAX_TEXT))
            .child(div().min_w_full().pb(px(H_SCROLL_BAR_H)).child(list)),
    );
    let mut out =
        v_flex().w_full().min_w_0().gap_1().child(div().w_full().min_w_0().rounded(px(RADIUS_SM)).bg(t.fill_soft).child(scrolled));
    if !body.note.is_empty() {
        out = out.child(div().text_size(px(TEXT_CAPTION)).text_color(t.fg_subtle).child(SharedString::from(body.note.clone())));
    }
    out.into_any_element()
}

/// Fetched URL (data only, clickable solely when `is_public_https` passes at draw and click) + output block.
pub fn fetched(item_id: &str, body: &FetchedBody, labels: &DetailLabels, ctx: &Ctx, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let mono = cx.theme().mono_font_family.clone();
    let mut out = v_flex().w_full().min_w_0().gap_2();
    if !body.url.is_empty() {
        let url_text = div().font_family(mono).text_size(px(TEXT_SM)).text_color(t.fg).child(SharedString::from(body.url.clone()));
        if fugue_docview::is_public_https(&body.url) {
            let link = body.url.clone();
            let id = SharedString::from(format!("fetched-url:{item_id}"));
            out = out.child(pressable(div().id(id).child(url_text.text_color(t.status_info)), ctx.open_public(link), cx));
        } else {
            out = out.child(url_text);
        }
    }
    if !body.output.is_empty() {
        out = out.child(text_block(item_id, "", &body.output, labels, ctx, cx));
    }
    out.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn the_card_clips_nothing(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
            let mut card = tool_card(Tokens::of(cx));
            assert_eq!(card.style().overflow.y, None);
        });
    }

    #[gpui::test]
    fn a_command_and_a_read_file_are_shown_in_their_colours(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
            let first = |shown: PlainText| shown.highlighted().first().map(|(range, _)| range.clone());
            // After the prompt, not over it.
            assert_eq!(first(command_text("c", "$ ", "echo \"a\"", cx)), Some(2..6));
            assert_eq!(first(read_text("r", "read", "a.rs", "", "let a;", cx)), Some(0..3));
            assert_eq!(first(read_text("run", "run", "a.rs", "", "let a;", cx)), None);
            assert_eq!(first(read_text("failed", "read", "a.rs", "no such file", "let a;", cx)), None);
        });
    }

    #[test]
    fn valid_and_invalid_utf8_span_checks_never_panic() {
        // UTF-8 multi-byte string: "hé" is 3 bytes (h=0..1, é=1..3).
        let text = "hé";
        let ok = |s: u32, e: u32| {
            let start = s as usize;
            let end = e as usize;
            start < end && end <= text.len() && text.is_char_boundary(start) && text.is_char_boundary(end)
        };
        assert!(ok(0, 1));
        assert!(ok(1, 3));
        assert!(!ok(1, 2)); // splits UTF-8 codepoint
        assert!(!ok(0, 99)); // out of bounds
        assert!(!ok(2, 1)); // inverted
    }
}
