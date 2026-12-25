//! Purpose: finds secret material in text and masks it: known values, token shapes and
//! `KEY=value` assignments. The Rust port of `internal/secrets` (FUG-640), with the same spans and
//! kinds (`testdata/vectors.json`, written by the Go code).
//! Owner: Fugue core maintainers (content safety).
//! Callers: `fugue-secretstore` and every part of the core that shows or keeps untrusted text.
//!
//! A [`Finding`] holds offsets and a kind, never the matched text. A [`Detector`] holds the known
//! values it was built with and wipes them when it is dropped; rebuild it when they change.

mod assignments;
mod detector;
mod known;
mod patterns;
mod selection;

pub use detector::{find_all, mask, Detector, Finding, Kind, KnownValue};

/// Detects patterns and assignments, without a known-value set.
pub fn find(text: &str) -> Vec<Finding> {
    Detector::default().find(text)
}

#[cfg(test)]
mod tests;
