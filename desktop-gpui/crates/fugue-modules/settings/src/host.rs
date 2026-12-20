//! The Host & Background pane: the background-mode switch, the connection pill and the data directory. Background
//! mode is a port so the module never touches the native layer; the app gives it the real one.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{AnyElement, Context, SharedString};
use gpui_component::Disableable as _;
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{pill_with_icon, switch, Banner, BannerTone, Level, SectionCard, SettingRow, Tokens};

use crate::rules::link_status;
use crate::view::SettingsView;

/// A background-mode call that could not be made. It carries no reason: the pane words it itself, so a path or an
/// OS message never reaches the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackgroundFailed;

/// Background mode as the app implements it (the marker in the data directory, over `fugue-native`).
pub trait BackgroundMode {
    fn is_enabled(&self) -> Result<bool, BackgroundFailed>;
    fn set_enabled(&self, on: bool) -> Result<(), BackgroundFailed>;
}

/// What the pane shows about this app's own host: where its data lives and how to change background mode.
pub struct HostInfo {
    /// `None` where there is no host to ask (the demo).
    pub data_dir: Option<String>,
    pub background: Rc<dyn BackgroundMode>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BackgroundIssue {
    Read,
    Change,
}

impl BackgroundIssue {
    fn words(self) -> &'static str {
        match self {
            Self::Read => "Background mode could not be read.",
            Self::Change => "Background mode could not be changed. It stays as it was.",
        }
    }
}

/// The switch's state: what the marker says, or unknown after a failed read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BackgroundState {
    pub enabled: Option<bool>,
    pub issue: Option<BackgroundIssue>,
}

impl BackgroundState {
    pub fn read(port: &dyn BackgroundMode) -> Self {
        match port.is_enabled() {
            Ok(enabled) => Self { enabled: Some(enabled), issue: None },
            Err(BackgroundFailed) => Self { enabled: None, issue: Some(BackgroundIssue::Read) },
        }
    }

    /// A failed change leaves the switch where it was and says so.
    pub fn set(&mut self, port: &dyn BackgroundMode, on: bool) {
        match port.set_enabled(on) {
            Ok(()) => *self = Self { enabled: Some(on), issue: None },
            Err(BackgroundFailed) => self.issue = Some(BackgroundIssue::Change),
        }
    }
}

impl SettingsView {
    pub(crate) fn host_pane(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = Tokens::of(cx);
        let (link_label, level) = link_status(self.store.read(cx).link());
        let tone = match level {
            Level::Success => t.tone_success,
            Level::Warning => t.tone_warning,
            Level::Danger => t.tone_danger,
        };
        let version = match self.store.read(cx).link() {
            fugue_store::LinkState::Connected { host_version } => Some(clip_version(host_version)),
            _ => None,
        };

        let view = cx.entity();
        let on = self.background.enabled.unwrap_or(false);
        let toggle = switch("settings-background", "Background mode", on, move |want, _, cx| {
            view.update(cx, |this, cx| {
                this.background.set(this.host.background.as_ref(), want);
                cx.notify();
            });
        })
        .disabled(self.background.enabled.is_none());

        let mut column = gpui_component::v_flex().w_full().gap_4();
        if let Some(issue) = self.background.issue {
            let view = cx.entity();
            let banner = Banner::new(BannerTone::Danger, issue.words());
            column = column.child(match issue {
                BackgroundIssue::Read => banner.action("settings-background-retry", "Retry", move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.background = BackgroundState::read(this.host.background.as_ref());
                        cx.notify();
                    });
                }),
                BackgroundIssue::Change => banner.action("settings-background-dismiss", "Dismiss", move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.background.issue = None;
                        cx.notify();
                    });
                }),
            });
        }

        let background = SectionCard::new("Background mode").icon(Lucide::Power).rows([SettingRow::new("Keep running in the background")
            .icon(Lucide::Power)
            .description("When on, closing the last window leaves Fugue and its host running. Turn it off to quit with the last window.")
            .control(toggle)]);

        let data_dir: SharedString = self.host.data_dir.clone().map_or_else(|| "Not available in this build.".into(), SharedString::from);
        let host = SectionCard::new("Host").icon(Lucide::Server).rows([
            SettingRow::new("Connection")
                .icon(Lucide::Activity)
                .description(version.unwrap_or_else(|| "Host version unknown".into()))
                .control(pill_with_icon(link_label, Lucide::Activity, tone.bg, tone.fg, cx)),
            SettingRow::new("Data directory").icon(Lucide::FolderOpen).description(data_dir),
        ]);

        column.child(background).child(host).into_any_element()
    }
}

/// The host's version text, kept to what fits a line.
fn clip_version(version: &str) -> SharedString {
    const MAX: usize = 48;
    let text: String = version.chars().filter(|c| !c.is_control()).take(MAX).collect();
    format!("Host version {text}").into()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    struct Fake {
        marker: Cell<bool>,
        fails: Cell<bool>,
    }

    impl BackgroundMode for Fake {
        fn is_enabled(&self) -> Result<bool, BackgroundFailed> {
            if self.fails.get() {
                return Err(BackgroundFailed);
            }
            Ok(self.marker.get())
        }

        fn set_enabled(&self, on: bool) -> Result<(), BackgroundFailed> {
            if self.fails.get() {
                return Err(BackgroundFailed);
            }
            self.marker.set(on);
            Ok(())
        }
    }

    #[test]
    fn a_failed_background_change_keeps_the_old_state_and_shows_a_banner() {
        let port = Fake { marker: Cell::new(false), fails: Cell::new(false) };
        let mut state = BackgroundState::read(&port);
        assert_eq!(state.enabled, Some(false));
        port.fails.set(true);
        state.set(&port, true);
        assert_eq!(state, BackgroundState { enabled: Some(false), issue: Some(BackgroundIssue::Change) });
        port.fails.set(false);
        state.set(&port, true);
        assert_eq!(state, BackgroundState { enabled: Some(true), issue: None });
    }

    #[test]
    fn a_failed_read_leaves_the_switch_unknown_and_off_limits() {
        let port = Fake { marker: Cell::new(true), fails: Cell::new(true) };
        let state = BackgroundState::read(&port);
        assert_eq!(state, BackgroundState { enabled: None, issue: Some(BackgroundIssue::Read) });
    }

    #[test]
    fn the_host_version_is_cut_and_control_characters_dropped() {
        let long = format!("1.0\u{7}{}", "x".repeat(200));
        let shown = clip_version(&long);
        assert!(shown.len() <= "Host version ".len() + 48);
        assert!(!shown.contains('\u{7}'));
    }
}
