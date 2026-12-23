//! What opens out of the composer's chips (FUG-578): the agent panel, the mode menu and the workspace menu. Each grows out
//! of its chip and shrinks back into it (`popout.rs`); one is open at a time. Escape, a press outside and the chip close
//! it, and the keyboard goes back to the message field.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    actions, AnyElement, App, Bounds, Context, Focusable as _, KeyBinding, KeyDownEvent, MouseDownEvent, Pixels, ScrollHandle, Window,
};
use gpui_component::input::{InputEvent, InputState};

use fugue_store::VendorKind;
use ui_kit::{px, Tween};

use crate::composer::Composer;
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
    /// The session's MCP servers and the sign-in to one (`composer_mcp_panel.rs`).
    Mcp,
}

pub(crate) const KINDS: [Kind; 6] = [Kind::Agent, Kind::Mode, Kind::Workspace, Kind::Library, Kind::Context, Kind::Mcp];

impl Kind {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Agent => "composer-agent-panel",
            Self::Mode => "composer-mode-menu",
            Self::Workspace => "composer-workspace-menu",
            Self::Library => "composer-library-panel",
            Self::Context => "composer-context-panel",
            Self::Mcp => "composer-mcp-panel",
        }
    }

    pub(crate) fn width(self) -> f32 {
        match self {
            Self::Agent | Self::Context => 320.0,
            Self::Mode | Self::Workspace => 240.0,
            Self::Library => 440.0,
            Self::Mcp => 400.0,
        }
    }
}

pub(crate) struct Panels {
    pops: [Popout; 6],
    pub(crate) search: gpui::Entity<InputState>,
    pub(crate) custom: gpui::Entity<InputState>,
    pub(crate) editing_custom: bool,
    /// The vendor tab the agent panel shows; `None` is the one in use.
    pub(crate) tab: Option<VendorKind>,
    /// Where the arrows stand: a row of the open panel.
    pub(crate) cursor: Option<usize>,
    pub(crate) scroll: ScrollHandle,
    pub(crate) vendor_thumb: Tween,
    pub(crate) effort_thumb: Tween,
    pub(crate) library_thumb: Tween,
    height: Tween,
    /// Where the composer's box was last drawn: the panels stand over it.
    pub(crate) composer: Rc<Cell<Bounds<Pixels>>>,
}

impl Panels {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Composer>) -> (Self, Vec<gpui::Subscription>) {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search models"));
        let custom = cx.new(|cx| InputState::new(window, cx).placeholder("Model id"));
        let on_search = cx.subscribe_in(&search, window, |this: &mut Composer, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                this.panels.cursor = None;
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
        let panels = Self {
            pops: KINDS.map(|_| Popout::new(cx)),
            search,
            custom,
            editing_custom: false,
            tab: None,
            cursor: None,
            scroll: ScrollHandle::new(),
            vendor_thumb: Tween::new(240),
            effort_thumb: Tween::new(240),
            library_thumb: Tween::new(240),
            height: Tween::new(220),
            composer: Rc::default(),
        };
        (panels, vec![on_search, on_custom])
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
        if matches!(kind, Kind::Library | Kind::Context | Kind::Mcp) {
            self.panels.height.reset();
        }
        if kind == Kind::Agent {
            self.panels.tab = None;
            self.panels.editing_custom = false;
            self.panels.vendor_thumb.reset();
            self.panels.effort_thumb.reset();
            self.panels.height.reset();
            self.panels.scroll.set_offset(gpui::point(px(0.0), px(0.0)));
            self.panels.search.update(cx, |input, cx| input.set_value("", window, cx));
            self.store.update(cx, |store, cx| store.open_model_menu(cx));
            let search = self.panels.search.focus_handle(cx);
            window.focus(&search, cx);
        } else if kind == Kind::Library {
            self.panels.library_thumb.reset();
            self.panels.pop(kind).scroll.set_offset(gpui::point(px(0.0), px(0.0)));
            self.open_library(window, cx);
        } else {
            self.panels.pop(kind).scroll.set_offset(gpui::point(px(0.0), px(0.0)));
            window.focus(&self.panels.pop(kind).focus, cx);
            self.opened_status(kind, cx);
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
        let Some(kind) = [Kind::Mode, Kind::Workspace].into_iter().find(|k| self.panels.pop(*k).open) else { return };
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
        } else if let Some(kind) = [Kind::Mode, Kind::Workspace].into_iter().find(|k| self.panels.pop(*k).open) {
            let count = self.menu_rows(kind, cx).len() as isize;
            let next = match self.panels.cursor {
                Some(at) => (at as isize + step).clamp(0, (count - 1).max(0)),
                None if step > 0 => 0,
                None => count - 1,
            };
            self.panels.cursor = usize::try_from(next).ok();
            if let Some(at) = self.panels.cursor {
                self.panels.pop(kind).scroll.scroll_to_item(at);
            }
        }
        cx.notify();
    }

    fn confirm_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panels.pop(Kind::Agent).open {
            self.confirm_agent(window, cx);
        } else if let Some(kind) = [Kind::Mode, Kind::Workspace].into_iter().find(|k| self.panels.pop(*k).open) {
            if let Some(at) = self.panels.cursor {
                self.pick_menu_row(kind, at, window, cx);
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
                Kind::Mcp => self.mcp_panel(window, cx),
            };
            // The tween is the open panel's alone: one still closing would leave its own height in it for the next.
            let height = match kind {
                Kind::Agent | Kind::Library | Kind::Context | Kind::Mcp if self.panels.pop(kind).open => {
                    self.panels.height.value(height, window, cx)
                }
                _ => height,
            };
            let pop = self.panels.pop(kind);
            let anchor = pop.anchor.get();
            let bounds = popout::place(anchor, self.panels.composer.get(), window.viewport_size(), px(kind.width()), px(height));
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
