//! Where `App::reduce_motion` comes from (FUG-571): `FUGUE_REDUCE_MOTION` when it is set, else the desktop's
//! own setting, else motion is on.
//!
//! The Kit (`gpui_component::init`) already reads the desktop: on Linux the XDG portal's
//! `org.freedesktop.appearance` `reduced-motion`, which it follows, and on macOS
//! `NSWorkspace.accessibilityDisplayShouldReduceMotion`, which it reads once. This adds what it lacks: the
//! override, a re-read when a window comes forward (macOS), and GNOME's animations switch (Linux). Nothing here
//! waits: the portal is asked from a task, and a missing portal or key, or a value of another type, changes nothing.

use fugue_store::env_switch;
use gpui::App;
use gpui_base::{apply_system_reduce_motion, set_reduce_motion_preference, ReduceMotionPreference};
use gpui_component::Root;

const ENV: &str = "FUGUE_REDUCE_MOTION";

/// Call after `gpui_component::init` and before the first window.
pub(crate) fn install(cx: &mut App) {
    match env_switch(ENV) {
        Some(reduce) => set_reduce_motion_preference(forced(reduce), cx),
        None => follow_desktop(cx),
    }
}

fn forced(reduce: bool) -> ReduceMotionPreference {
    if reduce {
        ReduceMotionPreference::Reduce
    } else {
        ReduceMotionPreference::Allow
    }
}

fn follow_desktop(cx: &mut App) {
    // Every window has a `Root`. The switch is flipped in the system's settings, so coming back to a window
    // is when a new value matters; on Linux this reads nothing, the portal signals cover it.
    cx.observe_new(|_: &mut Root, window, cx| {
        let Some(window) = window else { return };
        cx.observe_window_activation(window, |_, window, cx| {
            if window.is_window_active() {
                apply_system_reduce_motion(cx);
            }
        })
        .detach();
    })
    .detach();
    #[cfg(target_os = "linux")]
    gnome::follow(cx);
}

/// GNOME's "animations" switch. GNOME 50's portal does not show it as `reduced-motion`, and older portals have
/// no `reduced-motion` at all, so it is read beside it: off means reduce, whatever the portal's own key says.
#[cfg(target_os = "linux")]
mod gnome {
    use std::pin::pin;

    use ashpd::desktop::settings::Settings;
    use futures_util::StreamExt as _;
    use gpui::App;
    use gpui_base::{set_reduce_motion_preference, ReduceMotionPreference};

    const NAMESPACE: &str = "org.gnome.desktop.interface";
    const KEY: &str = "enable-animations";

    /// What a reading asks for, given whether an earlier one is holding motion off.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) enum Step {
        /// Animations are off: hold motion reduced.
        Hold,
        /// Animations are back on: give the flag back to the portal's `reduced-motion`.
        Release,
        Keep,
    }

    pub(super) fn step(holding: bool, animations: bool) -> Step {
        match (holding, animations) {
            (false, false) => Step::Hold,
            (true, true) => Step::Release,
            _ => Step::Keep,
        }
    }

    pub(super) fn follow(cx: &mut App) {
        cx.spawn(async move |cx| {
            let settings = Settings::new().await.ok()?;
            // Subscribed before the read, so a change in between is not lost.
            let changes = settings.receive_setting_changed_with_args::<bool>(NAMESPACE, KEY).await.ok()?;
            let mut changes = pin!(changes);
            let mut holding = false;
            let mut reading = settings.read::<bool>(NAMESPACE, KEY).await.ok();
            loop {
                if let Some(animations) = reading {
                    let next = step(holding, animations);
                    holding = !animations;
                    cx.update(|cx| apply(next, cx));
                }
                match changes.next().await {
                    // A value of another type is an error here, and is skipped.
                    Some(change) => reading = change.ok(),
                    None => break,
                }
            }
            Some::<()>(())
        })
        .detach();
    }

    fn apply(step: Step, cx: &mut App) {
        match step {
            Step::Hold => set_reduce_motion_preference(ReduceMotionPreference::Reduce, cx),
            Step::Release => {
                // With no `reduced-motion` in the portal the Kit has nothing to restore, so start from "on".
                cx.set_reduce_motion(false);
                set_reduce_motion_preference(ReduceMotionPreference::System, cx);
            }
            Step::Keep => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_override_is_explicit_in_both_directions() {
        assert_eq!(forced(true), ReduceMotionPreference::Reduce);
        assert_eq!(forced(false), ReduceMotionPreference::Allow);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn animations_off_holds_and_on_again_releases_once() {
        use gnome::{step, Step};
        assert_eq!(step(false, true), Step::Keep);
        assert_eq!(step(false, false), Step::Hold);
        assert_eq!(step(true, false), Step::Keep);
        assert_eq!(step(true, true), Step::Release);
    }
}
