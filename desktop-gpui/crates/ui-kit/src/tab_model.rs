//! The pure part of the closable tabs (FUG-450): which tab is active after a close, where the arrows go and how far the
//! strip scrolls to show a tab.

use gpui::SharedString;
use gpui_kit_assets::IconName as Lucide;

/// One tab. `key` names it for as long as it is open: events and the open and close motion go by it.
#[derive(Clone)]
pub struct ClosableTab {
    pub key: SharedString,
    pub title: SharedString,
    pub icon: Option<Lucide>,
    /// Holds changes that are not saved.
    pub modified: bool,
}

impl ClosableTab {
    pub fn new(key: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self { key: key.into(), title: title.into(), icon: None, modified: false }
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn modified(mut self, modified: bool) -> Self {
        self.modified = modified;
        self
    }
}

/// The tab that is active once `closed` is gone from `keys` (the tabs before the close): the active one if it stays,
/// else the right neighbour of the closed one, else the left, else none.
pub fn active_after_close<'a, K: PartialEq>(keys: &'a [K], active: &K, closed: &K) -> Option<&'a K> {
    let Some(at) = keys.iter().position(|key| key == closed) else { return keys.iter().find(|key| *key == active) };
    if active != closed {
        return keys.iter().find(|key| *key == active);
    }
    keys.get(at + 1).or_else(|| keys.get(at.checked_sub(1)?))
}

/// The tab the arrows move to from `at`: `left`, `right`, `home` or `end`. The ends do not wrap.
pub(crate) fn rove(key: &str, at: usize, count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    match key {
        "left" => Some(at.saturating_sub(1)),
        "right" => Some((at + 1).min(last)),
        "home" => Some(0),
        "end" => Some(last),
        _ => None,
    }
}

/// How far the strip has to be scrolled, from `scrolled`, for the span from `left` of `width` to be inside `view`.
pub(crate) fn scroll_to_show(scrolled: f32, left: f32, width: f32, view: f32) -> f32 {
    scrolled.max(left + width - view).min(left)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_active_tab_hands_over_to_the_right_then_the_left() {
        let keys = ["a", "b", "c"];
        assert_eq!(active_after_close(&keys, &"b", &"b"), Some(&"c"));
        assert_eq!(active_after_close(&keys, &"c", &"c"), Some(&"b"));
        assert_eq!(active_after_close(&keys, &"a", &"a"), Some(&"b"));
        assert_eq!(active_after_close(&keys, &"a", &"c"), Some(&"a"));
        assert_eq!(active_after_close(&["a"], &"a", &"a"), None);
        assert_eq!(active_after_close(&keys, &"b", &"x"), Some(&"b"));
    }

    #[test]
    fn the_arrows_stop_at_the_ends() {
        assert_eq!(rove("left", 0, 3), Some(0));
        assert_eq!(rove("right", 2, 3), Some(2));
        assert_eq!(rove("right", 0, 3), Some(1));
        assert_eq!(rove("home", 2, 3), Some(0));
        assert_eq!(rove("end", 0, 3), Some(2));
        assert_eq!(rove("a", 0, 3), None);
        assert_eq!(rove("left", 0, 0), None);
    }

    #[test]
    fn the_strip_moves_only_as_far_as_it_has_to() {
        assert_eq!(scroll_to_show(0.0, 100.0, 50.0, 400.0), 0.0);
        assert_eq!(scroll_to_show(0.0, 500.0, 50.0, 400.0), 150.0);
        assert_eq!(scroll_to_show(300.0, 100.0, 50.0, 400.0), 100.0);
        // A tab wider than the view shows its start.
        assert_eq!(scroll_to_show(0.0, 100.0, 500.0, 400.0), 100.0);
    }
}
