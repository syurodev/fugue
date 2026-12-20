//! The Command Palette's registry (FUG-431): every command is one row here (id, title, group, search words, shortcut
//! hint, the predicate that says whether it can run now, and the action), and each action is a call of the handler the
//! header buttons, the rail, the Arrange layout menu or a key already use. A command invents no behaviour.
//!
//! Vault Gate: while the app is gated (a real host whose vault is not known to be unlocked) the frame draws only the
//! gate and every handler below but the theme toggle refuses, so the palette lists only commands that work then.

use fugue_store::{Preset, SlotKind, Split};
use gpui::Context;
use gpui_kit_assets::IconName as Lucide;

use crate::frame::AppFrame;

/// What the palette needs to know to decide which commands can run; read once per draw so the list and the reasons agree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Facts {
    /// The frame's own gate predicate (`AppFrame::gated`).
    pub(crate) gated: bool,
    /// A real host is followed (not the demo).
    pub(crate) live: bool,
    pub(crate) sidebar_open: bool,
    /// Some workspace is known to hold a new session.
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

/// The only command that works behind the gate: the theme belongs to the app, not to the vault's data.
fn works_locked(facts: &Facts) -> bool {
    !facts.gated
}

fn ready(facts: &Facts) -> Availability {
    if works_locked(facts) {
        Availability::Ready
    } else {
        Availability::Hidden
    }
}

fn when(facts: &Facts, ok: bool, reason: &'static str) -> Availability {
    match (works_locked(facts), ok) {
        (false, _) => Availability::Hidden,
        (true, true) => Availability::Ready,
        (true, false) => Availability::Off(reason),
    }
}

const fn mac(mac: &'static str, other: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        mac
    } else {
        other
    }
}

fn active(frame: &AppFrame) -> fugue_store::SlotId {
    frame.grid.active()
}

pub(crate) static COMMANDS: [CommandSpec; 13] = [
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
        run: |frame, cx| frame.split_slot(active(frame), Split::Right, cx),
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
        shortcut: Some(mac("\u{21e7}\u{2318}\u{21a9}", "Ctrl+Shift+Enter")),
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
        run: |frame, cx| frame.apply_preset(Preset::OneUp, cx),
    },
    CommandSpec {
        id: "layout-2up",
        icon: Lucide::Columns2,
        title: |_| "Layout: 2-up",
        group: "Layout",
        keywords: "arrange preset two columns",
        shortcut: None,
        enabled: ready,
        run: |frame, cx| frame.apply_preset(Preset::TwoUp, cx),
    },
    CommandSpec {
        id: "layout-2x2",
        icon: Lucide::Grid2x2,
        title: |_| "Layout: 2\u{00d7}2",
        group: "Layout",
        keywords: "arrange preset grid four 2x2",
        shortcut: None,
        enabled: ready,
        run: |frame, cx| frame.apply_preset(Preset::TwoByTwo, cx),
    },
    CommandSpec {
        id: "toggle-sidebar",
        icon: Lucide::PanelLeft,
        title: |f| if f.sidebar_open { "Hide sidebar" } else { "Show sidebar" },
        group: "View",
        keywords: "workspaces panel",
        shortcut: if cfg!(target_os = "macos") { Some("\u{2318}B") } else { None },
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
        id: "open-settings",
        icon: Lucide::Settings,
        title: |_| "Open Settings",
        group: "Go to",
        keywords: "preferences configuration",
        shortcut: Some(mac("\u{2318},", "Ctrl+,")),
        enabled: |f| when(f, f.live, "Needs a connected host"),
        run: |_, cx| crate::settings_window::open_settings(cx),
    },
    CommandSpec {
        id: "toggle-theme",
        icon: Lucide::SunMoon,
        title: |_| "Toggle light/dark theme",
        group: "View",
        keywords: "appearance dark light mode",
        shortcut: Some(mac("\u{21e7}\u{2318}L", "Ctrl+Shift+L")),
        enabled: |_| Availability::Ready,
        run: |_, cx| crate::theme::toggle(cx),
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
