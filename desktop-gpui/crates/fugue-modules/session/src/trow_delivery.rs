//! What a message says of its delivery (FUG-684): "Waiting", "Not delivered", "Maybe not delivered" and "Cut off" stand
//! in the action line under it, each as an icon and the host's words, and "Send now" beside "Waiting" where the host
//! offers it. Every other chip of the host stays a pill.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, ElementId, SharedString};
use gpui_component::h_flex;
use gpui_component::tooltip::Tooltip;
use gpui_component::Disableable;
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{TranscriptRowChip, WAITING};
use ui_kit::{lucide, px, quiet_chip, Tokens, ICON_SM, LINE_CAPTION, RADIUS_SM, TEXT_CAPTION};

use crate::trow::Ctx;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Waiting,
    Undelivered,
    CutOff,
}

fn state_of(kind: &str) -> Option<State> {
    match kind {
        WAITING => Some(State::Waiting),
        "not_delivered" => Some(State::Undelivered),
        "cut_off" => Some(State::CutOff),
        _ => None,
    }
}

fn is_state(chip: &TranscriptRowChip) -> bool {
    !chip.label.is_empty() && state_of(&chip.kind).is_some()
}

/// The chips that stay pills.
pub(crate) fn pills(chips: &[TranscriptRowChip]) -> Vec<TranscriptRowChip> {
    chips.iter().filter(|chip| !is_state(chip)).cloned().collect()
}

/// Whether the message waits to be taken.
pub(crate) fn waits(chips: &[TranscriptRowChip]) -> bool {
    chips.iter().any(|chip| is_state(chip) && state_of(&chip.kind) == Some(State::Waiting))
}

fn mark(chip: &TranscriptRowChip, state: State, id: String, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    // Told by the icon and the words, never by the colour alone.
    let (icon, color) = match state {
        State::Waiting => (Lucide::Clock, t.fg_muted),
        State::Undelivered => (Lucide::TriangleAlert, t.status_warning),
        State::CutOff => (Lucide::Scissors, t.fg_muted),
    };
    let tip = (!chip.tooltip.is_empty()).then(|| SharedString::from(chip.tooltip.clone()));
    let spoken = tip.as_ref().map_or_else(|| chip.label.clone(), |tip| format!("{}. {tip}", chip.label));
    let ring = t.row_cursor();
    h_flex()
        .id(ElementId::from(SharedString::from(id)))
        .flex_shrink_0()
        .gap_1()
        .items_center()
        .px_1()
        .rounded(px(RADIUS_SM))
        .border_1()
        .border_color(ring.opacity(0.0))
        .focus_visible(move |s| s.border_color(ring))
        .tab_index(0)
        .aria_label(SharedString::from(spoken))
        .when_some(tip, |el, tip| el.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx)))
        .text_size(px(TEXT_CAPTION))
        .line_height(px(LINE_CAPTION))
        .text_color(color)
        .child(lucide(icon, ICON_SM, cx).text_color(color))
        .child(SharedString::from(chip.label.clone()))
        .into_any_element()
}

/// "Send now" under the waiting message `item_id`, while the host offers it: a quiet button of the kit, which takes
/// Tab, Enter and Space and is 28 px high in the 30 px line.
fn send_now(item_id: &str, ctx: &Ctx, cx: &App) -> Option<AnyElement> {
    let words = ctx.state.send_now();
    if words.label.is_empty() || ctx.state.locked() {
        return None;
    }
    let t = Tokens::of(cx);
    let pending = ctx.state.sending_now(item_id);
    let label = SharedString::from(words.label.clone());
    // A screen reader hears that the press is under way, not only that the button is off.
    let spoken = if pending { SharedString::from(format!("{label} (sending)")) } else { label.clone() };
    let tooltip = SharedString::from(words.tooltip.clone());
    let press = ctx.send_now(item_id);
    let id = ElementId::from(SharedString::from(format!("send-now:{item_id}")));
    Some(
        quiet_chip(id, spoken, false, cx)
            .flex_shrink_0()
            .disabled(pending)
            .when(!tooltip.is_empty(), |el| el.tooltip(tooltip))
            .on_click(move |_, _, cx| press(cx))
            .child(
                div()
                    .text_size(px(TEXT_CAPTION))
                    .line_height(px(LINE_CAPTION))
                    .text_color(if pending { t.fg_subtle } else { t.tone_info.fg })
                    .child(label),
            )
            .into_any_element(),
    )
}

/// The states of the message of `item_id`, in the order the host sent them, for its action line.
pub(crate) fn marks(chips: &[TranscriptRowChip], item_id: &str, ctx: &Ctx, cx: &App) -> Vec<AnyElement> {
    let mut out = Vec::new();
    for (ix, chip) in chips.iter().enumerate().filter(|(_, chip)| is_state(chip)) {
        let Some(state) = state_of(&chip.kind) else { continue };
        out.push(mark(chip, state, format!("state:{item_id}:{ix}"), cx));
        if state == State::Waiting {
            out.extend(send_now(item_id, ctx, cx));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chip(kind: &str, label: &str) -> TranscriptRowChip {
        TranscriptRowChip { kind: kind.into(), label: label.into(), tooltip: String::new() }
    }

    #[test]
    fn the_delivery_states_leave_the_pills_and_the_rest_stay() {
        let chips =
            [chip("waiting", "Waiting"), chip("quota_heavy", "Heavy"), chip("not_delivered", "Not delivered"), chip("cut_off", "Cut off")];
        assert_eq!(pills(&chips), vec![chip("quota_heavy", "Heavy")]);
        assert!(waits(&chips) && !waits(&chips[1..]));
        // A kind this app does not know stays a pill, and a state without words is none.
        let odd = [chip("held", "Held"), chip("waiting", "")];
        assert_eq!(pills(&odd), odd.to_vec());
        assert!(!waits(&odd));
    }
}
