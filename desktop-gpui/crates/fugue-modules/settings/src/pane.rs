//! The panes of the Settings window and the one that was active last. The memory is the process's; the app saves the
//! choice in the window's layout document (FUG-436) by its `key` and puts it back at launch with `from_key`.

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

    /// The pane's name in the saved layout: stable, never shown.
    pub fn key(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Workspaces => "workspaces",
            Self::Host => "host",
        }
    }

    /// The pane a saved key names; None for any other text.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|pane| pane.key() == key)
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
    fn a_pane_is_found_again_by_its_key_and_only_by_its_key() {
        for pane in Pane::ALL {
            assert_eq!(Pane::from_key(pane.key()), Some(pane));
        }
        assert_eq!([Pane::from_key("General"), Pane::from_key(""), Pane::from_key("settings-pane-host")], [None, None, None]);
    }

    #[test]
    fn each_pane_has_its_own_title() {
        let titles: Vec<_> = Pane::ALL.iter().map(|p| p.title()).collect();
        assert_eq!(titles, ["General", "Workspaces", "Host & Background"]);
    }
}
