//! The context window's panel (FUG-581, FUG-607): the share used, the tokens of the window, a bar cut by category, its
//! legend and where the vendor compacts by itself. The model and category names are the vendor's: plain text, held left
//! to right. The legend lists the parts in the bar's order with their numbers, so colour is not all that tells them
//! apart.

use gpui::prelude::*;
use gpui::{div, Context, Div, Hsla, Window};
use gpui_component::{h_flex, v_flex, Disableable as _};

use fugue_store::{ltr, ContextCategory, ContextUsage};
use ui_kit::{
    button, px, split_bar, text_action, ButtonKind, ControlSize, Level, Tokens, PANEL_GAP, PANEL_INSET, PANEL_PAD, PANEL_TAB_H, TEXT_BODY,
    TEXT_DISPLAY, TEXT_SM,
};

use crate::composer::Composer;
use crate::composer_panels::Kind;

const HEAD_H: f32 = 30.0;
const BAR_H: f32 = 26.0;
const CATEGORY_H: f32 = 24.0;
const FOOT_H: f32 = 24.0;
const NOTE_H: f32 = 36.0;
/// Compact and the reason it cannot be pressed, with the space above them: two lines of the reason fit.
const ACTION_H: f32 = 44.0;
const EDGE_Y: f32 = 8.0;
const LIST_MAX_H: f32 = 240.0;
const DOT: f32 = 8.0;

/// 84200 as "84.2k".
pub(crate) fn tokens(n: u64) -> String {
    let short = |value: f64, unit: &str| {
        let text = format!("{value:.1}");
        format!("{}{unit}", text.strip_suffix(".0").unwrap_or(&text))
    };
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => short(n as f64 / 1e3, "k"),
        _ => short(n as f64 / 1e6, "M"),
    }
}

/// A category that is a part of what is used: not one the vendor loads only when needed, nor the room it names as free
/// or keeps for compacting.
fn used(c: &ContextCategory) -> bool {
    let name = c.name.to_ascii_lowercase();
    !c.deferred && c.tokens > 0 && name != "free space" && name != "autocompact buffer"
}

/// The legend's order, the largest used part first and then what is no part of the bar, and each used part's share of
/// the window. The shares never add up to more than the whole.
fn parts(categories: &[ContextCategory], window: u64) -> (Vec<usize>, Vec<f32>) {
    let mut order: Vec<usize> = (0..categories.len()).collect();
    order.sort_by_key(|&ix| {
        let c = &categories[ix];
        (!used(c), std::cmp::Reverse(c.tokens))
    });
    let sum: u64 = categories.iter().filter(|c| used(c)).fold(0, |sum, c| sum.saturating_add(c.tokens));
    let whole = window.max(sum).max(1) as f64;
    let shares = order.iter().map(|&ix| &categories[ix]).filter(|c| used(c)).map(|c| (c.tokens as f64 / whole) as f32).collect();
    (order, shares)
}

fn dot(color: Option<Hsla>, ring: Hsla) -> Div {
    let dot = div().w(px(DOT)).h(px(DOT)).flex_shrink_0().rounded_full();
    match color {
        Some(color) => dot.bg(color),
        // Not a part of the bar: a hollow mark.
        None => dot.border_1().border_color(ring),
    }
}

impl Composer {
    fn refresh_context(&mut self, cx: &mut Context<Self>) {
        // A panel on its way out no longer acts.
        if self.panel_open(Kind::Context) {
            self.store.update(cx, |store, cx| store.refresh_context_usage(cx));
        }
    }

    /// Compact: the host's `/compact`, once. The panel closes and the transcript's rows show how it goes.
    fn compact_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel_open(Kind::Context) && self.store.update(cx, |store, cx| store.compact(cx)) {
            self.close_panels(window, cx);
        }
    }

    /// Compact and, when it cannot be pressed, the words for why; `None` when the host offers none.
    fn compact_row(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let blocked: Option<String> = self.store.read(cx).state().compaction()?.map(str::to_owned);
        let muted = Tokens::of(cx).fg_muted;
        let press = button("composer-context-compact", "Compact", ButtonKind::Bordered, ControlSize::Compact)
            .flex_shrink_0()
            .accessibility_label(match &blocked {
                Some(why) => format!("Compact the conversation. {why}"),
                None => "Compact the conversation".to_owned(),
            })
            .disabled(blocked.is_some())
            .on_click(cx.listener(|this, _, window, cx| this.compact_now(window, cx)));
        let why = div().flex_1().min_w_0().text_size(px(TEXT_SM)).text_color(muted).children(blocked);
        Some(h_flex().w_full().h(px(ACTION_H)).flex_shrink_0().items_end().gap(px(PANEL_GAP)).child(why).child(press))
    }

    /// The panel's natural height, and its content.
    pub(crate) fn context_panel(&mut self, cx: &mut Context<Self>) -> (f32, Div) {
        let t = Tokens::of(cx).clone();
        let compact = self.compact_row(cx);
        let action_h = if compact.is_some() { ACTION_H } else { 0.0 };
        let store = self.store.read(cx);
        let reading = store.controls().usage();
        let (usage, error, loading): (Option<ContextUsage>, _, _) = (reading.value.cloned(), reading.error, reading.loading);
        let line = |text: String| div().flex_shrink_0().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(text);
        let mut natural = 2.0 * (PANEL_PAD + EDGE_Y);
        let mut body = v_flex().size_full().px(px(PANEL_PAD + PANEL_INSET)).py(px(PANEL_PAD + EDGE_Y));
        if let Some(error) = error {
            natural += NOTE_H + PANEL_TAB_H;
            let retry = text_action("composer-context-retry", "Retry", cx).on_click(cx.listener(|this, _, _, cx| this.refresh_context(cx)));
            let words = line(ltr(&error).to_string()).max_h(px(NOTE_H)).overflow_hidden().text_color(t.level(Level::Danger));
            body = body.child(words).child(h_flex().flex_shrink_0().justify_end().child(retry));
        }
        let Some(u) = usage else {
            natural += FOOT_H;
            if loading {
                body = body.child(line("Reading…".into()));
            }
            return (natural + action_h, body.children(compact));
        };
        let color = match u.percent {
            85.. => t.level(Level::Danger),
            70.. => t.level(Level::Warning),
            _ => t.fg,
        };
        let count = if u.window > 0 { format!("{} / {}", tokens(u.used), tokens(u.window)) } else { format!("{} tokens", tokens(u.used)) };
        let head = h_flex()
            .w_full()
            .h(px(HEAD_H))
            .flex_shrink_0()
            .items_end()
            .gap(px(PANEL_GAP))
            .child(div().flex_1().text_size(px(TEXT_DISPLAY)).line_height(px(HEAD_H)).text_color(color).child(format!("{}%", u.percent)))
            .child(div().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(count));
        let (order, shares) = parts(&u.categories, u.window);
        let fills: Vec<(f32, Hsla)> = shares.iter().enumerate().map(|(ix, share)| (*share, t.category(ix))).collect();
        // A window with no categories still shows its share.
        let fills = if fills.is_empty() { vec![(f32::from(u.percent) / 100.0, t.category(0))] } else { fills };
        let marker = if u.window > 0 { (u.auto_compact_at as f64 / u.window as f64) as f32 } else { 0.0 };
        let spoken = format!("Context window {}% used", u.percent);
        let bar = div().h(px(BAR_H)).flex_shrink_0().flex().items_center().child(split_bar(&fills, marker, spoken, cx));
        natural += HEAD_H + BAR_H;
        body = body.child(head).child(bar);
        if !u.categories.is_empty() {
            let list_h = (u.categories.len() as f32 * CATEGORY_H).min(LIST_MAX_H);
            natural += list_h;
            let rows = order.iter().enumerate().map(|(at, &ix)| {
                let c = &u.categories[ix];
                h_flex()
                    .w_full()
                    .h(px(CATEGORY_H))
                    .flex_shrink_0()
                    .gap(px(8.0))
                    .items_center()
                    .text_size(px(TEXT_BODY))
                    .child(dot((at < shares.len()).then(|| t.category(at)), t.fg_muted))
                    .child(div().min_w_0().truncate().text_color(t.fg).child(ltr(&c.name).to_string()))
                    .when(c.deferred && !c.name.contains("deferred"), |el| {
                        el.child(div().flex_shrink_0().text_size(px(TEXT_SM)).text_color(t.fg_muted).child("deferred"))
                    })
                    .child(div().flex_1())
                    .child(div().flex_shrink_0().text_color(t.fg_muted).child(tokens(c.tokens)))
            });
            body = body.child(
                v_flex()
                    .id("composer-context-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.panels.pop(Kind::Context).scroll)
                    .children(rows),
            );
        }
        let automatic = (u.auto_compact_at > 0).then(|| format!("Auto-compact at {}", tokens(u.auto_compact_at)));
        natural += FOOT_H + action_h;
        let foot = h_flex()
            .w_full()
            .h(px(FOOT_H))
            .flex_shrink_0()
            .items_end()
            .gap(px(PANEL_GAP))
            .text_size(px(TEXT_SM))
            .text_color(t.fg_muted)
            .children(automatic.map(|words| div().flex_shrink_0().child(words)))
            .child(div().flex_1().min_w_0().truncate().text_right().child(ltr(&u.model).to_string()));
        (natural, body.child(foot).children(compact))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn category(name: &str, tokens: u64, deferred: bool) -> ContextCategory {
        ContextCategory { name: name.into(), tokens, deferred }
    }

    #[test]
    fn token_counts_are_short() {
        assert_eq!([0, 999, 1_000, 84_200, 200_000, 1_500_000].map(tokens), ["0", "999", "1k", "84.2k", "200k", "1.5M"]);
    }

    #[test]
    fn the_bar_holds_the_used_parts_largest_first_and_never_overflows() {
        let list = [
            category("System prompt", 10, false),
            category("Messages", 40, false),
            category("Tools (deferred)", 90, true),
            category("Free space", 50, false),
            category("Autocompact buffer", 20, false),
        ];
        let (order, shares) = parts(&list, 100);
        assert_eq!(order, [1, 0, 2, 3, 4]);
        assert_eq!(shares, [0.4, 0.1]);
        // A vendor's parts that pass its window are scaled to it.
        let (_, shares) = parts(&[category("a", 150, false), category("b", 50, false)], 100);
        assert!((shares.iter().sum::<f32>() - 1.0).abs() < 1e-6);
        assert_eq!(parts(&[], 0), (Vec::new(), Vec::new()));
    }
}
