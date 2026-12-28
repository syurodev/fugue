//! What opens out of the composer's chips (FUG-578): the agent panel, the mode menu and the workspace menu. Each grows out
//! of its chip and shrinks back into it (`popout.rs`); one is open at a time. Escape, a press outside and the chip close
//! it, and the keyboard goes back to the message field.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    actions, AnyElement, App, Bounds, Context, FocusHandle, Focusable as _, KeyBinding, KeyDownEvent, MouseDownEvent, Pixels, ScrollHandle,
    Window,
};
use gpui_component::input::{InputEvent, InputState};

use fugue_store::VendorKind;
use ui_kit::{px, Follow, SliderState, Tween};

use crate::composer::Composer;
use crate::composer_add::next_enabled;
use crate::composer_agent::AgentView;
use crate::composer_effort::Preview;
use crate::popout::{self, Paint, Popout, KEY_CONTEXT};

actions!(composer_panel, [DismissPanel, PanelUp, PanelDown]);

/// Binds the keys of the composer's panels, once at start-up.
pub fn install(cx: &mut App) {
    let in_input = "ComposerPanel > Input";
    cx.bind_keys([
        KeyBinding::new("escape", DismissPanel, Some(KEY_CONTEXT)),
        KeyBinding::new("escape", DismissPanel, Some(in_input)),
        KeyBinding::new("up", PanelUp, Some(in_input)),
        KeyBinding::new("down", PanelDown, Some(in_input)),
        KeyBinding::new("ctrl-r", DismissPanel, Some(in_input)),
    ]);
    crate::composer_input::install(cx);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Agent,
    Mode,
    Workspace,
    /// The prompt history and the templates (`composer_library_view.rs`).
    Library,
    /// The context window's use (`composer_context_panel.rs`).
    Context,
    /// The quota windows of the vendor's account (`composer_limits.rs`).
    Limits,
    /// The session's MCP servers and the sign-in to one (`composer_mcp_panel.rs`).
    Mcp,
    /// The "+" menu (`composer_add.rs`).
    Add,
}

pub(crate) const KINDS: [Kind; 8] =
    [Kind::Agent, Kind::Mode, Kind::Workspace, Kind::Library, Kind::Context, Kind::Limits, Kind::Mcp, Kind::Add];
/// The panels that are a short list the arrows walk.
const MENUS: [Kind; 3] = [Kind::Mode, Kind::Workspace, Kind::Add];
/// The space between a chip of the lower row and its panel, and between the box and a panel over it.
const CHIP_GAP: f32 = 4.0;
pub(crate) const AGENT_W: f32 = 320.0;
const BOX_GAP: f32 = 8.0;

/// Where a panel of `width` wants to stand: its left edge and its bottom edge. The panels of the box ("+" and the
/// history) stand over the box from its left edge. Those of the lower row stand just over their chip and may cover the
/// box; the ones of the right side end where the box ends.
fn stands(kind: Kind, chip: Bounds<Pixels>, composer: Bounds<Pixels>, width: Pixels) -> (Pixels, Pixels) {
    match kind {
        Kind::Add | Kind::Library => (composer.left(), composer.top() - px(BOX_GAP)),
        Kind::Agent | Kind::Context | Kind::Limits => (composer.right() - width, chip.top() - px(CHIP_GAP)),
        Kind::Mode | Kind::Workspace | Kind::Mcp => (chip.left(), chip.top() - px(CHIP_GAP)),
    }
}

impl Kind {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Agent => "composer-agent-panel",
            Self::Mode => "composer-mode-menu",
            Self::Workspace => "composer-workspace-menu",
            Self::Library => "composer-library-panel",
            Self::Context => "composer-context-panel",
            Self::Limits => "composer-limits-panel",
            Self::Mcp => "composer-mcp-panel",
            Self::Add => "composer-add-menu",
        }
    }

    pub(crate) fn width(self) -> f32 {
        match self {
            Self::Agent => AGENT_W,
            Self::Context | Self::Limits => 290.0,
            Self::Mode => 310.0,
            Self::Workspace | Self::Add => 250.0,
            Self::Library => 480.0,
            Self::Mcp => 320.0,
        }
    }
}

pub(crate) struct Panels {
    pops: [Popout; 8],
    /// The model panel's filter: a text input with no face.
    pub(crate) search: gpui::Entity<InputState>,
    pub(crate) custom: gpui::Entity<InputState>,
    pub(crate) editing_custom: bool,
    /// The vendor tab the model panel shows; `None` is the one in use.
    pub(crate) tab: Option<VendorKind>,
    /// Whether "More models" is shown; `None` until the user says.
    pub(crate) more_open: Option<bool>,
    /// What the model panel draws; `None` when it has to be read again.
    pub(crate) agent_view: Option<Rc<AgentView>>,
    /// Where the arrows stand: a row of the open panel.
    pub(crate) cursor: Option<usize>,
    pub(crate) scroll: ScrollHandle,
    pub(crate) effort: gpui::Entity<SliderState>,
    pub(crate) effort_focus: FocusHandle,
    /// The level a drag stands on and has not picked yet.
    pub(crate) effort_preview: Option<Preview>,
    pub(crate) effort_thumb: Tween,
    height: Tween,
    /// Where the composer's box was last drawn: the panels stand over it.
    pub(crate) composer: Rc<Cell<Bounds<Pixels>>>,
}

impl Panels {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Composer>) -> (Self, Vec<gpui::Subscription>) {
        let search = cx.new(|cx| InputState::new(window, cx));
        let custom = cx.new(|cx| InputState::new(window, cx).placeholder("Model id"));
        let effort = cx.new(|_| SliderState::new().min(0.0).max(1.0).step(1.0));
        let on_search = cx.subscribe_in(&search, window, |this: &mut Composer, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                this.panels.cursor = None;
                this.panels.agent_view = None;
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.confirm_row(window, cx),
            _ => {}
        });
        let on_custom = cx.subscribe_in(&custom, window, |this: &mut Composer, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit_custom(window, cx);
            }
        });
        let on_effort = cx.subscribe(&effort, |this: &mut Composer, _, event, cx| this.on_effort(event, cx));
        let panels = Self {
            pops: KINDS.map(|_| Popout::new(cx)),
            search,
            custom,
            editing_custom: false,
            tab: None,
            more_open: None,
            agent_view: None,
            cursor: None,
            scroll: ScrollHandle::new(),
            effort,
            effort_focus: cx.focus_handle().tab_stop(true),
            effort_preview: None,
            effort_thumb: Tween::new(Follow::THUMB),
            height: Tween::new(Follow::RESIZE),
            composer: Rc::default(),
        };
        (panels, vec![on_search, on_custom, on_effort])
    }

    pub(crate) fn is_composing(&self, cx: &App) -> bool {
        self.search.read(cx).is_composing() || self.custom.read(cx).is_composing()
    }

    pub(crate) fn pop(&self, kind: Kind) -> &Popout {
        &self.pops[kind as usize]
    }

    fn pop_mut(&mut self, kind: Kind) -> &mut Popout {
        &mut self.pops[kind as usize]
    }

    /// Everything gone at once: the composer moved to another target.
    pub(crate) fn reset(&mut self, cx: &mut App) {
        self.pops.iter_mut().for_each(|p| p.shut(cx));
        self.agent_view = None;
    }
}

impl Composer {
    pub(crate) fn toggle_panel(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        if self.panels.pop(kind).open {
            self.close_panels(window, cx);
        } else {
            self.open_panel(kind, window, cx);
        }
    }

    /// A closing panel is still drawn: what it holds must not act any more.
    pub(crate) fn panel_open(&self, kind: Kind) -> bool {
        self.panels.pop(kind).open
    }

    fn open_panel(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        // One thing is open over the composer at a time.
        self.menu.state.dismiss();
        for other in KINDS {
            self.panels.pop_mut(other).open = false;
        }
        self.panels.pop_mut(kind).open = true;
        self.panels.cursor = None;
        // Opened by a key, the arrows start on a row that shows where they are.
        let by_key = window.last_input_was_keyboard();
        if kind == Kind::Library {
            // It has no button of its own: it grows out of "+", also when the key opens it.
            let plus = self.panels.pop(Kind::Add).anchor.get();
            self.panels.pop(kind).anchor.set(plus);
        }
        if matches!(kind, Kind::Library | Kind::Context | Kind::Limits | Kind::Mcp) {
            self.panels.height.reset();
        }
        if kind == Kind::Agent {
            self.panels.tab = None;
            self.panels.more_open = None;
            self.panels.agent_view = None;
            self.panels.editing_custom = false;
            self.panels.effort_preview = None;
            self.panels.effort_thumb.reset();
            self.panels.height.reset();
            self.panels.scroll.set_offset(gpui::point(px(0.0), px(0.0)));
            self.panels.search.update(cx, |input, cx| input.set_value("", window, cx));
            self.store.update(cx, |store, cx| store.open_model_menu(cx));
            let search = self.panels.search.focus_handle(cx);
            window.focus(&search, cx);
            if by_key {
                self.panels.cursor = self.agent_checked(cx);
                if let Some(at) = self.panels.cursor {
                    self.panels.scroll.scroll_to_item(at);
                }
            }
        } else if kind == Kind::Library {
            self.panels.pop(kind).scroll.set_offset(gpui::point(px(0.0), px(0.0)));
            self.open_library(window, cx);
        } else {
            self.panels.pop(kind).scroll.set_offset(gpui::point(px(0.0), px(0.0)));
            window.focus(&self.panels.pop(kind).focus, cx);
            self.opened_status(kind, cx);
            if by_key && MENUS.contains(&kind) {
                self.panels.cursor = match kind {
                    Kind::Add => next_enabled(&self.add_enabled(cx), None, 1),
                    _ => {
                        let rows = self.menu_rows(kind, cx);
                        rows.iter().position(|r| r.checked).or((!rows.is_empty()).then_some(0))
                    }
                };
            }
        }
        cx.notify();
    }

    /// Closes whatever is open. The keyboard goes back to the message field if it was in the panel.
    pub(crate) fn close_panels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for kind in KINDS {
            if !self.panels.pop(kind).open {
                continue;
            }
            let had = self.panels.pop(kind).focus.contains_focused(window, cx);
            self.panels.pop_mut(kind).open = false;
            if had {
                let input = self.input_focus(cx);
                window.focus(&input, cx);
            }
        }
        cx.notify();
    }

    /// A press outside closes; a press on a chip is left to the chip.
    fn pressed_outside(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if KINDS.iter().any(|k| self.panels.pop(*k).anchor.get().contains(&event.position)) {
            return;
        }
        self.close_panels(window, cx);
        // A press on bare ground focuses nothing in particular: the field takes the keyboard back.
        let input = self.input_focus(cx);
        window.defer(cx, move |window, cx| {
            if window.focused(cx).is_none_or(|focused| focused.contains(&input, window)) {
                window.focus(&input, cx);
            }
        });
    }

    fn on_menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(kind) = MENUS.into_iter().find(|k| self.panels.pop(*k).open) else { return };
        if event.keystroke.modifiers.modified() || !self.panels.pop(kind).focus.is_focused(window) {
            return;
        }
        match event.keystroke.key.as_str() {
            "up" => self.move_cursor(-1, cx),
            "down" => self.move_cursor(1, cx),
            "enter" | "space" => self.confirm_row(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    pub(crate) fn move_cursor(&mut self, step: isize, cx: &mut Context<Self>) {
        if self.panels.pop(Kind::Library).open {
            self.move_library_cursor(step, cx);
        } else if self.panels.pop(Kind::Agent).open {
            self.move_agent_cursor(step, cx);
        } else if let Some(kind) = MENUS.into_iter().find(|k| self.panels.pop(*k).open) {
            let enabled = match kind {
                Kind::Add => self.add_enabled(cx).to_vec(),
                _ => vec![true; self.menu_rows(kind, cx).len()],
            };
            self.panels.cursor = next_enabled(&enabled, self.panels.cursor, step);
            if let Some(at) = self.panels.cursor {
                self.panels.pop(kind).scroll.scroll_to_item(at);
            }
        }
        cx.notify();
    }

    fn confirm_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panels.pop(Kind::Agent).open {
            self.confirm_agent(window, cx);
        } else if let Some(kind) = MENUS.into_iter().find(|k| self.panels.pop(*k).open) {
            if let Some(at) = self.panels.cursor {
                match kind {
                    Kind::Add => self.pick_add(at, window, cx),
                    _ => self.pick_menu_row(kind, at, window, cx),
                }
            }
        }
    }

    /// The panels over the window: the open one and any that is still closing.
    pub(crate) fn overlays(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        for kind in KINDS {
            let u = self.panels.pop(kind).progress(window, cx);
            if u <= 0.0 && !self.panels.pop(kind).open {
                continue;
            }
            let (height, content) = match kind {
                Kind::Agent => self.agent_panel(window, cx),
                Kind::Mode | Kind::Workspace => self.menu_panel(kind, cx),
                Kind::Library => self.library_panel(window, cx),
                Kind::Context => self.context_panel(cx),
                Kind::Limits => self.limits_panel(cx),
                Kind::Mcp => self.mcp_panel(window, cx),
                Kind::Add => self.add_panel(cx),
            };
            // The tween is the open panel's alone: one still closing would leave its own height in it for the next.
            let height = match kind {
                Kind::Agent | Kind::Library | Kind::Context | Kind::Limits | Kind::Mcp if self.panels.pop(kind).open => {
                    self.panels.height.value(height, window, cx)
                }
                _ => height,
            };
            let pop = self.panels.pop(kind);
            let anchor = pop.anchor.get();
            let width = px(kind.width()).min(window.viewport_size().width - px(2.0 * popout::MARGIN));
            let (left, bottom) = stands(kind, anchor, self.panels.composer.get(), width);
            let bounds = popout::place(left, bottom, window.viewport_size(), width, px(height));
            let content = content.h(bounds.size.height);
            let paint = Paint { id: kind.id(), u, bounds, content };
            out.push(popout::overlay(pop, paint, window, cx, Self::pressed_outside, |el, cx| {
                el.on_action(cx.listener(|this, _: &DismissPanel, window, cx| this.dismiss_panel(window, cx)))
                    .on_action(cx.listener(|this, _: &PanelUp, _, cx| this.move_cursor(-1, cx)))
                    .on_action(cx.listener(|this, _: &PanelDown, _, cx| this.move_cursor(1, cx)))
                    .on_key_down(cx.listener(Self::on_menu_key))
            }));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use gpui::{point, size};
    use ui_kit::screen_px;

    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(screen_px(x), screen_px(y)), size(screen_px(w), screen_px(h)))
    }

    #[test]
    fn the_lower_rows_panels_cover_the_box_and_the_boxs_own_stand_over_it() {
        let (composer, chip) = (rect(100.0, 600.0, 700.0, 48.0), rect(120.0, 652.0, 28.0, 28.0));
        let width = screen_px(320.0);
        assert_eq!(stands(Kind::Mode, chip, composer, width), (screen_px(120.0), screen_px(648.0)));
        assert_eq!(stands(Kind::Agent, chip, composer, width), (screen_px(480.0), screen_px(648.0)));
        for kind in [Kind::Add, Kind::Library] {
            assert_eq!(stands(kind, chip, composer, width), (screen_px(100.0), screen_px(592.0)));
        }
    }
}
