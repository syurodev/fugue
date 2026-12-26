//! Which theme the app wears (FUG-433): one place decides it for launch, the stored preference, the OS appearance
//! and the manual toggle, and every window follows it through the global `ThemeState`.
//!
//! The rule, in order: an explicit `FUGUE_THEME` wins; else a stored Light or Dark; else (stored `system`, a
//! document that was never read, or a newer one this client treats as defaults) the OS appearance.
//!
//! - Launch paints with the OS appearance (or `FUGUE_THEME`) and never waits for the preferences: they are read
//!   after the link is up (`PreferencesStore::connected`), and the frame reports each change of the document here.
//! - A read that fails after one succeeded keeps the last document, so a host that is briefly away does not flip
//!   the theme. A change made in Settings reaches the same store, so it takes this same path.
//! - `Ctrl/Cmd+Shift+L` is a session-only override. It lasts until the stored mode changes, or the OS appearance
//!   changes while the stored mode is `system` and `FUGUE_THEME` is unset. An OS change under an explicit stored
//!   mode neither drives the theme nor clears the override.

use fugue_store::{PreferencesState, ThemeMode as Stored};
use gpui::{App, Context, Entity, Global, Subscription, Window};
use gpui_component::{Theme, ThemeMode as Kit};

/// The mode that applies, given the pin from `FUGUE_THEME`, the stored mode and the OS appearance.
pub(crate) fn decide(pinned: Option<Kit>, stored: Stored, os: Kit) -> Kit {
    pinned.unwrap_or(match stored {
        Stored::Light => Kit::Light,
        Stored::Dark => Kit::Dark,
        Stored::System => os,
    })
}

/// The stored mode the preferences say, or `None` while the store has read nothing and failed nothing: an unknown
/// that must not reset what a window already shows. A failed first read and a document from a newer client mean the
/// defaults (`system`).
pub(crate) fn stored_of(state: &PreferencesState) -> Option<Stored> {
    if state.higher_schema() {
        return Some(Stored::System);
    }
    match state.theme_mode() {
        Some(mode) => Some(mode),
        None => state.load_error.is_some().then_some(Stored::System),
    }
}

/// What the windows share: the pin, the last stored mode seen and the manual override.
pub(crate) struct ThemeState {
    pinned: Option<Kit>,
    stored: Stored,
    manual: Option<Kit>,
}

impl ThemeState {
    pub(crate) fn new(pinned: Option<Kit>) -> Self {
        Self { pinned, stored: Stored::System, manual: None }
    }

    pub(crate) fn current(&self, os: Kit) -> Kit {
        self.manual.unwrap_or_else(|| decide(self.pinned, self.stored, os))
    }

    /// The stored mode was read or changed. Returns whether the theme must be applied again.
    pub(crate) fn stored_changed(&mut self, stored: Stored) -> bool {
        if self.stored == stored {
            return false;
        }
        self.stored = stored;
        self.manual = None;
        true
    }

    /// The OS appearance changed. Returns whether the theme must be applied again.
    pub(crate) fn os_changed(&mut self) -> bool {
        if self.pinned.is_some() || self.stored != Stored::System {
            return false;
        }
        self.manual = None;
        true
    }

    pub(crate) fn toggled(&mut self, now: Kit) {
        self.manual = Some(if now.is_dark() { Kit::Light } else { Kit::Dark });
    }
}

impl Global for ThemeState {}

/// Applies the launch theme (the OS appearance unless `FUGUE_THEME` pins one) and starts the shared state.
pub(crate) fn install(cx: &mut App) {
    let state = ThemeState::new(crate::theme_from_env());
    ui_kit::apply(state.current(cx.window_appearance().into()), cx);
    cx.set_global(state);
}

/// Runs `change` on the shared state and applies the resulting theme when it differs from the one on show, so
/// several windows reporting the same change refresh the theme once.
fn with_state(os: Kit, cx: &mut App, change: impl FnOnce(&mut ThemeState) -> bool) {
    if !cx.has_global::<ThemeState>() {
        return;
    }
    let shown = if Theme::global(cx).is_dark() { Kit::Dark } else { Kit::Light };
    let state = cx.global_mut::<ThemeState>();
    if change(state) {
        let next = state.current(os);
        if next != shown {
            ui_kit::apply(next, cx);
        }
    }
}

/// The OS appearance of the window that was notified changed.
pub(crate) fn os_changed(os: Kit, cx: &mut App) {
    with_state(os, cx, ThemeState::os_changed);
}

/// The manual toggle: flips the theme being shown until the next stored-mode change.
pub(crate) fn toggle(cx: &mut App) {
    let now = if Theme::global(cx).is_dark() { Kit::Dark } else { Kit::Light };
    with_state(cx.window_appearance().into(), cx, |state| {
        state.toggled(now);
        true
    });
}

/// Follows the OS appearance for `window` and the preferences document of its store, for as long as the returned
/// subscriptions live.
pub(crate) fn follow<T: 'static>(
    preferences: &Entity<fugue_store::PreferencesStore>,
    window: &mut Window,
    cx: &mut Context<T>,
) -> Vec<Subscription> {
    vec![
        window.observe_window_appearance(|window, cx| os_changed(window.appearance().into(), cx)),
        cx.observe(preferences, |_, preferences, cx| {
            // The stored text size, or the one just chosen; unknown leaves the size on screen.
            if let Some(scale) = preferences.read(cx).state().ui_scale() {
                ui_kit::set_scale(scale, cx);
            }
            let Some(stored) = stored_of(preferences.read(cx).state()) else { return };
            with_state(cx.window_appearance().into(), cx, |state| state.stored_changed(stored));
        }),
    ]
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gpui_component::input::CursorBlink;

    use super::*;

    /// A caret that blinks for ever draws the window for ever (FUG-662).
    #[gpui::test]
    fn an_applied_theme_leaves_a_caret_that_stops_blinking(cx: &mut gpui::TestAppContext) {
        let stops = CursorBlink::blinking(Duration::from_millis(500)).with_idle_timeout(Duration::from_secs(10));
        cx.update(|cx| {
            gpui_component::init(cx);
            for mode in [Kit::Light, Kit::Dark] {
                ui_kit::apply(mode, cx);
                assert_eq!(gpui_base::Theme::global(cx).cursor_blink, stops);
            }
        });
    }

    #[test]
    fn stored_dark_is_applied_and_an_os_change_does_not_undo_it() {
        let mut state = ThemeState::new(None);
        assert_eq!(state.current(Kit::Light), Kit::Light, "before the read the OS appearance shows");
        assert!(state.stored_changed(Stored::Dark));
        assert_eq!(state.current(Kit::Light), Kit::Dark);
        assert!(!state.os_changed(), "the OS does not drive an explicit mode");
        assert_eq!(state.current(Kit::Light), Kit::Dark);
    }

    #[test]
    fn system_follows_the_os_appearance() {
        let mut state = ThemeState::new(None);
        assert!(!state.stored_changed(Stored::System), "the default is already system");
        assert_eq!(state.current(Kit::Dark), Kit::Dark);
        assert!(state.os_changed());
        assert_eq!(state.current(Kit::Light), Kit::Light);
    }

    #[test]
    fn an_unreadable_or_newer_document_follows_the_os() {
        let mut failed = PreferencesState::default();
        failed.load_error = Some("unreadable".into());
        assert_eq!(stored_of(&failed), Some(Stored::System));
        assert_eq!(decide(None, Stored::System, Kit::Dark), Kit::Dark);
        let mut newer = PreferencesState::default();
        newer.loaded = Some(fugue_store::Preferences::decode(3, br#"{"schema_version":2,"theme_mode":"dark"}"#));
        assert!(newer.higher_schema());
        assert_eq!(stored_of(&newer), Some(Stored::System));
        assert_eq!(decide(None, Stored::System, Kit::Light), Kit::Light);
    }

    #[test]
    fn the_env_pin_wins_over_the_stored_mode_and_the_os() {
        for stored in [Stored::System, Stored::Light, Stored::Dark] {
            for os in [Kit::Light, Kit::Dark] {
                assert_eq!(decide(Some(Kit::Dark), stored, os), Kit::Dark);
            }
        }
        let mut state = ThemeState::new(Some(Kit::Light));
        assert!(state.stored_changed(Stored::Dark));
        assert_eq!(state.current(Kit::Dark), Kit::Light);
        assert!(!state.os_changed());
    }

    #[test]
    fn the_manual_toggle_lasts_until_a_stored_change_or_an_os_change_under_system() {
        let mut state = ThemeState::new(None);
        state.toggled(Kit::Light);
        assert_eq!(state.current(Kit::Light), Kit::Dark);
        assert!(state.os_changed(), "under system the OS change ends the override");
        assert_eq!(state.current(Kit::Light), Kit::Light);

        state.stored_changed(Stored::Light);
        state.toggled(Kit::Light);
        assert!(!state.os_changed(), "under an explicit mode the OS change leaves it");
        assert_eq!(state.current(Kit::Light), Kit::Dark);
        assert!(state.stored_changed(Stored::Dark), "a stored change ends it");
        assert_eq!(state.current(Kit::Light), Kit::Dark);
        state.toggled(Kit::Dark);
        assert!(state.stored_changed(Stored::Light));
        assert_eq!(state.current(Kit::Dark), Kit::Light);
    }

    #[test]
    fn a_store_that_has_read_nothing_is_unknown_and_does_not_reset_a_window_reopened_on_dark() {
        let mut state = ThemeState::new(None);
        assert!(state.stored_changed(Stored::Dark));
        state.toggled(Kit::Dark);
        // All windows close; a new store starts empty and notifies on connect: unknown, so nothing is reported.
        assert_eq!(stored_of(&PreferencesState::default()), None);
        assert_eq!(state.current(Kit::Light), Kit::Light, "the override of the session stays until a stored change");
        let mut loaded = PreferencesState::default();
        loaded.loaded = Some(fugue_store::Preferences::decode(1, br#"{"theme_mode":"dark"}"#));
        assert_eq!(stored_of(&loaded), Some(Stored::Dark));
        assert!(!state.stored_changed(Stored::Dark), "the same mode read again changes nothing");
    }
}
