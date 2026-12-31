//! The header over an open run: Back, where the run stands, Stop (FUG-720). Stop never gives way: in a narrow slot
//! the badge is cut and then only its icon, and after that the back button drops its word.

use fugue_store::SubagentRun;
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Div, FontWeight, SharedString, WeakEntity, Window};
use gpui_component::h_flex;
use gpui_component::live_region::LiveRegion;
use gpui_component::tooltip::Tooltip;
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{
    icon_button, labeled_icon_button, lucide, pill_of, px, scale, small_text_width, watch_width, ButtonKind, ControlSize, Tokens, Tone,
    COLUMN, GUTTER, ICON_SM,
};

use super::SubagentsSlotView;

const GAP: f32 = 8.0;
/// The badge that is its icon alone.
const ICON_BADGE_W: f32 = 26.0;
/// Cut shorter than this, the badge's words say nothing and it is its icon.
const WORDS_LEAST: f32 = 64.0;

/// Which colour the badge has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tint {
    Waiting,
    Done,
    Failed,
    Neutral,
}

impl Tint {
    fn tone(self, t: &Tokens) -> Tone {
        match self {
            Self::Waiting => t.tone_warning,
            Self::Done => t.tone_success,
            Self::Failed => t.tone_danger,
            Self::Neutral => t.tone_neutral,
        }
    }
}

/// Where the run stands: its words, their colour, and what is said of it on hover and to a screen reader.
#[derive(Debug, PartialEq, Eq)]
struct Badge {
    words: String,
    tint: Tint,
    said: String,
}

/// A step that waits for the user is said here too: its row may be folded in a group, or out of view.
fn badge_of(run: &SubagentRun) -> Option<Badge> {
    if let Some(now) = run.now.as_ref().filter(|now| run.is_active() && now.warning) {
        let (words, tip) = (now.label.clone(), &now.tooltip);
        // The host's tooltip starts with the step's words as a rule.
        let said = match tip {
            tip if tip.is_empty() => words.clone(),
            tip if tip.starts_with(&words) => tip.clone(),
            tip => format!("{words}. {tip}"),
        };
        return Some(Badge { words, tint: Tint::Waiting, said });
    }
    if run.phase_label.is_empty() {
        return None;
    }
    let tint = match run.phase.as_str() {
        "finished" => Tint::Done,
        "failed" => Tint::Failed,
        _ => Tint::Neutral,
    };
    Some(Badge { words: run.phase_label.clone(), tint, said: String::new() })
}

/// What of the badge the header has room for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    Words,
    Icon,
    Nothing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fit {
    badge: Shown,
    back_word: bool,
}

/// `room` is the header's width (0 before it is laid out), `back` and `stop` the buttons' widths with their words,
/// `badge` the badge's colour and width with its words.
fn fit(room: f32, back: f32, stop: Option<f32>, badge: Option<(Tint, f32)>) -> Fit {
    if room <= 0.0 {
        return Fit { badge: Shown::Words, back_word: true };
    }
    let stop = stop.map_or(0.0, |w| w + GAP);
    // Only the warning has to stay: a phase is also said by the list and the rows.
    let least = match badge {
        Some((Tint::Waiting, width)) => width.min(ICON_BADGE_W),
        _ => 0.0,
    };
    let back_word = back + GAP + least + stop <= room;
    let back = if back_word { back } else { ControlSize::Compact.height() };
    let left = room - back - GAP - stop;
    let badge = match badge {
        Some((_, width)) if left >= width.min(WORDS_LEAST) => Shown::Words,
        Some((Tint::Waiting, _)) => Shown::Icon,
        _ => Shown::Nothing,
    };
    Fit { badge, back_word }
}

/// A button with an icon and `label`, as it is drawn.
fn button_w(label: &str, window: &Window, cx: &App) -> f32 {
    // The Kit's gap between the icon and the label, and a little for a face wider than measured.
    2.0 * ControlSize::Compact.padding_x() + ICON_SM + 8.0 + small_text_width(label, FontWeight::MEDIUM, window, cx) + 4.0
}

fn badge_face(run_id: &str, badge: Badge, shown: Shown, cx: &App) -> Option<AnyElement> {
    let tone = badge.tint.tone(Tokens::of(cx));
    let tag = match shown {
        Shown::Nothing => return None,
        Shown::Words => {
            let words = div().min_w_0().truncate().debug_selector(|| "subagent-badge-words".into());
            pill_of(words.child(SharedString::from(badge.words)), tone.bg, tone.fg, cx).min_w_0()
        }
        Shown::Icon => {
            let icon = lucide(Lucide::TriangleAlert, 12.0, cx).text_color(tone.fg);
            pill_of(div().debug_selector(|| "subagent-badge-icon".into()).child(icon), tone.bg, tone.fg, cx).flex_shrink_0()
        }
    };
    if badge.tint != Tint::Waiting {
        return Some(div().min_w_0().flex().debug_selector(|| "subagent-phase".into()).child(tag).into_any_element());
    }
    let (said, tip) = (SharedString::from(badge.said.clone()), SharedString::from(badge.said));
    // Its one node for a screen reader: named for the step and what it waits on, and announced when the wait starts.
    let live = LiveRegion::new(SharedString::from(format!("subagent-waiting-live:{run_id}")), said).absolute().size_0().overflow_hidden();
    let face = div().id("subagent-waiting").debug_selector(|| "subagent-waiting".into()).relative().min_w_0().flex().child(tag).child(live);
    Some(face.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx)).into_any_element())
}

impl SubagentsSlotView {
    pub(super) fn header(&self, run: &SubagentRun, view: WeakEntity<Self>, window: &Window, cx: &App) -> Div {
        let t = Tokens::of(cx);
        let state = self.store.read(cx).state();
        let wording = state.wording();
        let stop_label = (state.can_stop_selected() && !wording.stop_label.is_empty()).then(|| wording.stop_label.clone());
        let badge = badge_of(run);
        let measured = badge.as_ref().map(|b| (b.tint, 14.0 + small_text_width(&b.words, FontWeight::MEDIUM, window, cx) * 11.0 / 12.0));
        let stop_w = stop_label.as_deref().map(|label| button_w(label, window, cx));
        let fit = fit(self.header_w, button_w(&wording.back_label, window, cx), stop_w, measured);

        let back_store = self.store.clone();
        let back = move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| back_store.update(cx, |s, cx| s.back_to_list(cx));
        let (id, label) = ("subagent-back-button", wording.back_label.clone());
        let back = if fit.back_word {
            labeled_icon_button(id, label, ButtonKind::Ghost, Lucide::ArrowLeft, ControlSize::Compact, cx).on_click(back)
        } else {
            icon_button(id, ButtonKind::Ghost, Lucide::ArrowLeft, label, ControlSize::Compact, cx, back)
        };
        let stop = stop_label.map(|label| {
            let store = self.store.clone();
            let button =
                labeled_icon_button("subagent-stop-button", label, ButtonKind::Secondary, Lucide::Square, ControlSize::Compact, cx)
                    .on_click(move |_, _, cx| store.update(cx, |s, cx| s.stop_selected(cx)));
            div().flex_shrink_0().debug_selector(|| "subagent-stop".into()).child(button)
        });

        let width = watch_width(move |width, cx| {
            let width = width.as_f32() / scale();
            view.update(cx, |this, cx| {
                let changed = (this.header_w - width).abs() > 0.5;
                if changed {
                    this.header_w = width;
                    cx.notify();
                }
                changed
            })
            .unwrap_or(false)
        });
        // Should the back button be wider than measured, it is cut and Stop stays. The padding keeps its focus ring.
        let back = div()
            .min_w_0()
            .overflow_hidden()
            .m(px(-3.0))
            .p(px(3.0))
            .child(div().flex().debug_selector(|| "subagent-back".into()).child(back));
        let middle = h_flex()
            .flex_1()
            .min_w_0()
            .justify_end()
            .overflow_hidden()
            .children(badge.and_then(|badge| badge_face(&run.id, badge, fit.badge, cx)));
        let row = h_flex()
            .relative()
            .w_full()
            .max_w(px(COLUMN))
            .pb_2()
            .gap(px(GAP))
            .items_center()
            .border_b_1()
            .border_color(t.border_subtle)
            // The slot's title names the subagent: it is not said again here.
            .child(back)
            .child(middle)
            .children(stop)
            .child(width);
        div().flex_shrink_0().w_full().px(px(GUTTER)).pt_3().flex().justify_center().child(row)
    }
}

#[cfg(test)]
#[path = "subagents_run_header_tests.rs"]
mod tests;
