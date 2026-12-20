//! The panes of the Settings window and the one that was active last. The memory lives for the process only: the
//! host has no allowlisted write for window state, so nothing is persisted.

use gpui::{App, Global};
use gpui_kit_assets::IconName as Lucide;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pane {
    #[default]
    General,
    Workspaces,
    Host,
}

impl Pane {
    pub const ALL: [Self; 3] = [Self::General, Self::Workspaces, Self::Host];

    /// The pane's name: its tab and, as the macOS Settings window does, the window's title.
    pub fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Workspaces => "Workspaces",
            Self::Host => "Host & Background",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::General => "settings-pane-general",
            Self::Workspaces => "settings-pane-workspaces",
            Self::Host => "settings-pane-host",
        }
    }

    pub fn icon(self) -> Lucide {
        match self {
            Self::General => Lucide::SlidersHorizontal,
            Self::Workspaces => Lucide::FolderCog,
            Self::Host => Lucide::Server,
        }
    }
}

/// The pane the next Settings window opens on.
#[derive(Default)]
pub struct PaneMemory {
    last: Pane,
}

impl Global for PaneMemory {}

impl PaneMemory {
    pub fn recall(&self) -> Pane {
        self.last
    }

    pub fn remember(&mut self, pane: Pane) {
        self.last = pane;
    }
}

/// The pane to open on: the last one chosen, else General.
pub fn remembered(cx: &App) -> Pane {
    cx.try_global::<PaneMemory>().map_or_else(Pane::default, PaneMemory::recall)
}

pub fn remember(pane: Pane, cx: &mut App) {
    cx.default_global::<PaneMemory>().remember(pane);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_pane_chosen_is_the_one_the_next_window_opens_on() {
        let mut memory = PaneMemory::default();
        assert_eq!(memory.recall(), Pane::General, "nothing chosen yet");
        memory.remember(Pane::Host);
        memory.remember(Pane::Workspaces);
        assert_eq!(memory.recall(), Pane::Workspaces);
    }

    #[test]
    fn each_pane_has_its_own_title() {
        let titles: Vec<_> = Pane::ALL.iter().map(|p| p.title()).collect();
        assert_eq!(titles, ["General", "Workspaces", "Host & Background"]);
    }
}
