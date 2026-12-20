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
/// The View menu's Toggle Sidebar; there is no key for it outside macOS (empty there).
pub(crate) const SIDEBAR: Chord = chord(Chord { keys: "cmd-b", hint: "\u{2318}B" }, Chord { keys: "", hint: "" });
/// `SIDEBAR`'s hint, `None` where it has no key.
pub(crate) const SIDEBAR_HINT: Option<&str> = if SIDEBAR.hint.is_empty() { None } else { Some(SIDEBAR.hint) };
