//! How the message field behaves (FUG-581): ↑ and ↓ over the session's earlier prompts, Escape, the expanded field and
//! the long paste chip. The keys are taken in the capture phase of the field's own actions, after whatever is open has
//! had them, and never while the input method composes.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{actions, App, ClipboardItem, Context, KeyBinding, KeyUpEvent, Pixels, Window};
use gpui_component::input::{Escape, MoveDown, MoveUp};

use fugue_store::{History, HistoryKey, MenuKey};
use ui_kit::{px, Follow, Tween};

use crate::composer::{Composer, MAX_ROWS};
use crate::composer_panels::{Kind, KINDS};

actions!(composer_input, [ToggleLibrary, ToggleExpand]);

/// The key context of the composer's box.
pub(crate) const KEY_CONTEXT: &str = "Composer";
/// The height of one line of the field, in design pixels.
const LINE_H: f32 = 20.0;
/// The share of the slot's height the expanded field takes, and the most lines it has.
const EXPANDED_SHARE: f32 = 0.5;
const EXPANDED_MAX_ROWS: usize = 24;

pub(crate) fn install(cx: &mut App) {
    let field = Some("Composer > Input");
    let expand = if cfg!(target_os = "macos") { "cmd-shift-e" } else { "ctrl-shift-e" };
    cx.bind_keys([KeyBinding::new("ctrl-r", ToggleLibrary, field), KeyBinding::new(expand, ToggleExpand, field)]);
}

/// What the field's behaviour keeps between keys and frames.
pub(crate) struct InputKeys {
    pub(crate) history: History,
    /// The Escape now held down has done something: its repeats do nothing.
    escape_held: bool,
    pub(crate) expanded: bool,
    grow: Tween,
    /// The fewest lines last given to the field.
    pub(crate) rows: usize,
    /// The width of the field, as last drawn.
    pub(crate) field_w: Rc<Cell<Pixels>>,
    /// The placeholder last given to the field.
    pub(crate) placeholder: &'static str,
    /// The height of a new session's centred column with the box at rest, in design pixels, as last drawn.
    pub(crate) draft_rest: Rc<Cell<f32>>,
    /// The height of the slot the composer is in, as last drawn.
    pub(crate) slot_h: Rc<Cell<Pixels>>,
}

impl Default for InputKeys {
    fn default() -> Self {
        Self {
            history: History::default(),
            escape_held: false,
            expanded: false,
            grow: Tween::new(Follow::RESIZE),
            rows: 1,
            field_w: Rc::default(),
            placeholder: "",
            slot_h: Rc::default(),
            draft_rest: Rc::default(),
        }
    }
}

/// What one Escape does in the field, the first that applies: what is open closes, a selection is let go, the running
/// turn stops, the expanded field folds. `None` leaves the key to whoever else wants it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EscapeStep {
    ClosePanel,
    Unselect,
    Stop,
    Collapse,
}

#[derive(Clone, Copy, Debug, Default)]
struct EscapeState {
    panel: bool,
    selection: bool,
    /// A turn runs and no write waits for the host.
    stoppable: bool,
    expanded: bool,
}

fn escape_step(state: EscapeState) -> Option<EscapeStep> {
    [
        (state.panel, EscapeStep::ClosePanel),
        (state.selection, EscapeStep::Unselect),
        (state.stoppable, EscapeStep::Stop),
        (state.expanded, EscapeStep::Collapse),
    ]
    .into_iter()
    .find_map(|(applies, step)| applies.then_some(step))
}

/// The lines of the expanded field in a slot `slot` design pixels high.
fn expanded_rows(slot: f32) -> usize {
    ((slot * EXPANDED_SHARE / LINE_H) as usize).clamp(1, EXPANDED_MAX_ROWS)
}

impl Composer {
    /// Puts `text` in the field with the caret at its end. `undoable` keeps what it replaces for Ctrl+Z.
    pub(crate) fn set_prompt(&mut self, text: String, undoable: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| {
            let end = text.len();
            if undoable {
                input.replace_all(text, window, cx);
            } else {
                input.set_value(text, window, cx);
            }
            input.set_selected_range(end..end, cx);
        });
        self.report_typed(cx);
        // A recalled `/command` must not open the menu, which would take the next ↑.
        self.sync_menu(window, cx);
        self.menu.state.dismiss();
        cx.notify();
    }

    fn history_key(&mut self, key: HistoryKey, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.input.read(cx).is_composing() || !self.field_focused(window, cx) || KINDS.iter().any(|k| self.panel_open(*k)) {
            return false;
        }
        let Some(transcript) = self.transcript.clone() else { return false };
        let current = self.input.read(cx).value().to_string();
        if !self.keys.history.owns(&current) {
            return false;
        }
        let prompts = transcript.read(cx).user_prompts();
        let Some(text) = self.keys.history.step(&prompts, key, &current) else { return false };
        self.set_prompt(text, false, window, cx);
        true
    }

    fn escape_key(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // A drag in flight is cancelled by the frame's own Escape.
        if self.input.read(cx).is_composing() || cx.has_active_drag() {
            return false;
        }
        if self.keys.escape_held {
            return true;
        }
        let took = self.menu_key(MenuKey::Escape, window, cx) || self.escape_field(window, cx);
        self.keys.escape_held = took;
        took
    }

    fn escape_field(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.field_focused(window, cx) {
            return false;
        }
        let store = self.store.read(cx).state();
        let state = EscapeState {
            panel: KINDS.iter().any(|k| self.panel_open(*k)),
            selection: !self.input.read(cx).selected_range().is_empty(),
            stoppable: store.stoppable() && !store.stopping(),
            expanded: self.keys.expanded,
        };
        match escape_step(state) {
            Some(EscapeStep::ClosePanel) => self.close_panels(window, cx),
            Some(EscapeStep::Unselect) => self.input.update(cx, |input, cx| {
                let at = input.cursor();
                input.set_selected_range(at..at, cx);
            }),
            Some(EscapeStep::Stop) => self.store.update(cx, |store, cx| store.interrupt(cx)),
            Some(EscapeStep::Collapse) => self.keys.expanded = false,
            None => return false,
        }
        cx.notify();
        true
    }

    /// The press is over: the next Escape acts again.
    pub(crate) fn release_escape(&mut self) {
        self.keys.escape_held = false;
    }

    pub(crate) fn toggle_expand(&mut self, cx: &mut Context<Self>) {
        self.keys.expanded = !self.keys.expanded;
        cx.notify();
    }

    /// Gives the field its lines for this frame: it grows to the expanded height and back over a few frames, and jumps
    /// under reduced motion.
    pub(crate) fn grow_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let u = self.keys.grow.value(if self.keys.expanded { 1.0 } else { 0.0 }, window, cx);
        let slot = self.keys.slot_h.get();
        let slot = if slot > px(0.0) { slot } else { window.viewport_size().height };
        let target = expanded_rows(slot / px(1.0));
        let rows = 1 + ((target - 1) as f32 * u).round() as usize;
        if rows != self.keys.rows {
            self.keys.rows = rows;
            self.input.update(cx, |input, cx| input.set_auto_grow(rows, rows.max(MAX_ROWS), cx));
        }
    }

    /// A long text paste becomes a chip; true when it was taken.
    pub(crate) fn paste_text(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let Some(text) = item.text() else { return false };
        self.store.update(cx, |store, cx| store.paste_long(&text, cx))
    }

    /// `el` (the composer's box) with the field's keys taken before the field. The caret menus' keys go on first.
    pub(crate) fn input_keys<E: InteractiveElement>(&self, el: E, cx: &mut Context<Self>) -> E {
        el.key_context(KEY_CONTEXT)
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                if this.history_key(HistoryKey::Up, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                if this.history_key(HistoryKey::Down, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                if this.escape_key(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_key_up(cx.listener(|this, event: &KeyUpEvent, _, _| {
                if event.keystroke.key == "escape" {
                    this.release_escape();
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleLibrary, window, cx| {
                if !this.input.read(cx).is_composing() {
                    this.toggle_panel(Kind::Library, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleExpand, _, cx| this.toggle_expand(cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_closes_what_is_open_before_it_stops_the_turn() {
        let all = EscapeState { panel: true, selection: true, stoppable: true, expanded: true };
        assert_eq!(escape_step(all), Some(EscapeStep::ClosePanel));
        assert_eq!(escape_step(EscapeState { panel: false, ..all }), Some(EscapeStep::Unselect));
        assert_eq!(escape_step(EscapeState { panel: false, selection: false, ..all }), Some(EscapeStep::Stop));
        assert_eq!(escape_step(EscapeState { expanded: true, ..EscapeState::default() }), Some(EscapeStep::Collapse));
        assert_eq!(escape_step(EscapeState::default()), None, "idle: the key is not taken");
    }

    #[test]
    fn the_expanded_field_follows_the_slot_and_stays_bounded() {
        assert_eq!(expanded_rows(0.0), 1);
        assert_eq!(expanded_rows(400.0), 10, "a split slot");
        assert_eq!(expanded_rows(800.0), 20);
        assert_eq!(expanded_rows(4000.0), EXPANDED_MAX_ROWS);
    }
}
