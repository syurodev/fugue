//! The one row of the composer's box (FUG-606): "+", the field, then what Enter does, with a second Stop beside it
//! while the turn runs and there is text, and the expand button above once the text is long.

use gpui::prelude::*;
use gpui::{canvas, div, AnyElement, Context, Div, SharedString, Window};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{composer_buttons, ComposerAction, ComposerState, PrimaryButton};
use ui_kit::{composer_button, composer_primary, px, wrapped_lines, Tween, COMPOSER_BUTTON, TEXT_BODY};

use crate::composer::Composer;
use crate::composer_panels::Kind;

/// The inset the Kit's textarea gives its text on each side at the composer's size.
const TEXT_INSET: f32 = 10.0;
/// The lines from which the expand button is offered.
const EXPAND_FROM: usize = 3;
/// The space between the two buttons at the right.
const BUTTON_GAP: f32 = 2.0;

/// The motion of the row's own parts.
pub(crate) struct RowMotion {
    stop: Tween,
    faces: [Tween; 4],
}

impl Default for RowMotion {
    fn default() -> Self {
        Self { stop: Tween::new(220), faces: [0, 1, 2, 3].map(|_| Tween::new(140)) }
    }
}

const FACES: [(PrimaryButton, Lucide); 4] = [
    (PrimaryButton::Send, Lucide::ArrowUp),
    (PrimaryButton::Stop, Lucide::Square),
    (PrimaryButton::Steer, Lucide::CornerDownRight),
    (PrimaryButton::Queue, Lucide::Clock),
];

/// The expand button: from three lines of text, or while the field is expanded so that it can be shrunk.
fn expand_shown(lines: usize, expanded: bool) -> bool {
    expanded || lines >= EXPAND_FROM
}

impl Composer {
    fn plus_button(&self, cx: &mut Context<Self>) -> Div {
        let open = self.panel_open(Kind::Add) || self.panel_open(Kind::Library);
        let enabled = self.add_enabled(cx).contains(&true);
        let button = composer_button("composer-add", Lucide::Plus, "Attach, history and commands", enabled, open, cx)
            .when(!open, |el| el.tooltip("Attach, history and commands"))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(Kind::Add, window, cx)));
        self.anchored_chip(Kind::Add, button, cx).flex_shrink_0()
    }

    fn expand_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let expanded = self.keys.expanded;
        let (icon, label) = if expanded { (Lucide::Minimize2, "Shrink the input") } else { (Lucide::Maximize2, "Expand the input") };
        let keys = if cfg!(target_os = "macos") { "⌘⇧E" } else { "Ctrl+Shift+E" };
        composer_button("composer-expand", icon, label, true, false, cx)
            .tooltip(format!("{label} ({keys})"))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_expand(cx)))
    }

    /// The lines the text takes in the field as it was last drawn.
    fn text_lines(&self, text: &str, window: &Window, cx: &mut Context<Self>) -> usize {
        let width = self.keys.field_w.get() / px(1.0) - 2.0 * TEXT_INSET;
        if width <= 0.0 {
            return 0;
        }
        wrapped_lines(text, TEXT_BODY, width, window, cx)
    }

    /// Why the button does nothing, or what it does.
    fn primary_tip(st: &ComposerState, primary: PrimaryButton, can_send: bool, has_content: bool) -> SharedString {
        if primary == PrimaryButton::Stop {
            return "Stop the running turn".into();
        }
        if can_send {
            return match st.action() {
                Some(ComposerAction::Steer) => "Steer the response (Enter)",
                Some(ComposerAction::Queue) => "Queue until the turn ends (Enter)",
                Some(ComposerAction::Start) => "Start session (Enter)",
                _ => "Send (Enter)",
            }
            .into();
        }
        if st.busy() {
            "Waiting for the host".into()
        } else if let Some(why) = st.files_block() {
            why.into()
        } else if let Some(reason) = st.blocked_reason() {
            reason.to_owned().into()
        } else if !has_content {
            "Type a message first".into()
        } else if let Some(hint) = st.draft().filter(|d| d.send_blocked && !d.send_hint.is_empty()) {
            hint.send_hint.clone().into()
        } else if let Some(text) = st.locked_text().filter(|text| !text.is_empty()) {
            text.to_owned().into()
        } else {
            "Not ready to send yet".into()
        }
    }

    /// The second Stop and the button that is what Enter does.
    fn send_buttons(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let st = self.store.read(cx).state();
        // Files alone are something to send.
        let has_content = !text.trim().is_empty() || !st.attached().is_empty() || !st.pastes().is_empty();
        let (busy, working, can_send) = (st.busy(), st.working(), st.can_submit(text));
        let buttons = composer_buttons(working, has_content, st.action());
        let tip = Self::primary_tip(st, buttons.primary, can_send, has_content);
        let stop_u = self.motion.stop.value(if buttons.stop_beside { 1.0 } else { 0.0 }, window, cx);
        let second = (stop_u > 0.0).then(|| {
            let store = self.store.clone();
            let on = !busy && buttons.stop_beside;
            let stop = composer_button("composer-stop", Lucide::Square, "Stop the running turn", on, false, cx)
                .tooltip("Stop the running turn")
                .on_click(move |_, _, cx| store.update(cx, |s, cx| s.interrupt(cx)));
            div().w(px((COMPOSER_BUTTON + BUTTON_GAP) * stop_u)).overflow_hidden().flex_shrink_0().opacity(stop_u).child(stop)
        });
        let faces: Vec<(Lucide, f32)> = FACES
            .iter()
            .zip(&self.motion.faces)
            .map(|((face, icon), tween)| (*icon, tween.value(if *face == buttons.primary { 1.0 } else { 0.0 }, window, cx)))
            .collect();
        let stops = buttons.primary == PrimaryButton::Stop;
        let spoken = match buttons.primary {
            PrimaryButton::Send => "Send",
            PrimaryButton::Stop => "Stop the running turn",
            PrimaryButton::Steer => "Steer the response",
            PrimaryButton::Queue => "Queue until the turn ends",
        };
        let off = if stops { busy } else { !can_send };
        let primary =
            composer_primary("composer-send", &faces, spoken, off, cx).tooltip(tip).on_click(cx.listener(move |this, _, window, cx| {
                if stops {
                    this.store.update(cx, |s, cx| s.interrupt(cx));
                } else {
                    this.send(window, cx);
                }
            }));
        h_flex().flex_shrink_0().children(second).child(primary)
    }

    /// "+", `field` and the buttons; the buttons stay at the bottom as the field grows.
    pub(crate) fn box_row(&mut self, field: AnyElement, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let text = self.input.read(cx).value().to_string();
        let lines = self.text_lines(&text, window, cx);
        let expand = expand_shown(lines, self.keys.expanded).then(|| self.expand_button(cx));
        let send = self.send_buttons(&text, window, cx);
        let plus = self.plus_button(cx);
        let (width, id) = (self.keys.field_w.clone(), cx.entity_id());
        let measure = canvas(
            move |drawn, window, cx| {
                if width.replace(drawn.size.width) != drawn.size.width {
                    window.defer(cx, move |_, cx| cx.notify(id));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        h_flex()
            .w_full()
            .items_stretch()
            .gap(px(BUTTON_GAP))
            .child(v_flex().flex_shrink_0().justify_end().child(plus))
            .child(v_flex().relative().flex_1().min_w_0().justify_center().child(field).child(measure))
            .child(v_flex().flex_shrink_0().items_end().children(expand).child(div().flex_1()).child(send))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_expand_button_waits_for_three_lines() {
        assert!(!expand_shown(0, false));
        assert!(!expand_shown(2, false));
        assert!(expand_shown(3, false));
        assert!(expand_shown(1, true), "an expanded field can always be shrunk");
    }
}
