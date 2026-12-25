//! Merging what rate-limit headers said into the stored readings.

use crate::account::LimitWindow;

/// `old` with each of `fresh` replacing the window of its label, in `old`'s order, new labels last,
/// and whether any of `fresh` was accepted. A lower percentage of the same known reset is a stale
/// reading that arrived out of order: the stored one wins.
pub(crate) fn merge_windows(old: &[LimitWindow], fresh: &[LimitWindow]) -> (Vec<LimitWindow>, bool) {
    let mut out = old.to_vec();
    let mut accepted = false;
    for window in fresh {
        match out.iter_mut().find(|held| held.label == window.label) {
            Some(held) => {
                let stale = window.resets_at != 0 && held.resets_at == window.resets_at && window.used_percent < held.used_percent;
                if !stale {
                    *held = window.clone();
                    accepted = true;
                }
            }
            None => {
                out.push(window.clone());
                accepted = true;
            }
        }
    }
    (out, accepted)
}
