//! The app's chords in one place: the GPUI binding string (what `bind_keys` takes) and the hint text the Command Palette
//! shows beside the command, so a binding and its hint cannot drift apart. `Cmd` on macOS, `Ctrl` elsewhere.

/// One chord.
#[derive(Clone, Copy)]
pub(crate) struct Chord {
    pub(crate) keys: &'static str,
    pub(crate) hint: &'static str,
}

const fn chord(mac: Chord, other: Chord) -> Chord {
    if cfg!(target_os = "macos") {
        mac
    } else {
        other
    }
}

pub(crate) const COMMAND_PALETTE: Chord = chord(Chord { keys: "cmd-k", hint: "\u{2318}K" }, Chord { keys: "ctrl-k", hint: "Ctrl+K" });
pub(crate) const QUICK_OPEN: Chord = chord(Chord { keys: "cmd-p", hint: "\u{2318}P" }, Chord { keys: "ctrl-p", hint: "Ctrl+P" });
pub(crate) const OPEN_BESIDE: Chord =
    chord(Chord { keys: "cmd-enter", hint: "\u{2318}\u{21b5}" }, Chord { keys: "ctrl-enter", hint: "Ctrl+Enter" });
pub(crate) const MAXIMIZE: Chord = chord(
    Chord { keys: "cmd-shift-enter", hint: "\u{21e7}\u{2318}\u{21a9}" },
    Chord { keys: "ctrl-shift-enter", hint: "Ctrl+Shift+Enter" },
);
pub(crate) const NEW_WINDOW: Chord = chord(Chord { keys: "cmd-n", hint: "\u{2318}N" }, Chord { keys: "ctrl-n", hint: "Ctrl+N" });
pub(crate) const SETTINGS: Chord = chord(Chord { keys: "cmd-,", hint: "\u{2318}," }, Chord { keys: "ctrl-,", hint: "Ctrl+," });
pub(crate) const THEME: Chord =
    chord(Chord { keys: "cmd-shift-l", hint: "\u{21e7}\u{2318}L" }, Chord { keys: "ctrl-shift-l", hint: "Ctrl+Shift+L" });
/// The composer's agent panel (FUG-578); Cmd+M minimises on macOS, hence the Shift.
pub(crate) const AGENT_PANEL: Chord =
    chord(Chord { keys: "cmd-shift-m", hint: "\u{21e7}\u{2318}M" }, Chord { keys: "ctrl-shift-m", hint: "Ctrl+Shift+M" });
/// Text size (FUG-572). `+` is typed as `=` with Shift on most layouts, so every spelling of it zooms in.
pub(crate) const ZOOM_IN: Chord = chord(Chord { keys: "cmd-=", hint: "\u{2318}+" }, Chord { keys: "ctrl-=", hint: "Ctrl++" });
pub(crate) const ZOOM_IN_ALSO: [&str; 3] =
    if cfg!(target_os = "macos") { ["cmd-+", "cmd-shift-=", "cmd-shift-+"] } else { ["ctrl-+", "ctrl-shift-=", "ctrl-shift-+"] };
pub(crate) const ZOOM_OUT: Chord = chord(Chord { keys: "cmd--", hint: "\u{2318}\u{2212}" }, Chord { keys: "ctrl--", hint: "Ctrl+-" });
pub(crate) const ACTUAL_SIZE: Chord = chord(Chord { keys: "cmd-0", hint: "\u{2318}0" }, Chord { keys: "ctrl-0", hint: "Ctrl+0" });
/// The View menu's Toggle Sidebar; there is no key for it outside macOS (empty there).
pub(crate) const SIDEBAR: Chord = chord(Chord { keys: "cmd-b", hint: "\u{2318}B" }, Chord { keys: "", hint: "" });
/// `SIDEBAR`'s hint, `None` where it has no key.
pub(crate) const SIDEBAR_HINT: Option<&str> = if SIDEBAR.hint.is_empty() { None } else { Some(SIDEBAR.hint) };
