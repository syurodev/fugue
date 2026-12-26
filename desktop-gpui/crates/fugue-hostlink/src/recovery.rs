//! How often the app may try something again on its own after it lost the host (FUG-662): connecting to it, or
//! starting it. A host that dies each time it comes up must not be started for ever, so the tries are few, each
//! waits longer than the one before, and only a connection that held for a while gives them back. Dialling starts
//! nothing, so it is never given up and waits less (`next_wait`). Pure: the caller passes the clock in.

use std::time::{Duration, Instant};

const DELAYS: [Duration; 4] = [Duration::from_secs(1), Duration::from_secs(2), Duration::from_secs(5), Duration::from_secs(10)];

/// The longest wait between two dials: a dial costs little, and whoever starts the host has waits of its own.
const MAX_DIAL_WAIT: Duration = Duration::from_secs(2);

/// A connection that held this long was healthy: the tries made before it no longer count.
const HEALTHY_AFTER: Duration = Duration::from_secs(60);

#[derive(Debug, Default)]
pub struct Recovery {
    tried: usize,
    up_since: Option<Instant>,
}

impl Recovery {
    /// The connection is up. Saying so again does not move when it came up.
    pub fn up(&mut self, now: Instant) {
        self.up_since.get_or_insert(now);
    }

    /// Takes the next try: how long to wait before it, or `None` when they are spent and only the user tries
    /// again.
    pub fn next_try(&mut self, now: Instant) -> Option<Duration> {
        if self.up_since.take().is_some_and(|since| now.saturating_duration_since(since) >= HEALTHY_AFTER) {
            self.tried = 0;
        }
        let delay = DELAYS.get(self.tried).copied()?;
        self.tried += 1;
        Some(delay)
    }

    /// As `next_try`, for what costs nothing but a dial: it never gives up and never waits longer than
    /// `MAX_DIAL_WAIT`. Starting a host process stays bounded by `next_try`.
    pub fn next_wait(&mut self, now: Instant) -> Duration {
        self.next_try(now).map_or(MAX_DIAL_WAIT, |wait| wait.min(MAX_DIAL_WAIT))
    }

    /// The user asked: every try is there again.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spend(recovery: &mut Recovery, now: Instant) -> Vec<u64> {
        std::iter::from_fn(|| recovery.next_try(now)).take(10).map(|d| d.as_secs()).collect()
    }

    #[test]
    fn the_tries_are_few_and_each_waits_longer() {
        let (mut recovery, now) = (Recovery::default(), Instant::now());
        assert_eq!(spend(&mut recovery, now), [1, 2, 5, 10]);
        assert_eq!(recovery.next_try(now), None, "spent stays spent");
    }

    #[test]
    fn a_host_that_dies_at_once_every_time_gets_no_new_tries() {
        let (mut recovery, start) = (Recovery::default(), Instant::now());
        let mut waits = Vec::new();
        for n in 0..5 {
            let came_up = start + Duration::from_secs(n * 100);
            recovery.up(came_up);
            waits.push(recovery.next_try(came_up + HEALTHY_AFTER - Duration::from_millis(1)));
        }
        let waits: Vec<_> = waits.iter().map(|w| w.map(|d| d.as_secs())).collect();
        assert_eq!(waits, [Some(1), Some(2), Some(5), Some(10), None], "the fifth death is left to the user");
    }

    #[test]
    fn a_connection_that_held_gives_the_tries_back_counted_from_when_it_came_up() {
        let (mut recovery, start) = (Recovery::default(), Instant::now());
        spend(&mut recovery, start);
        recovery.up(start);
        recovery.up(start + HEALTHY_AFTER);
        assert_eq!(recovery.next_try(start + HEALTHY_AFTER), Some(DELAYS[0]));
        assert_eq!(recovery.next_try(start + HEALTHY_AFTER * 3), Some(DELAYS[1]), "one connection counts once");
    }

    #[test]
    fn a_dial_is_never_given_up_and_never_waits_long() {
        let (mut recovery, now) = (Recovery::default(), Instant::now());
        let waits: Vec<u64> = (0..7).map(|_| recovery.next_wait(now).as_secs()).collect();
        assert_eq!(waits, [1, 2, 2, 2, 2, 2, 2]);
    }

    #[test]
    fn the_users_retry_gives_the_tries_back() {
        let (mut recovery, now) = (Recovery::default(), Instant::now());
        spend(&mut recovery, now);
        recovery.reset();
        assert_eq!(recovery.next_try(now), Some(DELAYS[0]));
    }
}
