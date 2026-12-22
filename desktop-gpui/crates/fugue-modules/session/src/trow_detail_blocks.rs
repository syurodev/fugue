//! Text, terminal (with safe ANSI span colouring), entries, and fetched URL blocks for tool details (FUG-553).

use gpui::prelude::*;
use gpui::{div, AnyElement, App, FontWeight, SharedString, StyledText, TextRun};
use gpui_component::{h_flex, v_flex, ActiveTheme as _};

use fugue_store::{DetailLabels, EntriesBody, FetchedBody, TerminalBody, TerminalSpan};
use ui_kit::{
    h_scroll, pressable, scroll_y, tabular_figures, Tokens, H_SCROLL_BAR_H, LINE_CAPTION, RADIUS_MD, RADIUS_SM, SCROLL_MAX_TEXT,
    TEXT_CAPTION, TEXT_SM,
};

use crate::trow::Ctx;
use ui_kit::px;

/// Shared small card header with label, optional wrap toggle, and optional copy button.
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
    let mut header = h_flex().h(px(28.0)).px_3().gap_2().items_center().border_b_1().border_color(t.border_subtle).child(
        div()
            .min_w_0()
            .flex_1()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(px(TEXT_CAPTION))
            .font_weight(FontWeight::MEDIUM)
            .text_color(t.fg_muted)
            .child(SharedString::from(label.to_owned())),
    );

    if show_wrap && !labels.wrap.is_empty() {
        let wrapped = ctx.state.detail_cache().is_wrapped(item_id);
        let btn = div()
            .id(SharedString::from(format!("wrap:{item_id}")))
            .px_2()
            .py_0p5()
            .text_size(px(TEXT_CAPTION))
            .text_color(if wrapped { t.status_info } else { t.fg_muted })
            .child(SharedString::from(labels.wrap.clone()));
        header = header.child(pressable(btn, ctx.toggle_detail_wrap(item_id), cx));
    }

    if let Some(text) = copy_text {
        let copy_key = format!("detail-copy:{item_id}");
        let copied = ctx.is_copied(&copy_key);
        let caption = if copied && !labels.copied.is_empty() { labels.copied.as_str() } else { labels.copy.as_str() };
        if !caption.is_empty() {
            let btn = div()
                .id(SharedString::from(copy_key.clone()))
                .px_2()
                .py_0p5()
                .text_size(px(TEXT_CAPTION))
                .text_color(if copied { t.status_success } else { t.fg_muted })
                .child(SharedString::from(caption.to_owned()));
            header = header.child(pressable(btn, ctx.copy_text(&copy_key, text.to_owned()), cx));
        }
    }

    header.into_any_element()
}

/// Plain monospace block with header, copy, optional wrap, and bounded height.
pub fn text_block(item_id: &str, label: &str, text: &str, labels: &DetailLabels, ctx: &Ctx, cx: &App) -> AnyElement {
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
        .child(SharedString::from(text.to_owned()));
    let body = if wrapped {
        scroll_y(SharedString::from(format!("text-y:{item_id}")), px(SCROLL_MAX_TEXT)).child(inner).into_any_element()
    } else {
        let scrolled = scroll_y(SharedString::from(format!("text-y:{item_id}")), px(SCROLL_MAX_TEXT))
            .child(div().min_w_full().pb(px(H_SCROLL_BAR_H)).child(inner));
        h_scroll(SharedString::from(format!("text-x:{item_id}")), scrolled).into_any_element()
    };
    v_flex()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .rounded(px(RADIUS_MD))
        .border_1()
        .border_color(t.border_subtle)
        .bg(t.surface_base)
        .child(header)
        .child(body)
        .into_any_element()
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
        let cmd = format!("{}{}", body.command_prefix, body.command);
        content = content.child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.fg)
                .when(!wrapped, |el| el.whitespace_nowrap())
                .child(SharedString::from(cmd)),
        );
    }
    if !body.output.is_empty() {
        let runs = safe_runs(&body.output, &body.spans, cx);
        let styled = StyledText::new(SharedString::from(body.output.clone())).with_runs(runs);
        content = content.child(div().text_color(t.fg).when(!wrapped, |el| el.whitespace_nowrap()).child(styled));
    }

    let scrolled = if wrapped {
        scroll_y(SharedString::from(format!("term-y:{item_id}")), px(SCROLL_MAX_TEXT)).child(content).into_any_element()
    } else {
        let y = scroll_y(SharedString::from(format!("term-y:{item_id}")), px(SCROLL_MAX_TEXT))
            .child(div().min_w_full().pb(px(H_SCROLL_BAR_H)).child(content));
        h_scroll(SharedString::from(format!("term-x:{item_id}")), y).into_any_element()
    };

    v_flex()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .rounded(px(RADIUS_MD))
        .border_1()
        .border_color(t.border_subtle)
        .bg(t.surface_base)
        .child(header)
        .child(scrolled)
        .into_any_element()
}

/// Converts host `TerminalSpan` byte ranges into GPUI `TextRun`s with strict bounds and UTF-8 boundary checks.
fn safe_runs(output: &str, spans: &[TerminalSpan], cx: &App) -> Vec<TextRun> {
    let t = Tokens::of(cx);
    let len = output.len();
    let base_font = cx.theme().mono_font_family.clone();
    let mut valid: Vec<(usize, usize, &TerminalSpan)> = spans
        .iter()
        .filter_map(|s| {
            let start = s.start as usize;
            let end = s.end as usize;
            (start < end && end <= len && output.is_char_boundary(start) && output.is_char_boundary(end)).then_some((start, end, s))
        })
        .collect();
    valid.sort_by_key(|(start, _, _)| *start);

    let mut runs = Vec::with_capacity(valid.len() * 2 + 1);
    let mut cursor = 0usize;
    let base_run = |run_len: usize| TextRun {
        len: run_len,
        font: gpui::font(base_font.clone()),
        color: t.fg,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    for (start, end, span) in valid {
        if start < cursor {
            continue; // skip overlapping span safely
        }
        if start > cursor {
            runs.push(base_run(start - cursor));
        }
        let color = if span.dim && span.fg == 0 { t.fg_muted } else { t.ansi_fg(span.fg) };
        let mut font = gpui::font(base_font.clone());
        if span.bold {
            font.weight = FontWeight::BOLD;
        }
        runs.push(TextRun { len: end - start, font, color, background_color: None, underline: None, strikethrough: None });
        cursor = end;
    }
    if cursor < len {
        runs.push(base_run(len - cursor));
    }
    runs
}

/// Up to 200 `path:line` entries plus optional truncation note.
pub fn entries(body: &EntriesBody, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let mono = cx.theme().mono_font_family.clone();
    let items = body.entries.iter().take(200).map(|entry| {
        let mut row =
            h_flex().gap_1().px_2().py_0p5().rounded(px(RADIUS_SM)).bg(t.fill_soft).font_family(mono.clone()).text_size(px(TEXT_SM));
        row = row.child(div().text_color(t.fg).child(SharedString::from(entry.path.clone())));
        if entry.line > 0 {
            row = row.child(
                div().text_color(t.fg_subtle).font_features(tabular_figures()).child(SharedString::from(format!(":{}", entry.line))),
            );
        }
        row
    });
    let mut out = v_flex().w_full().min_w_0().gap_1().child(h_flex().flex_wrap().gap_1().children(items));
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
        if crate::links::is_public_https(&body.url) {
            let link = body.url.clone();
            let id = SharedString::from(format!("fetched-url:{item_id}"));
            out = out.child(pressable(
                div().id(id).child(url_text.text_color(t.status_info)),
                move |cx| crate::links::open_public(&link, cx),
                cx,
            ));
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
