//! The model panel (FUG-578, FUG-607): the vendor tabs, the vendor's models as the host lists them, "More models" with
//! the custom model, and the effort slider pinned at the bottom (`composer_effort.rs`). Typing filters. It stays open
//! after a pick. The values and what may be picked are the host's.

use std::rc::Rc;

use gpui::{Context, Window};

use fugue_store::{ComposerTarget, EffortLevel, ModelGroup, VendorKind};

use crate::agent_rows::{self, items, step, Item, Listing};
use crate::composer::Composer;
use crate::composer_panels::Kind;

pub(crate) struct Effort {
    pub(crate) levels: Vec<EffortLevel>,
    pub(crate) selected: String,
    /// Why the level cannot be changed (the host's words).
    pub(crate) off: Option<String>,
    /// A write of the session is in flight: another one would be dropped, so nothing can be picked until it answers.
    pub(crate) busy: bool,
    /// The host's line about a change, such as that it applies from the next turn.
    pub(crate) note: String,
}

pub(crate) struct Agent {
    pub(crate) session: bool,
    pub(crate) busy: bool,
    pub(crate) vendor: Option<VendorKind>,
    pub(crate) groups: Vec<ModelGroup>,
    pub(crate) effort: Option<Effort>,
}

/// What the panel draws, kept until the host's values, the tab or the filter change.
pub(crate) struct AgentView {
    pub(crate) agent: Agent,
    pub(crate) list: Vec<Item>,
}

impl Composer {
    fn agent(&self, cx: &gpui::App) -> Agent {
        let st = self.store.read(cx).state();
        match st.target() {
            ComposerTarget::Draft(_) => {
                let Some(d) = st.draft() else { return Agent::empty(false) };
                let effort = (d.effort_supported && !d.effort_options.is_empty()).then(|| Effort {
                    levels: d.effort_options.clone(),
                    selected: d.choice.effort.clone(),
                    off: None,
                    busy: false,
                    note: String::new(),
                });
                Agent { session: false, busy: false, vendor: d.choice.vendor, groups: d.groups.clone(), effort }
            }
            ComposerTarget::Session(_) => {
                let (Some(host), Some(info)) = (st.host(), st.info()) else { return Agent::empty(true) };
                let chip = &host.effort_chip;
                let effort = (!host.effort_options.is_empty()).then(|| Effort {
                    levels: host.effort_options.clone(),
                    selected: info.effort.clone(),
                    off: chip.read_only.then(|| chip.tooltip.clone()),
                    busy: st.busy(),
                    note: if chip.read_only || st.working() { chip.tooltip.clone() } else { String::new() },
                });
                let groups = st.models().map(|d| d.groups.clone()).unwrap_or_default();
                Agent { session: true, busy: st.busy(), vendor: info.vendor, groups, effort }
            }
            ComposerTarget::None => Agent::empty(false),
        }
    }

    /// The vendor tab in view.
    pub(crate) fn agent_tab(&self, agent: &Agent) -> Option<VendorKind> {
        self.panels.tab.or(agent.vendor)
    }

    pub(crate) fn agent_view(&mut self, cx: &gpui::App) -> Rc<AgentView> {
        if let Some(view) = &self.panels.agent_view {
            return view.clone();
        }
        let mut agent = self.agent(cx);
        let tab = self.agent_tab(&agent);
        let group = agent.groups.iter().find(|g| Some(g.vendor) == tab).or_else(|| agent.groups.first());
        let nothing = group.is_some_and(agent_rows::offers_nothing);
        let query = self.panels.search.read(cx).value().to_string();
        let listing = Listing { group, query: &query, more_open: self.panels.more_open, editing_custom: self.panels.editing_custom };
        let mut list = items(&listing);
        if agent.busy {
            for item in &mut list {
                if let Item::Model { enabled, .. } = item {
                    *enabled = false;
                }
            }
        }
        // The effort belongs to the model in use: a tab that offers no model does not show it.
        if nothing {
            agent.effort = None;
        }
        let view = Rc::new(AgentView { agent, list });
        self.panels.agent_view = Some(view.clone());
        view
    }

    /// Where the arrows start when the keyboard opened the panel: the model in use.
    pub(crate) fn agent_checked(&mut self, cx: &gpui::App) -> Option<usize> {
        agent_rows::checked(&self.agent_view(cx).list)
    }

    pub(crate) fn move_agent_cursor(&mut self, by: isize, cx: &mut Context<Self>) {
        let view = self.agent_view(cx);
        self.panels.cursor = step(&view.list, self.panels.cursor, by);
        if let Some(at) = self.panels.cursor {
            self.panels.scroll.scroll_to_item(at);
        }
    }

    /// Enter in the filter: the row under the arrows, or the first match of what was typed.
    pub(crate) fn confirm_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let search = self.panels.search.read(cx);
        // Enter that commits a composition is the input method's.
        if search.is_composing() {
            return;
        }
        let typed = !search.value().trim().is_empty();
        let view = self.agent_view(cx);
        let at = self.panels.cursor.or_else(|| if typed { step(&view.list, None, 1) } else { None });
        match at.and_then(|at| view.list.get(at)) {
            Some(Item::Model { id, enabled: true, .. }) => self.pick_agent_model(id.clone(), cx),
            Some(Item::More { open }) => self.show_more(!open, cx),
            Some(Item::Custom { editing: false }) => self.edit_custom(window, cx),
            _ => {}
        }
    }

    pub(crate) fn show_more(&mut self, open: bool, cx: &mut Context<Self>) {
        if !self.panel_open(Kind::Agent) {
            return;
        }
        self.panels.more_open = Some(open);
        self.panels.editing_custom = false;
        self.panels.agent_view = None;
        cx.notify();
    }

    pub(crate) fn pick_agent_model(&mut self, id: String, cx: &mut Context<Self>) {
        if !self.panel_open(Kind::Agent) {
            return;
        }
        let view = self.agent_view(cx);
        let tab = self.agent_tab(&view.agent);
        self.store.update(cx, |s, cx| match tab {
            Some(vendor) if !view.agent.session => s.pick_model(vendor, &id, cx),
            _ => s.set_model(&id, cx),
        });
        cx.notify();
    }

    pub(crate) fn edit_custom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.panel_open(Kind::Agent) {
            return;
        }
        self.panels.editing_custom = true;
        self.panels.agent_view = None;
        self.panels.cursor = None;
        let custom = self.panels.custom.clone();
        custom.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn submit_custom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.panels.custom.read(cx);
        if input.is_composing() {
            return;
        }
        let id = input.value().trim().to_owned();
        let view = self.agent_view(cx);
        // The field stays, with what was typed, until the write before it has answered.
        if !self.panel_open(Kind::Agent) || view.agent.busy {
            return;
        }
        if let (false, Some(vendor)) = (id.is_empty(), self.agent_tab(&view.agent)) {
            self.store.update(cx, |s, cx| if view.agent.session { s.set_custom_model(&id, cx) } else { s.pick_model(vendor, &id, cx) });
        }
        self.panels.editing_custom = false;
        self.panels.agent_view = None;
        let search = self.panels.search.clone();
        search.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    pub(crate) fn pick_tab(&mut self, vendor: VendorKind, cx: &mut Context<Self>) {
        if !self.panel_open(Kind::Agent) {
            return;
        }
        self.panels.tab = Some(vendor);
        self.panels.cursor = None;
        self.panels.editing_custom = false;
        self.panels.more_open = None;
        self.panels.agent_view = None;
        cx.notify();
    }
}

impl Agent {
    fn empty(session: bool) -> Self {
        Self { session, busy: false, vendor: None, groups: Vec::new(), effort: None }
    }
}
