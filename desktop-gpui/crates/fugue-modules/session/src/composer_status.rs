//! The quiet row under the composer's box (FUG-606): on the left the workspace of a new session, the permission mode
//! and the MCP servers; on the right the quota warning, the model with its effort and the context ring. Each opens its
//! panel. A chip says only what needs saying; the rest is in its tooltip and accessible label. Drawing the row is what
//! asks the host for the usage and the servers: a session off screen is not asked.

use gpui::prelude::*;
use gpui::{canvas, div, App, Context, Div, Entity, Hsla, SharedString, Subscription, Window};
use gpui_component::h_flex;
use gpui_component::input::InputState;
use gpui_component::Disableable as _;
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{ComposerState, ComposerTarget, McpServer, McpState};
use ui_kit::{
    button_glyph, lucide, px, quiet_chip, ring, Level, Tokens, COMPOSER_BELOW_GAP, COMPOSER_PAD, ICON_MD, ICON_SM, TEXT_BODY, TEXT_SM,
};

use crate::composer::Composer;
use crate::composer_panels::Kind;

const QUOTA_TIP: &str = "This command runs several model calls in one session and can use a lot of your Antigravity (agy) quota.";

/// From these shares of the window on, the ring warns and shows the share, then alarms.
const RING_WARNING: u8 = 70;
const RING_DANGER: u8 = 85;
/// Under this width of the box (a narrow split) the mode and workspace chips are their icons and the effort is left out.
const NARROW_W: f32 = 420.0;
/// The widest a workspace's name is drawn.
const WORKSPACE_W: f32 = 200.0;

#[derive(Default)]
pub(crate) struct StatusUi {
    /// The MCP panel shows the sign-in instead of the list.
    pub(crate) signing_in: bool,
    /// The field for the callback address. It exists only while it is shown: its text carries an authorization code, so
    /// it is dropped (with its undo history) on submit and when the panel closes.
    pub(crate) callback: Option<(Entity<InputState>, Subscription)>,
}

impl StatusUi {
    pub(crate) fn is_composing(&self, cx: &App) -> bool {
        self.callback.as_ref().is_some_and(|(input, _)| input.read(cx).is_composing())
    }
}

#[derive(Clone, Copy, Default)]
struct Line {
    quota: bool,
    /// The context chip: the share used, or `None` inside when the read failed.
    context: Option<Option<u8>>,
    mcp: Option<Count>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Count {
    pub(crate) total: usize,
    pub(crate) connected: usize,
    pub(crate) connecting: usize,
    pub(crate) attention: usize,
}

pub(crate) fn count(servers: &[McpServer]) -> Count {
    let of = |states: &[McpState]| servers.iter().filter(|s| states.contains(&s.state)).count();
    Count {
        total: servers.len(),
        connected: of(&[McpState::Connected]),
        connecting: of(&[McpState::Connecting]),
        attention: of(&[McpState::NeedsAuth, McpState::Failed, McpState::Unknown]),
    }
}

/// "6 of 26 connected, 1 connecting, 2 need attention".
pub(crate) fn summary(c: Count) -> String {
    if c.total == 0 {
        return "No MCP servers configured".into();
    }
    let mut out = format!("{} of {} connected", c.connected, c.total);
    if c.connecting > 0 {
        out.push_str(&format!(", {} connecting", c.connecting));
    }
    if c.attention > 0 {
        out.push_str(&format!(", {} {} attention", c.attention, if c.attention == 1 { "needs" } else { "need" }));
    }
    out
}

/// Whether the permission mode needs no name: nothing waits to be confirmed, the vendor does not approve by itself, and
/// the mode is the vendor's default: no id (the host's "no mode") or the id `default` of the vendors that name it.
fn mode_is_default(id: &str, pending: bool, auto_approves: bool) -> bool {
    !pending && !auto_approves && matches!(id, "" | "default")
}

/// The share the ring shows in words and the level it warns with, from `RING_WARNING` on.
fn ring_level(percent: u8) -> Option<Level> {
    match percent {
        p if p >= RING_DANGER => Some(Level::Danger),
        p if p >= RING_WARNING => Some(Level::Warning),
        _ => None,
    }
}

struct Mode {
    label: String,
    enabled: bool,
    default: bool,
}

struct ChipData {
    model: String,
    effort: String,
    mode: Option<Mode>,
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
            let label = if d.mode_chip.label.is_empty() { "Mode".to_owned() } else { d.mode_chip.label.clone() };
            let default = mode_is_default(&d.choice.permission_mode, d.mode_chip.pending, d.mode_chip.auto_approves);
            let workspace = match (d.workspace_name.as_str(), d.folder_name.as_str()) {
                ("", "") => "Workspace".to_owned(),
                (workspace, "") => workspace.to_owned(),
                ("", folder) => folder.to_owned(),
                (workspace, folder) => format!("{workspace} / {folder}"),
            };
            let mode = Some(Mode { label, enabled: !busy, default });
            Some(ChipData { model, effort, mode, workspace: Some((workspace, !busy && d.usable_roots.len() > 1)) })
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
                let default = mode_is_default(&info.permission_mode, h.mode_chip.pending, h.mode_chip.auto_approves);
                Mode { label, enabled: !busy && !h.mode_chip.read_only, default }
            });
            Some(ChipData { model, effort, mode, workspace: None })
        }
        ComposerTarget::None => None,
    }
}

/// The words of a chip.
fn words(text: impl Into<SharedString>, color: Hsla) -> Div {
    div().min_w_0().truncate().text_size(px(TEXT_BODY)).text_color(color).child(text.into())
}

/// What stands inside a chip, in one line.
fn face() -> Div {
    h_flex().gap(px(5.0)).items_center().min_w_0()
}

impl Composer {
    /// A status panel just opened: what it shows is read again.
    pub(crate) fn opened_status(&mut self, kind: Kind, cx: &mut Context<Self>) {
        match kind {
            Kind::Context => self.store.update(cx, |store, cx| store.refresh_context_usage(cx)),
            Kind::Mcp => {
                self.status.signing_in = false;
                self.store.update(cx, |store, cx| store.refresh_mcp(cx));
            }
            _ => {}
        }
    }

    /// `el`, noting where it is drawn: its panel grows out of there.
    pub(crate) fn anchored_chip(&self, kind: Kind, el: impl IntoElement, cx: &mut Context<Self>) -> Div {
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

    fn line_now(&self, cx: &App) -> Line {
        let store = self.store.read(cx);
        let controls = store.controls();
        let (usage, mcp) = (controls.usage(), controls.mcp());
        Line {
            quota: store.quota_heavy(&self.input.read(cx).value()),
            context: usage.shown().then(|| usage.value.map(|u| u.percent)),
            mcp: mcp.shown().then(|| mcp.value.map(|list| count(list)).unwrap_or_default()),
        }
    }

    /// Asks for what the row shows, and closes a panel whose chip is gone.
    fn keep_status(&mut self, line: Line, window: &mut Window, cx: &mut Context<Self>) {
        if self.store.read(cx).controls().wants() {
            let store = self.store.clone();
            cx.defer(move |cx| store.update(cx, |store, cx| store.ensure_controls(cx)));
        }
        // What a panel was opened for is gone (the session stopped, the vault locked): the panel goes with it.
        let orphaned = (self.panel_open(Kind::Context) && line.context.is_none()) || (self.panel_open(Kind::Mcp) && line.mcp.is_none());
        if orphaned {
            self.close_panels(window, cx);
        }
        if !self.panel_open(Kind::Mcp) {
            self.status.callback = None;
            self.status.signing_in = false;
        }
    }

    fn mode_and_workspace(&self, data: ChipData, narrow: bool, cx: &mut Context<Self>) -> [Option<Div>; 2] {
        let muted = Tokens::of(cx).fg_muted;
        let mut chip = |kind: Kind, id: &'static str, icon, role: &str, label: String, enabled: bool, named: bool| {
            let open = self.panel_open(kind);
            let spoken = format!("{role}: {label}");
            let face = face().child(button_glyph(icon, ICON_MD, enabled, cx)).when(named, |el| el.child(words(label, muted)));
            let button = quiet_chip(id, spoken.clone(), open, cx)
                .min_w_0()
                .max_w(px(WORKSPACE_W))
                .child(face)
                .when(!open, |el| el.tooltip(spoken))
                .disabled(!enabled)
                .on_click(cx.listener(move |this, _, window, cx| this.toggle_panel(kind, window, cx)));
            // An icon alone never gives way; only names do.
            self.anchored_chip(kind, button, cx).when(!named, |el| el.flex_shrink_0())
        };
        let workspace = data.workspace.map(|(label, enabled)| {
            chip(Kind::Workspace, "composer-workspace", Lucide::FolderOpen, "Workspace and folder", label, enabled, !narrow)
        });
        let mode = data.mode.map(|m| {
            let named = !narrow && !m.default;
            chip(Kind::Mode, "composer-mode", Lucide::ShieldCheck, "Permission mode", m.label, m.enabled, named)
        });
        [workspace, mode]
    }

    fn mcp_chip(&self, c: Count, cx: &mut Context<Self>) -> Div {
        let t = Tokens::of(cx).clone();
        let open = self.panel_open(Kind::Mcp);
        let read = self.store.read(cx).controls().mcp().value.is_some();
        let spoken = if read { format!("MCP servers: {}", summary(c)) } else { "MCP servers: not read".to_owned() };
        let face = if c.attention > 0 {
            let warning = t.level(Level::Warning);
            face().child(lucide(Lucide::Plug, ICON_MD, cx).text_color(warning)).child(words(c.attention.to_string(), warning))
        } else {
            face().child(lucide(Lucide::Plug, ICON_MD, cx))
        };
        let button = quiet_chip("composer-mcp", spoken.clone(), open, cx)
            .child(face)
            .when(!open, |el| el.tooltip(spoken))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(Kind::Mcp, window, cx)));
        self.anchored_chip(Kind::Mcp, button, cx).flex_shrink_0()
    }

    fn model_chip(&self, model: String, effort: String, narrow: bool, cx: &mut Context<Self>) -> Div {
        let t = Tokens::of(cx).clone();
        let open = self.panel_open(Kind::Agent);
        let spoken = if effort.is_empty() { format!("Agent: {model}") } else { format!("Agent: {model}, effort {effort}") };
        let keys = if cfg!(target_os = "macos") { "⌘⇧M" } else { "Ctrl+Shift+M" };
        let tip = format!("{spoken} ({keys})");
        let shown = !effort.is_empty() && !narrow;
        let face = face().child(words(model, t.fg)).when(shown, |el| el.child(words(effort, t.fg_muted).flex_shrink_0()));
        let button = quiet_chip("composer-model", spoken, open, cx)
            .min_w_0()
            .max_w_full()
            .child(face)
            .when(!open, |el| el.tooltip(tip))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(Kind::Agent, window, cx)));
        self.anchored_chip(Kind::Agent, button, cx)
    }

    fn context_chip(&self, percent: Option<u8>, cx: &mut Context<Self>) -> Div {
        let t = Tokens::of(cx).clone();
        let open = self.panel_open(Kind::Context);
        let spoken = percent.map_or_else(|| "Context window: not read".to_owned(), |p| format!("Context window {p}% used"));
        let level = percent.and_then(ring_level);
        let color = level.map_or(t.status_info, |level| t.level(level));
        // A small share still draws an arc, so the ring does not read as empty.
        let arc = percent.map_or(0.0, |p| if p > 0 { f32::from(p.max(5)) } else { 0.0 });
        let face = face()
            .child(ring("composer-context-ring", arc, color, spoken.clone()))
            .children(percent.filter(|_| level.is_some()).map(|p| words(format!("{p}%"), color)));
        let button = quiet_chip("composer-context", spoken.clone(), open, cx)
            .child(face)
            .when(!open, |el| el.tooltip(spoken))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(Kind::Context, window, cx)));
        self.anchored_chip(Kind::Context, button, cx).flex_shrink_0()
    }

    fn quota_chip(&self, narrow: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let warning = Tokens::of(cx).level(Level::Warning);
        let face = face()
            .child(lucide(Lucide::TriangleAlert, ICON_SM, cx).text_color(warning))
            .when(!narrow, |el| el.child(div().text_size(px(TEXT_SM)).text_color(warning).child("Quota heavy")));
        quiet_chip("composer-quota", format!("Quota heavy. {QUOTA_TIP}"), false, cx).flex_shrink_0().child(face).tooltip(QUOTA_TIP)
    }

    /// The row under the box. `width` is the box's, in screen pixels.
    pub(crate) fn below_row(&mut self, width: gpui::Pixels, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let line = self.line_now(cx);
        self.keep_status(line, window, cx);
        let narrow = width > px(0.0) && width < px(NARROW_W);
        let mut data = chip_data(self.store.read(cx).state());
        let model = data.as_mut().map(|d| (std::mem::take(&mut d.model), std::mem::take(&mut d.effort)));
        let [workspace, mode] = data.map_or([None, None], |d| self.mode_and_workspace(d, narrow, cx));
        let mcp = line.mcp.map(|c| self.mcp_chip(c, cx));
        let quota = line.quota.then(|| self.quota_chip(narrow, cx));
        let model = model.map(|(model, effort)| self.model_chip(model, effort, narrow, cx));
        let context = line.context.map(|percent| self.context_chip(percent, cx));
        h_flex()
            .w_full()
            .items_center()
            .gap(px(2.0))
            .pt(px(COMPOSER_BELOW_GAP))
            .px(px(COMPOSER_PAD))
            .min_h(px(ui_kit::COMPOSER_BELOW_H))
            .children(workspace)
            .children(mode)
            .children(mcp)
            .child(div().flex_1())
            .children(quota)
            .children(model)
            .children(context)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_vendors_default_mode_goes_unnamed() {
        for id in ["", "default"] {
            assert!(mode_is_default(id, false, false), "{id:?}");
            assert!(!mode_is_default(id, true, false), "{id:?} waits for the vendor");
        }
        for id in ["plan", "acceptEdits", "accept-edits", "on-request/read-only", "on-request/workspace-write"] {
            assert!(!mode_is_default(id, false, false), "{id:?}");
        }
        assert!(!mode_is_default("default", false, true));
    }

    #[test]
    fn the_ring_names_its_share_from_seventy() {
        assert_eq!(ring_level(69), None);
        assert_eq!(ring_level(70), Some(Level::Warning));
        assert_eq!(ring_level(85), Some(Level::Danger));
    }

    #[test]
    fn the_summary_counts_each_state_once() {
        let server = |status| McpServer::new("s", status);
        let list = [server("connected"), server("pending"), server("needs-auth"), server("failed"), server("disabled")];
        assert_eq!(summary(count(&list)), "1 of 5 connected, 1 connecting, 2 need attention");
        assert_eq!(summary(count(&[server("odd")])), "0 of 1 connected, 1 needs attention");
        assert_eq!(summary(count(&[])), "No MCP servers configured");
    }
}
