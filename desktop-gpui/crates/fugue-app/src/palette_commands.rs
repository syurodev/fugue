//! The Command Palette's registry (FUG-431): every command is one row here (id, title, group, search words, shortcut
//! hint, the predicate that says whether it can run now, and the action), and each action is a call of the handler the
//! header buttons, the rail, the Arrange layout menu or a key already use. A command invents no behaviour.
//!
//! Vault Gate: while the app is gated (a real host whose vault is not known to be unlocked) the frame draws only the
//! gate and every handler below but the theme toggle and the text size refuses, so the palette lists only commands that work then. A
//! command the gate hides is `Hidden`: it is never listed, and `runnable` (which wants `Ready`) never returns it, so a
//! stale row cannot run it either.

use fugue_store::{Preset, SlotKind, Split};
use gpui::Context;
use gpui_kit_assets::IconName as Lucide;

use crate::frame::AppFrame;
use crate::modules::has_view;
use crate::shortcuts;
use crate::zoom::Zoom;

/// What the palette needs to know to decide which commands can run; read once per draw so the list and the reasons agree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Facts {
    /// The frame's own gate predicate (`AppFrame::gated`).
    pub(crate) gated: bool,
    /// A real host is followed (not the demo).
    pub(crate) live: bool,
    pub(crate) sidebar_open: bool,
    /// New session would do something: a draft is already open (it is focused) or some workspace can hold one.
    pub(crate) can_new_session: bool,
    pub(crate) can_split_right: bool,
    pub(crate) can_close: bool,
    pub(crate) can_maximize: bool,
    pub(crate) maximized: bool,
}

/// Whether a command can run now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Availability {
    Ready,
    /// Listed greyed, with this reason.
    Off(&'static str),
    /// Not listed at all.
    Hidden,
}

pub(crate) struct CommandSpec {
    pub(crate) id: &'static str,
    pub(crate) icon: Lucide,
    pub(crate) title: fn(&Facts) -> &'static str,
    pub(crate) group: &'static str,
    /// Words the search also matches (never shown).
    pub(crate) keywords: &'static str,
    /// The key that already does this, as text; `None` when there is none on this platform.
    pub(crate) shortcut: Option<&'static str>,
    pub(crate) enabled: fn(&Facts) -> Availability,
    pub(crate) run: fn(&mut AppFrame, &mut Context<AppFrame>),
}

/// True when the vault gate is not up. Every command but the theme toggle and the text size (which belong to the app,
/// not to the vault's data) needs this.
fn outside_gate(facts: &Facts) -> bool {
    !facts.gated
}

fn ready(facts: &Facts) -> Availability {
    if outside_gate(facts) {
        Availability::Ready
    } else {
        Availability::Hidden
    }
}

fn when(facts: &Facts, ok: bool, reason: &'static str) -> Availability {
    match (outside_gate(facts), ok) {
        (false, _) => Availability::Hidden,
        (true, true) => Availability::Ready,
        (true, false) => Availability::Off(reason),
    }
}

/// A module's command is listed once the module has a view.
fn module(facts: &Facts, kind: SlotKind) -> Availability {
    if has_view(kind) {
        ready(facts)
    } else {
        Availability::Hidden
    }
}

fn active(frame: &AppFrame) -> fugue_store::SlotId {
    frame.grid.active()
}

pub(crate) static COMMANDS: [CommandSpec; 22] = [
    CommandSpec {
        id: "new-session",
        icon: Lucide::Plus,
        title: |_| "New session",
        group: "Sessions",
        keywords: "create start draft chat",
        shortcut: None,
        enabled: |f| when(f, f.can_new_session, "No workspace to start a session in"),
        run: |frame, cx| frame.new_session(cx),
    },
    CommandSpec {
        id: "split-right",
        icon: Lucide::Columns2,
        title: |_| "Split right",
        group: "Layout",
        keywords: "column slot pane",
        shortcut: None,
        enabled: |f| when(f, f.can_split_right, "No room to split right"),
        run: |frame, cx| {
            frame.split_slot(active(frame), Split::Right, cx);
        },
    },
    CommandSpec {
        id: "close-slot",
        icon: Lucide::X,
        title: |_| "Close slot",
        group: "Layout",
        keywords: "remove pane",
        shortcut: None,
        enabled: |f| when(f, f.can_close, "The only slot is already empty"),
        run: |frame, cx| frame.close_slot(active(frame), cx),
    },
    CommandSpec {
        id: "toggle-maximize",
        icon: Lucide::Maximize2,
        title: |f| if f.maximized { "Restore slot" } else { "Maximize slot" },
        group: "Layout",
        keywords: "fullscreen zoom expand",
        shortcut: Some(shortcuts::MAXIMIZE.hint),
        enabled: |f| when(f, f.can_maximize, "Needs more than one slot"),
        run: |frame, cx| frame.toggle_maximize(active(frame), cx),
    },
    CommandSpec {
        id: "layout-1up",
        icon: Lucide::Square,
        title: |_| "Layout: 1-up",
        group: "Layout",
        keywords: "arrange preset single",
        shortcut: None,
        enabled: ready,
        run: |frame, cx| {
            frame.apply_preset(Preset::OneUp, cx);
        },
    },
    CommandSpec {
        id: "layout-2up",
        icon: Lucide::Columns2,
        title: |_| "Layout: 2-up",
        group: "Layout",
        keywords: "arrange preset two columns",
        shortcut: None,
        enabled: ready,
        run: |frame, cx| {
            frame.apply_preset(Preset::TwoUp, cx);
        },
    },
    CommandSpec {
        id: "layout-2x2",
        icon: Lucide::Grid2x2,
        title: |_| "Layout: 2\u{00d7}2",
        group: "Layout",
        keywords: "arrange preset grid four 2x2",
        shortcut: None,
        enabled: ready,
        run: |frame, cx| {
            frame.apply_preset(Preset::TwoByTwo, cx);
        },
    },
    CommandSpec {
        id: "toggle-sidebar",
        icon: Lucide::PanelLeft,
        title: |f| if f.sidebar_open { "Hide sidebar" } else { "Show sidebar" },
        group: "View",
        keywords: "workspaces panel",
        shortcut: shortcuts::SIDEBAR_HINT,
        enabled: ready,
        run: |frame, cx| frame.toggle_sidebar(cx),
    },
    CommandSpec {
        id: "open-inbox",
        icon: Lucide::Inbox,
        title: |_| "Open Inbox",
        group: "Go to",
        keywords: "approvals questions pending",
        shortcut: None,
        enabled: ready,
        run: |frame, cx| frame.open_kind(SlotKind::Inbox, cx),
    },
    CommandSpec {
        id: "open-accounts",
        icon: Lucide::CircleUser,
        title: |_| "Open Accounts",
        group: "Go to",
        keywords: "quota vendors sign in",
        shortcut: None,
        enabled: ready,
        run: |frame, cx| frame.open_kind(SlotKind::Accounts, cx),
    },
    CommandSpec {
        id: "open-vault",
        icon: Lucide::KeyRound,
        title: |_| "Open Vault",
        group: "Go to",
        keywords: "secrets keys",
        shortcut: None,
        enabled: ready,
        run: |frame, cx| frame.open_kind(SlotKind::Vault, cx),
    },
    CommandSpec {
        id: "open-tasks",
        icon: Lucide::ListTodo,
        title: |_| "Open Tasks",
        group: "Go to",
        keywords: "work items issues",
        shortcut: None,
        enabled: |f| module(f, SlotKind::Workitems),
        run: |frame, cx| frame.rail_pressed(SlotKind::Workitems, cx),
    },
    CommandSpec {
        id: "open-teams",
        icon: Lucide::Users,
        title: |_| "Open Teams",
        group: "Go to",
        keywords: "team board agents",
        shortcut: None,
        enabled: |f| module(f, SlotKind::Tasks),
        run: |frame, cx| frame.rail_pressed(SlotKind::Tasks, cx),
    },
    CommandSpec {
        id: "open-ssh",
        icon: Lucide::Server,
        title: |_| "Open SSH configurations",
        group: "Go to",
        keywords: "servers",
        shortcut: None,
        enabled: |f| module(f, SlotKind::Ssh),
        run: |frame, cx| frame.rail_pressed(SlotKind::Ssh, cx),
    },
    CommandSpec {
        id: "open-database",
        icon: Lucide::Database,
        title: |_| "Open Database",
        group: "Go to",
        keywords: "sql tables connections",
        shortcut: None,
        enabled: |f| module(f, SlotKind::Database),
        run: |frame, cx| frame.rail_pressed(SlotKind::Database, cx),
    },
    CommandSpec {
        id: "open-api",
        icon: Lucide::Globe,
        title: |_| "Open API client",
        group: "Go to",
        keywords: "http requests",
        shortcut: None,
        enabled: |f| module(f, SlotKind::Api),
        run: |frame, cx| frame.rail_pressed(SlotKind::Api, cx),
    },
    CommandSpec {
        id: "open-argocd",
        icon: Lucide::Ship,
        title: |_| "Open ArgoCD",
        group: "Go to",
        keywords: "deployments clusters",
        shortcut: None,
        enabled: |f| module(f, SlotKind::ArgoCd),
        run: |frame, cx| frame.rail_pressed(SlotKind::ArgoCd, cx),
    },
    CommandSpec {
        id: "open-settings",
        icon: Lucide::Settings,
        title: |_| "Open Settings",
        group: "Go to",
        keywords: "preferences configuration",
        shortcut: Some(shortcuts::SETTINGS.hint),
        enabled: |f| when(f, f.live, "Needs a connected host"),
        run: |_, cx| crate::settings_window::open_settings(cx),
    },
    CommandSpec {
        id: "toggle-theme",
        icon: Lucide::SunMoon,
        title: |_| "Toggle light/dark theme",
        group: "View",
        keywords: "appearance dark light mode",
        shortcut: Some(shortcuts::THEME.hint),
        enabled: |_| Availability::Ready,
        run: |_, cx| crate::theme::toggle(cx),
    },
    CommandSpec {
        id: "zoom-in",
        icon: Lucide::ZoomIn,
        title: |_| "Zoom in",
        group: "View",
        keywords: "zoom text size font scale bigger smaller",
        shortcut: Some(shortcuts::ZOOM_IN.hint),
        enabled: |_| Availability::Ready,
        run: |frame, cx| crate::zoom::apply(Zoom::In, &frame.store, cx),
    },
    CommandSpec {
        id: "zoom-out",
        icon: Lucide::ZoomOut,
        title: |_| "Zoom out",
        group: "View",
        keywords: "zoom text size font scale bigger smaller",
        shortcut: Some(shortcuts::ZOOM_OUT.hint),
        enabled: |_| Availability::Ready,
        run: |frame, cx| crate::zoom::apply(Zoom::Out, &frame.store, cx),
    },
    CommandSpec {
        id: "actual-size",
        icon: Lucide::Search,
        title: |_| "Actual size",
        group: "View",
        keywords: "zoom text size font scale bigger smaller",
        shortcut: Some(shortcuts::ACTUAL_SIZE.hint),
        enabled: |_| Availability::Ready,
        run: |frame, cx| crate::zoom::apply(Zoom::Reset, &frame.store, cx),
    },
];

/// The commands to list now, in registry order, with their title and availability; `Hidden` ones are left out.
pub(crate) fn listed(facts: &Facts) -> Vec<(&'static CommandSpec, &'static str, Availability)> {
    COMMANDS
        .iter()
        .filter_map(|spec| match (spec.enabled)(facts) {
            Availability::Hidden => None,
            availability => Some((spec, (spec.title)(facts), availability)),
        })
        .collect()
}

/// The command with this id, if it is listed and can run with these facts (a stale row never runs what the frame has
/// since refused).
pub(crate) fn runnable(id: &str, facts: &Facts) -> Option<&'static CommandSpec> {
    COMMANDS.iter().find(|spec| spec.id == id && (spec.enabled)(facts) == Availability::Ready)
}

#[cfg(test)]
#[path = "palette_commands_tests.rs"]
mod tests;
