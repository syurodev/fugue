//! The context window's panel (FUG-581): how full it is, what fills it, and where the vendor compacts by itself. The
//! model and category names are the vendor's: plain text, held left to right.

use gpui::prelude::*;
use gpui::{div, Context, Div};
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{ltr, ContextUsage};
use ui_kit::{gauge, icon_button, px, ButtonKind, ControlSize, Level, Tokens, CONTROL_H, TEXT_BODY, TEXT_CAPTION, TEXT_SM};

use crate::composer::Composer;
use crate::composer_menus::PANEL_PAD;
use crate::composer_panels::Kind;

const GAP: f32 = 6.0;
const LINE_H: f32 = 18.0;
const CATEGORY_H: f32 = 24.0;
const LIST_MAX_H: f32 = 200.0;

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

impl Composer {
    /// The panel's natural height, and its content.
    pub(crate) fn context_panel(&mut self, cx: &mut Context<Self>) -> (f32, Div) {
        let t = Tokens::of(cx).clone();
        let store = self.store.read(cx);
        let reading = store.controls().usage();
        let (usage, error, loading): (Option<ContextUsage>, _, _) = (reading.value.cloned(), reading.error, reading.loading);
        let model = usage.as_ref().map(|u| u.model.clone()).unwrap_or_default();
        let refresh = icon_button("composer-context-refresh", ButtonKind::Ghost, Lucide::RefreshCw, "Refresh", ControlSize::Compact, cx, {
            let (store, panel) = (self.store.clone(), cx.entity().downgrade());
            move |_, _, cx| {
                // A panel on its way out no longer acts.
                if panel.upgrade().is_some_and(|p| p.read(cx).panel_open(Kind::Context)) {
                    store.update(cx, |store, cx| store.refresh_context_usage(cx));
                }
            }
        })
        .loading(loading)
        .disabled(loading);
        let header = h_flex()
            .w_full()
            .flex_shrink_0()
            .gap_2()
            .items_center()
            .child(div().flex_shrink_0().text_size(px(TEXT_BODY)).text_color(t.fg).child("Context window"))
            .child(div().flex_1().min_w_0().truncate().text_size(px(TEXT_CAPTION)).text_color(t.fg_muted).child(ltr(&model).to_string()))
            .child(refresh);
        let line = |text: String, color| div().flex_shrink_0().min_h(px(LINE_H)).text_size(px(TEXT_SM)).text_color(color).child(text);
        let mut natural = 2.0 * PANEL_PAD + CONTROL_H + 2.0;
        let mut body = v_flex().size_full().p(px(PANEL_PAD)).gap(px(GAP)).child(header);
        if let Some(error) = error {
            natural += 2.0 * LINE_H + GAP;
            body = body.child(line(ltr(&error).to_string(), t.level(Level::Danger)));
        }
        match usage {
            None => {
                natural += LINE_H + GAP;
                if loading {
                    body = body.child(line("Reading…".into(), t.fg_muted));
                }
            }
            Some(u) => {
                let share = if u.window > 0 { u.auto_compact_at as f64 / u.window as f64 } else { 0.0 };
                let color = match u.percent {
                    85.. => t.level(Level::Danger),
                    70.. => t.level(Level::Warning),
                    _ => t.status_info,
                };
                let spoken = format!("Context window {}% used", u.percent);
                let count = if u.window > 0 {
                    format!("{} / {} tokens · {}%", tokens(u.used), tokens(u.window), u.percent)
                } else {
                    format!("{} tokens", tokens(u.used))
                };
                natural += 8.0 + LINE_H + 2.0 * GAP;
                body = body
                    .child(div().flex_shrink_0().child(gauge(
                        "composer-context-gauge",
                        f64::from(u.percent) / 100.0,
                        share,
                        color,
                        spoken,
                        cx,
                    )))
                    .child(line(count, t.fg));
                if !u.categories.is_empty() {
                    let list_h = (u.categories.len() as f32 * CATEGORY_H).min(LIST_MAX_H);
                    natural += list_h + GAP;
                    let rows = u.categories.iter().map(|c| {
                        h_flex()
                            .w_full()
                            .h(px(CATEGORY_H))
                            .flex_shrink_0()
                            .gap_2()
                            .items_center()
                            .text_size(px(TEXT_SM))
                            .child(div().min_w_0().truncate().text_color(t.fg).child(ltr(&c.name).to_string()))
                            .when(c.deferred, |el| el.child(div().flex_shrink_0().text_color(t.fg_subtle).child("deferred")))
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
                if u.auto_compact_at > 0 {
                    natural += LINE_H + GAP;
                    body = body.child(line(format!("Auto-compact at {} tokens", tokens(u.auto_compact_at)), t.fg_muted));
                }
            }
        }
        (natural, body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_counts_are_short() {
        assert_eq!([0, 999, 1_000, 84_200, 200_000, 1_500_000].map(tokens), ["0", "999", "1k", "84.2k", "200k", "1.5M"]);
    }
}
