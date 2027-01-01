//! A number that goes to a target which may move at any time, as the height of a reply being written does. It is a
//! critically damped spring: it keeps its speed when the target moves, so nothing is tugged, and it never passes it.
//! Owner: the Kit layer. Callers: `grow.rs`.

use std::time::Instant;

/// Nearer than this, and slower than `STILL` a second, it is there.
const NEAR: f32 = 0.5;
const STILL: f32 = 30.0;

/// Where the number is, how fast it goes, where it last headed and when it was last moved.
pub(crate) struct Spring {
    at: f32,
    speed: f32,
    /// `None` until it has stood or headed anywhere.
    to: Option<f32>,
    when: Option<Instant>,
}

impl Spring {
    pub(crate) fn new() -> Self {
        Self { at: 0.0, speed: 0.0, to: None, when: None }
    }

    /// Where it is now.
    pub(crate) fn at(&self) -> f32 {
        self.at
    }

    /// Stands at `value`, at rest.
    pub(crate) fn set(&mut self, value: f32) {
        (self.at, self.speed, self.to, self.when) = (value, 0.0, Some(value), None);
    }

    /// Stands at `value` if it has never stood anywhere.
    pub(crate) fn start_at(&mut self, value: f32) {
        if self.to.is_none() {
            self.set(value);
        }
    }

    /// Where it is at `now` on its way to `target`. The stiffer, the sooner it is there.
    pub(crate) fn step(&mut self, target: f32, now: Instant, stiffness: f32) -> f32 {
        self.start_at(target);
        // What it rested for is none of the way to a new target.
        let resting = self.speed == 0.0 && self.to == Some(self.at);
        let passed = self.when.replace(now).filter(|_| !resting);
        let time = passed.map_or(0.0, |when| now.saturating_duration_since(when).as_secs_f32());
        self.to = Some(target);
        let far = self.at - target;
        let push = self.speed + stiffness * far;
        let fade = (-stiffness * time).exp();
        let next = target + (far + push * time) * fade;
        self.speed = (self.speed - stiffness * push * time) * fade;
        let there = (next - target).abs() < NEAR && self.speed.abs() < STILL;
        self.at = if there || far * (next - target) < 0.0 {
            self.speed = 0.0;
            target
        } else {
            next
        };
        self.at
    }
}

#[cfg(test)]
#[path = "spring_tests.rs"]
mod tests;
