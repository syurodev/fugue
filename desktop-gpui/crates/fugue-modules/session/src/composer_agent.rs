//! The agent panel (FUG-578): search, the vendor tabs, the vendor's models as the host lists them, "Custom model…", and the
//! effort level pinned at the bottom. It stays open after a pick. The values and what may be picked are the host's.

use gpui::prelude::*;
use gpui::{div, Context, Div, Window};
use gpui_component::v_flex;

use fugue_store::{ComposerTarget, EffortLevel, ModelGroup, VendorKind};
use ui_kit::{
    option_row, px, search_input, sliding_segments, text_input, ControlSize, Segment, Tokens, CONTROL_H, ROW_H, SEGMENT_H, SEGMENT_INSET,
    TEXT_CAPTION,
};

use crate::agent_rows::{items, step, Item, Listing, LABEL_H};
use crate::composer::Composer;
use crate::composer_menus::PANEL_PAD;

const GAP: f32 = 6.0;
const TRACK_H: f32 = SEGMENT_H + 2.0 * SEGMENT_INSET;
/// The divider and its margins, and the one line that explains the level.
const RULE_H: f32 = 13.0;
const WHY_H: f32 = 36.0;
/// The list never shrinks under this: in a very short window the panel clips instead.
const MIN_LIST_H: f32 = 2.0 * ROW_H;

struct Effort {
    levels: Vec<EffortLevel>,
    selected: String,
    /// Why the level cannot be changed (the host's words).
    off: Option<String>,
    /// The host's line about a change, such as that it applies from the next turn.
    note: String,
}

struct Agent {
    session: bool,
    vendor: Option<VendorKind>,
    groups: Vec<ModelGroup>,
    recent: Vec<String>,
    effort: Option<Effort>,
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
                    note: String::new(),
                });
                Agent { session: false, vendor: d.choice.vendor, groups: d.groups.clone(), recent: d.recent_models.clone(), effort }
            }
            ComposerTarget::Session(_) => {
                let (Some(host), Some(info)) = (st.host(), st.info()) else { return Agent::empty(true) };
                let chip = &host.effort_chip;
                let effort = (!host.effort_options.is_empty()).then(|| Effort {
                    levels: host.effort_options.clone(),
                    selected: info.effort.clone(),
                    off: chip.read_only.then(|| chip.tooltip.clone()),
                    note: if chip.read_only || st.working() { chip.tooltip.clone() } else { String::new() },
                });
                let groups = st.models().map(|d| d.groups.clone()).unwrap_or_default();
                Agent { session: true, vendor: info.vendor, groups, recent: Vec::new(), effort }
            }
            ComposerTarget::None => Agent::empty(false),
        }
    }

    /// The rows under the vendor tab in view.
    fn agent_items(&self, agent: &Agent, cx: &gpui::App) -> Vec<Item> {
        let tab = self.panels.tab.or(agent.vendor);
        let group = agent.groups.iter().find(|g| Some(g.vendor) == tab).or_else(|| agent.groups.first());
        let recent: &[String] = if tab == agent.vendor { &agent.recent } else { &[] };
        let query = self.panels.search.read(cx).value().to_string();
        items(&Listing { group, recent, query: &query, editing_custom: self.panels.editing_custom }, |r| r.checked)
    }

    pub(crate) fn move_agent_cursor(&mut self, by: isize, cx: &mut Context<Self>) {
        let agent = self.agent(cx);
        let list = self.agent_items(&agent, cx);
        self.panels.cursor = step(&list, self.panels.cursor, by);
        if let Some(at) = self.panels.cursor {
            self.panels.scroll.scroll_to_item(at);
        }
    }

    /// Enter in the search field: the row under the arrows, or the first match of what was typed.
    pub(crate) fn confirm_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let agent = self.agent(cx);
        let list = self.agent_items(&agent, cx);
        let typed = !self.panels.search.read(cx).value().trim().is_empty();
        let at = self.panels.cursor.or_else(|| if typed { step(&list, None, 1) } else { None });
        match at.and_then(|at| list.get(at)) {
            Some(Item::Model { id, enabled: true, .. }) => self.pick_agent_model(id.clone(), cx),
            Some(Item::Custom { editing: false }) => self.edit_custom(window, cx),
            _ => {}
        }
    }

    fn pick_agent_model(&mut self, id: String, cx: &mut Context<Self>) {
        let agent = self.agent(cx);
        let tab = self.panels.tab.or(agent.vendor);
        self.store.update(cx, |s, cx| match tab {
            Some(vendor) if !agent.session => s.pick_model(vendor, &id, cx),
            _ => s.set_model(&id, cx),
        });
        cx.notify();
    }

    fn edit_custom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panels.editing_custom = true;
        self.panels.cursor = None;
        let custom = self.panels.custom.clone();
        custom.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn submit_custom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.panels.custom.read(cx).value().trim().to_owned();
        let agent = self.agent(cx);
        if let (false, Some(vendor)) = (id.is_empty(), self.panels.tab.or(agent.vendor)) {
            self.store.update(cx, |s, cx| if agent.session { s.set_custom_model(&id, cx) } else { s.pick_model(vendor, &id, cx) });
        }
        self.panels.editing_custom = false;
        let search = self.panels.search.clone();
        search.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn pick_tab(&mut self, vendor: VendorKind, cx: &mut Context<Self>) {
        self.panels.tab = Some(vendor);
        self.panels.cursor = None;
        self.panels.editing_custom = false;
        cx.notify();
    }

    /// The panel's natural height, and its content laid out at whatever height it gets: only the list gives way.
    pub(crate) fn agent_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> (f32, Div) {
        let agent = self.agent(cx);
        let list = self.agent_items(&agent, cx);
        let t = Tokens::of(cx).clone();
        let tab = self.panels.tab.or(agent.vendor);
        let list_h: f32 = list.iter().map(Item::height).sum();
        let tabs_h = if agent.groups.is_empty() { 0.0 } else { TRACK_H + GAP };
        let effort_h = if agent.effort.is_some() { RULE_H + LABEL_H + TRACK_H + WHY_H } else { 0.0 };
        let fixed = 2.0 * PANEL_PAD + CONTROL_H + GAP + tabs_h + effort_h + 2.0;
        let natural = fixed + list_h;

        let tabs = (!agent.groups.is_empty()).then(|| {
            let selected = agent.groups.iter().position(|g| Some(g.vendor) == tab);
            let thumb = self.panels.vendor_thumb.value(selected.unwrap_or(0) as f32, window, cx);
            let segments = agent
                .groups
                .iter()
                .map(|g| Segment {
                    label: g.title.clone().into(),
                    off: (agent.session && Some(g.vendor) != agent.vendor).then(|| "A running session keeps its vendor".into()),
                })
                .collect();
            let vendors: Vec<VendorKind> = agent.groups.iter().map(|g| g.vendor).collect();
            let this = cx.weak_entity();
            let pick = move |ix: usize, _: &mut Window, cx: &mut gpui::App| {
                if let Some(vendor) = vendors.get(ix).copied() {
                    this.update(cx, |this, cx| this.pick_tab(vendor, cx)).ok();
                }
            };
            div().mb(px(GAP)).child(sliding_segments("composer-vendor", segments, selected, thumb, pick, cx))
        });

        let cursor = self.panels.cursor;
        let custom = self.panels.custom.clone();
        let rows: Vec<gpui::AnyElement> = list
            .into_iter()
            .enumerate()
            .map(|(at, item)| {
                let height = item.height();
                let line = div().w_full().h(px(height)).flex_shrink_0();
                let words = |text: gpui::SharedString, color: gpui::Hsla| {
                    line_at(height).px_2().text_size(px(TEXT_CAPTION)).text_color(color).child(div().truncate().child(text))
                };
                match item {
                    Item::Label(label) => words(label.into(), t.fg_muted).into_any_element(),
                    Item::Reason(reason) => words(reason.into(), t.fg_subtle).into_any_element(),
                    Item::Empty => words("No model matches.".into(), t.fg_muted).into_any_element(),
                    Item::Model { id, label, sub, checked, enabled, .. } => line
                        .child(
                            option_row(("composer-model-row", at), label, sub, checked, cursor == Some(at), enabled, cx)
                                .on_click(cx.listener(move |this, _, _, cx| this.pick_agent_model(id.clone(), cx))),
                        )
                        .into_any_element(),
                    Item::Custom { editing: false } => line
                        .child(
                            option_row("composer-custom", "Custom model…", "", false, cursor == Some(at), true, cx)
                                .on_click(cx.listener(|this, _, window, cx| this.edit_custom(window, cx))),
                        )
                        .into_any_element(),
                    Item::Custom { editing: true } => line.py(px(2.0)).child(text_input(&custom, ControlSize::Default)).into_any_element(),
                }
            })
            .collect();
        let list_box = v_flex()
            .id("composer-model-list")
            .flex_1()
            .min_h(px(MIN_LIST_H.min(list_h)))
            .overflow_y_scroll()
            .track_scroll(&self.panels.scroll)
            .children(rows);

        let effort = agent.effort.map(|e| self.effort_section(e, window, cx));
        let content = v_flex()
            .size_full()
            .p(px(PANEL_PAD))
            .child(div().flex_shrink_0().mb(px(GAP)).child(search_input(&self.panels.search, ControlSize::Default, cx)))
            .children(tabs.map(|el| el.flex_shrink_0()))
            .child(list_box)
            .children(effort);
        (natural, div().flex().flex_col().child(content))
    }

    fn effort_section(&mut self, effort: Effort, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let t = Tokens::of(cx).clone();
        let selected = effort.levels.iter().position(|l| l.id == effort.selected);
        let thumb = self.panels.effort_thumb.value(selected.unwrap_or(0) as f32, window, cx);
        let segments =
            effort.levels.iter().map(|l| Segment { label: l.label.clone().into(), off: effort.off.clone().map(Into::into) }).collect();
        let ids: Vec<String> = effort.levels.iter().map(|l| l.id.clone()).collect();
        let this = cx.weak_entity();
        let pick = move |ix: usize, _: &mut Window, cx: &mut gpui::App| {
            if let Some(id) = ids.get(ix) {
                this.update(cx, |this, cx| this.pick_effort(id, cx)).ok();
            }
        };
        let why = if effort.off.is_some() {
            effort.note
        } else if effort.note.is_empty() {
            explain(&effort.selected).to_owned()
        } else {
            format!("{} {}.", explain(&effort.selected), effort.note)
        };
        v_flex()
            .flex_shrink_0()
            .child(div().my(px(6.0)).h(px(1.0)).bg(t.border_subtle))
            .child(line_at(LABEL_H).px_2().text_size(px(TEXT_CAPTION)).text_color(t.fg_muted).child("Effort"))
            .child(sliding_segments("composer-effort", segments, selected, thumb, pick, cx))
            .child(div().h(px(WHY_H)).px_2().pt_1().overflow_hidden().text_size(px(TEXT_CAPTION)).text_color(t.fg_muted).child(why))
    }

    fn pick_effort(&mut self, id: &str, cx: &mut Context<Self>) {
        let draft = matches!(self.store.read(cx).state().target(), ComposerTarget::Draft(_));
        self.store.update(cx, |s, cx| if draft { s.pick_effort(id, cx) } else { s.set_effort(id, cx) });
        cx.notify();
    }
}

fn line_at(height: f32) -> Div {
    div().h(px(height)).w_full().flex_shrink_0().flex().flex_col().justify_center()
}

impl Agent {
    fn empty(session: bool) -> Self {
        Self { session, vendor: None, groups: Vec::new(), recent: Vec::new(), effort: None }
    }
}
