//! The effort of the model panel (FUG-607): a slider with one stop per level the host offers, the level's name and a
//! line about it. The arrows move it while it has the keyboard; a drag picks when it is let go.

use gpui::prelude::*;
use gpui::{div, Context, Div, Window};
use gpui_component::{h_flex, v_flex};

use fugue_store::ComposerTarget;
use ui_kit::{px, step_slider, wrapped_lines, SliderEvent, Steps, Tokens, PANEL_INSET, STEP_SLIDER_H, TEXT_BODY, TEXT_SM};

use crate::composer::Composer;
use crate::composer_agent::Effort;
use crate::composer_panels::{Kind, AGENT_W};

/// The line of the label and the level's name, and the space around the section.
const LABEL_H: f32 = 20.0;
const TOP: f32 = 10.0;
const BOTTOM: f32 = 4.0;
const WHY_LINE: f32 = 16.0;
const WHY_W: f32 = AGENT_W - 2.0 * (ui_kit::PANEL_PAD + PANEL_INSET);

/// Where a drag holds the thumb, and the levels it was made over.
pub(crate) type Preview = (usize, Vec<String>);

/// The level a drag holds, while it still means something: a slider turned off or given other levels never reports the
/// drag's end.
fn held<'a>(preview: Option<&Preview>, off: bool, levels: impl Iterator<Item = &'a str>) -> Option<usize> {
    preview.filter(|(_, over)| !off && over.iter().map(String::as_str).eq(levels)).map(|(at, _)| *at)
}

/// The level a slider value stands for.
fn stop(value: f32, levels: usize) -> usize {
    (value.round().max(0.0) as usize).min(levels.saturating_sub(1))
}

fn explain(level: &str) -> &'static str {
    match level {
        "" => "Vendor picks the effort for each turn.",
        "low" | "minimal" => "Fastest answers, least thinking.",
        "medium" => "Balanced speed and care.",
        "high" => "More thorough, takes longer.",
        _ => "The most thinking, and the longest wait.",
    }
}

impl Effort {
    /// The sentence under the slider: the host's when nothing may change, else what the level does.
    fn why(&self, level: &str) -> String {
        if self.off.is_some() {
            self.note.clone()
        } else if self.note.is_empty() {
            explain(level).to_owned()
        } else {
            format!("{} {}.", explain(level), self.note)
        }
    }
}

impl Composer {
    /// The section's height and itself.
    pub(crate) fn effort_section(&mut self, effort: &Effort, window: &mut Window, cx: &mut Context<Self>) -> (f32, Div) {
        let t = Tokens::of(cx).clone();
        let count = effort.levels.len();
        let selected = effort.levels.iter().position(|l| l.id == effort.selected).unwrap_or(0);
        let off = effort.off.is_some() || effort.busy || count < 2;
        // While it is dragged it stands where the pointer put it.
        let preview = held(self.panels.effort_preview.as_ref(), off, effort.levels.iter().map(|l| l.id.as_str()));
        if preview.is_none() {
            self.panels.effort_preview = None;
        }
        let shown = preview.unwrap_or(selected).min(count.saturating_sub(1));
        let slider = self.panels.effort.clone();
        let max = (count.saturating_sub(1).max(1)) as f32;
        if slider.read(cx).max_value() != max {
            slider.update(cx, |state, cx| state.set_max(max, window, cx));
        }
        if self.panels.effort_preview.is_none() && slider.read(cx).value().end() != shown as f32 {
            slider.update(cx, |state, cx| state.set_value(shown as f32, window, cx));
        }
        let at = self.panels.effort_thumb.value(shown as f32, window, cx);
        let (name, why) = effort.levels.get(shown).map_or_else(Default::default, |l| (l.label.clone(), effort.why(&l.id)));
        let spoken = format!("Effort: {name}");
        let steps = Steps { stops: count, at, disabled: off, label: spoken.into() };
        let slider = step_slider(&self.panels.effort, &self.panels.effort_focus, steps, window, cx);
        // Measured before it is drawn, so the panel opens at its final height.
        let lines = if why.is_empty() { 0 } else { wrapped_lines(&why, TEXT_SM, WHY_W, window, cx) };
        let height = TOP + LABEL_H + STEP_SLIDER_H + lines as f32 * WHY_LINE + BOTTOM;
        let label = h_flex()
            .w_full()
            .h(px(LABEL_H))
            .items_center()
            .text_size(px(TEXT_BODY))
            .child(div().flex_1().text_color(t.fg_muted).child("Effort"))
            .child(div().min_w_0().truncate().text_color(t.fg).child(name));
        let section = v_flex()
            .flex_shrink_0()
            .w_full()
            .h(px(height))
            .pt(px(TOP))
            .px(px(PANEL_INSET))
            .child(label)
            .child(slider)
            .when(lines > 0, |el| el.child(div().line_height(px(WHY_LINE)).text_size(px(TEXT_SM)).text_color(t.fg_muted).child(why)));
        (height, section)
    }

    pub(crate) fn on_effort(&mut self, event: &SliderEvent, cx: &mut Context<Self>) {
        match event {
            SliderEvent::Change(value) => {
                let view = self.agent_view(cx);
                let levels = view.agent.effort.iter().flat_map(|e| &e.levels).map(|l| l.id.clone()).collect::<Vec<_>>();
                self.panels.effort_preview = Some((stop(value.end(), levels.len()), levels));
                cx.notify();
            }
            SliderEvent::Release(value) => {
                self.panels.effort_preview = None;
                self.pick_effort(value.end(), cx);
            }
        }
    }

    fn pick_effort(&mut self, value: f32, cx: &mut Context<Self>) {
        cx.notify();
        if !self.panel_open(Kind::Agent) {
            return;
        }
        let view = self.agent_view(cx);
        let Some(effort) = &view.agent.effort else { return };
        let Some(level) = effort.levels.get(stop(value, effort.levels.len())) else { return };
        if effort.off.is_some() || effort.busy || level.id == effort.selected {
            return;
        }
        let id = level.id.clone();
        let draft = matches!(self.store.read(cx).state().target(), ComposerTarget::Draft(_));
        self.store.update(cx, |s, cx| if draft { s.pick_effort(&id, cx) } else { s.set_effort(&id, cx) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slider_position_is_the_nearest_level_within_the_ends() {
        assert_eq!([-0.4, 0.0, 1.49, 1.5, 3.0, 9.0].map(|v| stop(v, 4)), [0, 0, 1, 2, 3, 3]);
        assert_eq!(stop(1.0, 0), 0);
    }

    #[test]
    fn a_drag_is_dropped_when_the_slider_turns_off_or_its_levels_change() {
        let preview = (2, vec!["low".to_owned(), "medium".to_owned(), "high".to_owned()]);
        let same = ["low", "medium", "high"];
        assert_eq!(held(Some(&preview), false, same.into_iter()), Some(2));
        assert_eq!(held(Some(&preview), true, same.into_iter()), None);
        assert_eq!(held(Some(&preview), false, ["low", "high"].into_iter()), None);
        assert_eq!(held(None, false, same.into_iter()), None);
    }
}
