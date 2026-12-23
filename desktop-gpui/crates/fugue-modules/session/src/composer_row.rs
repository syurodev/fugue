//! The row under the message field (FUG-578): the agent, permission-mode and workspace chips, the word that says what
//! Enter does while a turn runs, a second Stop, and the one round button.

use gpui::prelude::*;
use gpui::{canvas, div, Context, IntoElement, SharedString, Window};
use gpui_component::{h_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{composer_buttons, ComposerAction, ComposerState, ComposerTarget, PrimaryButton};
use ui_kit::{button_glyph, chip, px, round_button, ButtonKind, Tokens, Tween, CONTROL_H, ICON_MD, ICON_SM, TEXT_BODY, TEXT_SM};

use crate::composer::Composer;
use crate::composer_panels::Kind;

/// Under this width of the box the mode and workspace chips show their icon only.
const NARROW_W: f32 = 600.0;
/// Under this width (a narrow split) the agent chip is its icon too, and the expand button leaves the row unless the
/// field is expanded: the shortcut still works.
const TIGHT_W: f32 = 420.0;

/// The motion of the row's own parts.
pub(crate) struct RowMotion {
    hint: Tween,
    stop: Tween,
    faces: [Tween; 4],
}

impl Default for RowMotion {
    fn default() -> Self {
        Self { hint: Tween::new(150), stop: Tween::new(220), faces: [0, 1, 2, 3].map(|_| Tween::new(140)) }
    }
}

const FACES: [(PrimaryButton, Lucide); 4] = [
    (PrimaryButton::Send, Lucide::ArrowUp),
    (PrimaryButton::Stop, Lucide::Square),
    (PrimaryButton::Steer, Lucide::CornerDownRight),
    (PrimaryButton::Queue, Lucide::Clock),
];

struct ChipData {
    model: String,
    effort: String,
    mode: Option<(String, bool)>,
    workspace: Option<(String, bool)>,
}

/// The chips of the shown target, from what the host offers. `None` until it has been read.
fn chip_data(st: &ComposerState) -> Option<ChipData> {
    let busy = st.busy();
    match st.target() {
        ComposerTarget::Draft(_) => {
            let d = st.draft()?;
            let model = if d.chip_model.is_empty() { "Model".to_owned() } else { d.chip_model.clone() };
            let effort = match (d.effort_supported, d.chip_effort.as_str()) {
                (false, _) => String::new(),
                (true, "") => "Auto".to_owned(),
                (true, effort) => effort.to_owned(),
            };
            let mode = if d.mode_chip.label.is_empty() { "Mode".to_owned() } else { d.mode_chip.label.clone() };
            let workspace = match (d.workspace_name.as_str(), d.folder_name.as_str()) {
                ("", "") => "Workspace".to_owned(),
                (workspace, "") => workspace.to_owned(),
                ("", folder) => folder.to_owned(),
                (workspace, folder) => format!("{workspace} / {folder}"),
            };
            Some(ChipData { model, effort, mode: Some((mode, !busy)), workspace: Some((workspace, !busy && d.usable_roots.len() > 1)) })
        }
        ComposerTarget::Session(_) => {
            let info = st.info()?;
            let listed = st
                .models()
                .and_then(|d| d.groups.iter().flat_map(|g| g.rows.iter().chain(&g.more)).find(|r| !r.id.is_empty() && r.id == info.model));
            let model = match listed {
                Some(row) => row.label.clone(),
                None if info.model.is_empty() => "Default model".to_owned(),
                None => info.model.clone(),
            };
            let host = st.host();
            let effort = host.filter(|h| !h.effort_options.is_empty()).map(|h| h.effort_chip.label.clone()).unwrap_or_default();
            let mode = host.map(|h| {
                let label = if h.mode_chip.label.is_empty() { "Mode".to_owned() } else { h.mode_chip.label.clone() };
                (label, !busy && !h.mode_chip.read_only)
            });
            Some(ChipData { model, effort, mode, workspace: None })
        }
        ComposerTarget::None => None,
    }
}

impl Composer {
    /// `el`, noting where it is drawn: its panel grows out of there.
    pub(crate) fn anchored_chip(&self, kind: Kind, el: impl IntoElement, cx: &mut Context<Self>) -> gpui::Div {
        let pop = self.panels.pop(kind);
        let (anchor, open, id) = (pop.anchor.clone(), pop.open, cx.entity_id());
        let measure = canvas(
            move |drawn, window, cx| {
                if anchor.replace(drawn) != drawn && open {
                    window.defer(cx, move |_, cx| cx.notify(id));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        div().relative().min_w_0().child(el).child(measure)
    }

    fn chips(&self, narrow: bool, tight: bool, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let Some(data) = chip_data(self.store.read(cx).state()) else { return Vec::new() };
        let t = Tokens::of(cx).clone();
        let words = |text: String, color| div().min_w_0().truncate().text_size(px(TEXT_BODY)).text_color(color).child(text);
        let open = |kind| self.panels.pop(kind).open;
        let mut chips = Vec::new();

        let spoken = if data.effort.is_empty() {
            format!("Agent: {}", data.model)
        } else {
            format!("Agent: {}, effort {}", data.model, data.effort)
        };
        let tip: SharedString = if cfg!(target_os = "macos") { "Agent (⌘⇧M)" } else { "Agent (Ctrl+Shift+M)" }.into();
        let face = h_flex().gap_2().items_center().min_w_0().child(button_glyph(Lucide::Cpu, ICON_SM, true, cx)).when(!tight, |el| {
            el.child(words(data.model, t.fg))
                .when(!data.effort.is_empty(), |el| el.child(words(format!("· {}", data.effort), t.fg_muted)))
                .child(button_glyph(Lucide::ChevronDown, ICON_SM, true, cx))
        });
        let agent = chip("composer-model", spoken, open(Kind::Agent), cx)
            .child(face)
            .when(!open(Kind::Agent), |el| el.tooltip(tip))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(Kind::Agent, window, cx)));
        chips.push(self.anchored_chip(Kind::Agent, agent, cx).into_any_element());

        let quiet = [
            (Kind::Mode, "composer-mode", Lucide::ShieldCheck, "Permission mode", data.mode),
            (Kind::Workspace, "composer-workspace", Lucide::FolderOpen, "Workspace and folder", data.workspace),
        ];
        for (kind, id, icon, role, value) in quiet {
            let Some((label, enabled)) = value else { continue };
            let face = h_flex().gap_2().items_center().min_w_0().child(button_glyph(icon, ICON_SM, enabled, cx)).when(!narrow, |el| {
                el.child(words(label.clone(), t.fg_muted)).child(button_glyph(Lucide::ChevronDown, ICON_SM, enabled, cx))
            });
            let tip: SharedString = if narrow { format!("{role}: {label}") } else { role.to_owned() }.into();
            let button = chip(id, format!("{role}: {label}"), open(kind), cx)
                .child(face)
                .when(!open(kind), |el| el.tooltip(tip))
                .disabled(!enabled)
                .on_click(cx.listener(move |this, _, window, cx| this.toggle_panel(kind, window, cx)));
            chips.push(self.anchored_chip(kind, button, cx).into_any_element());
        }
        chips
    }

    /// Opens the prompt history and the templates; off when the host locked the session's composer.
    fn library_button(&self, cx: &mut Context<Self>) -> gpui::Div {
        let open = self.panel_open(Kind::Library);
        let st = self.store.read(cx).state();
        let off = st.locked_text().is_some_and(|text| !text.is_empty());
        let button = chip("composer-library", "Prompt history and templates", open, cx)
            .px_0()
            .w(px(CONTROL_H))
            .child(button_glyph(Lucide::Library, ICON_MD, !off, cx))
            .when(!open, |el| el.tooltip("Prompt history and templates (Ctrl+R)"))
            .disabled(off)
            .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(Kind::Library, window, cx)));
        self.anchored_chip(Kind::Library, button, cx)
    }

    fn expand_button(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let expanded = self.keys.expanded;
        let (icon, label) = if expanded { (Lucide::Minimize2, "Shrink the input") } else { (Lucide::Maximize2, "Expand the input") };
        let keys = if cfg!(target_os = "macos") { "⌘⇧E" } else { "Ctrl+Shift+E" };
        let button = chip("composer-expand", label, false, cx)
            .px_0()
            .w(px(CONTROL_H))
            .child(button_glyph(icon, ICON_MD, true, cx))
            .tooltip(format!("{label} ({keys})"))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_expand(cx)));
        div().id("composer-expand-hold").child(button)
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

    /// The whole row. `width` is the box's, in screen pixels.
    pub(crate) fn controls(&mut self, width: gpui::Pixels, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let narrow = width > px(0.0) && width < px(NARROW_W);
        let tight = width > px(0.0) && width < px(TIGHT_W);
        let chips = self.chips(narrow, tight, cx);
        let text = self.input.read(cx).value().to_string();
        let attach = self.attach_button(cx);
        let st = self.store.read(cx).state();
        // Files alone are something to send.
        let has_content = !text.trim().is_empty() || !st.attached().is_empty() || !st.pastes().is_empty();
        let (busy, working, can_send) = (st.busy(), st.working(), st.can_submit(&text));
        let buttons = composer_buttons(working, has_content, st.action());
        let tip = Self::primary_tip(st, buttons.primary, can_send, has_content);
        let hint = match buttons.primary {
            PrimaryButton::Steer => Some("Steer"),
            PrimaryButton::Queue => Some("Queue"),
            _ => None,
        };
        let t = Tokens::of(cx).clone();
        let hint_alpha = self.motion.hint.value(if hint.is_some() { 1.0 } else { 0.0 }, window, cx);
        // The word fades out after it stopped applying.
        if let Some(hint) = hint {
            self.last_hint = hint;
        }
        let word = (hint_alpha > 0.0 && !narrow)
            .then(|| div().text_size(px(TEXT_SM)).text_color(t.fg_subtle).opacity(hint_alpha).mr_1().child(self.last_hint));
        let stop_u = self.motion.stop.value(if buttons.stop_beside { 1.0 } else { 0.0 }, window, cx);
        let second = (stop_u > 0.0).then(|| {
            let store = self.store.clone();
            let stop = round_button("composer-stop", ButtonKind::Secondary, &[(Lucide::Square, 1.0)], "Stop the running turn")
                .tooltip("Stop the running turn")
                .disabled(busy || !buttons.stop_beside)
                .on_click(move |_, _, cx| store.update(cx, |s, cx| s.interrupt(cx)));
            div().w(px(CONTROL_H * stop_u)).overflow_hidden().flex_shrink_0().opacity(stop_u).child(stop)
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
        let primary = round_button("composer-send", ButtonKind::Primary, &faces, spoken)
            .tooltip(tip)
            .disabled(if stops { busy } else { !can_send })
            .on_click(cx.listener(move |this, _, window, cx| {
                if stops {
                    this.store.update(cx, |s, cx| s.interrupt(cx));
                } else {
                    this.send(window, cx);
                }
            }));
        let library = self.library_button(cx);
        let expand = (!tight || self.keys.expanded).then(|| self.expand_button(cx));
        h_flex()
            .w_full()
            .items_center()
            .gap_2()
            .child(h_flex().flex_1().min_w_0().gap_1().child(attach).children(chips))
            .child(h_flex().flex_shrink_0().child(library).children(expand))
            .children(word)
            .children(second)
            .child(primary)
    }
}
