//! The motion of a view that slides to its end after a press on "jump to latest": it gathers speed, and brakes once
//! the end is in sight. It is stepped by hand, as how far the end is comes to be known only on the way. Owner: the Kit
//! layer. Callers: `fugue-module-session`.

use gpui::Window;

/// Views a second gained in a second: it is at full speed in under a fifth of one.
const GAIN: f32 = 80.0;
/// The most views travelled in a second.
const TOP: f32 = 12.0;
/// The share of what is left that is travelled in a second once the end is in sight.
const BRAKE: f32 = 14.0;
/// The slowest there, in pixels a second: the last of the way does not crawl.
const SLOWEST: f32 = 240.0;
/// The most of one step, in pixels: less than the list draws beyond its view, so the end is seen before it is reached.
const STRIDE: f32 = 360.0;

/// An end in sight farther off than this many views is not slid to all the way.
const FAR: f32 = 3.0;
/// The views left to slide after such a cut.
const LANDING: f32 = 2.0;
/// How long the end is looked for, in seconds, before the caller is told to cut the way.
const PATIENCE: f32 = 0.4;

/// How fast the view goes now.
#[derive(Default)]
pub struct WayBack {
    speed: f32,
    /// Seconds gone since the end was last looked for in vain for too long.
    unseen: f32,
}

impl WayBack {
    /// How many pixels to go after `time` seconds, in a view `view` pixels tall with `left` pixels to the end; `None`
    /// while the end is not yet in sight.
    pub fn step(&mut self, left: Option<f32>, view: f32, time: f32) -> f32 {
        self.speed = (self.speed + GAIN * view * time).min(TOP * view);
        // A very far end is not worth the wait: most of the way there is cut.
        if let Some(far) = left.filter(|left| *left > FAR * view) {
            return far - LANDING * view;
        }
        if let Some(left) = left {
            self.speed = self.speed.min((BRAKE * left).max(SLOWEST));
        }
        let go = (self.speed * time).min(STRIDE);
        left.map_or(go, |left| go.min(left))
    }

    /// Counts `time` seconds with the end not in sight. True once that was too long, and again after as long: the caller
    /// then skips rows, as their heights are not known here.
    pub fn give_up(&mut self, time: f32) -> bool {
        self.unseen += time;
        let long = self.unseen >= PATIENCE;
        if long {
            self.unseen = 0.0;
        }
        long
    }
}

/// Asks for the frame that the next step is taken in.
pub fn next_step(window: &mut Window) {
    window.request_animation_frame();
}

#[cfg(test)]
#[path = "way_back_tests.rs"]
mod tests;
