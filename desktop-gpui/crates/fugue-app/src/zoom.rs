//! Text size (FUG-572): Zoom In, Zoom Out and Actual Size from the keys, the macOS View menu and the Command
//! Palette. The size is the whole interface's (`ui_kit::set_scale`) and is stored as `ui_scale` in the desktop
//! preferences; `theme::follow` applies the stored one at launch and when it changes.

use fugue_store::{zoom_in, zoom_out, SessionStore, DEFAULT_UI_SCALE};
use gpui::{actions, App, Entity, KeyBinding};

use crate::shortcuts::{ACTUAL_SIZE, ZOOM_IN, ZOOM_IN_ALSO, ZOOM_OUT};

actions!(fugue, [ZoomIn, ZoomOut, ActualSize]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Zoom {
    In,
    Out,
    Reset,
}

/// The size a command leads to from `now`.
fn target(zoom: Zoom, now: f32) -> f32 {
    match zoom {
        Zoom::In => zoom_in(now),
        Zoom::Out => zoom_out(now),
        Zoom::Reset => DEFAULT_UI_SCALE,
    }
}

/// Applies the size at once, then hands it to the preferences to keep.
pub(crate) fn apply(zoom: Zoom, store: &Entity<SessionStore>, cx: &mut App) {
    let scale = target(zoom, ui_kit::scale());
    ui_kit::set_scale(scale, cx);
    let preferences = store.read(cx).preferences().clone();
    preferences.update(cx, |preferences, cx| preferences.set_ui_scale(scale, cx));
}

pub(crate) fn install(store: &Entity<SessionStore>, cx: &mut App) {
    // With no key context: the size can be changed wherever the focus is, behind the vault gate and in Settings.
    cx.bind_keys([KeyBinding::new(ZOOM_IN.keys, ZoomIn, None), KeyBinding::new(ZOOM_OUT.keys, ZoomOut, None)]);
    cx.bind_keys(ZOOM_IN_ALSO.map(|keys| KeyBinding::new(keys, ZoomIn, None)));
    cx.bind_keys([KeyBinding::new(ACTUAL_SIZE.keys, ActualSize, None)]);
    let held = store.clone();
    cx.on_action(move |_: &ZoomIn, cx| apply(Zoom::In, &held, cx));
    let held = store.clone();
    cx.on_action(move |_: &ZoomOut, cx| apply(Zoom::Out, &held, cx));
    let held = store.clone();
    cx.on_action(move |_: &ActualSize, cx| apply(Zoom::Reset, &held, cx));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_command_leads_to_the_next_step_or_back_to_actual_size() {
        assert_eq!((target(Zoom::In, 1.0), target(Zoom::Out, 1.0), target(Zoom::Reset, 1.75)), (1.1, 0.9, 1.0));
    }

    #[test]
    fn every_chord_parses() {
        for keys in [ZOOM_IN.keys, ZOOM_OUT.keys, ACTUAL_SIZE.keys].into_iter().chain(ZOOM_IN_ALSO) {
            assert!(gpui::Keystroke::parse(keys).is_ok(), "{keys}");
        }
    }
}
