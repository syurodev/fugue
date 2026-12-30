//! The pure part of the closable tabs (FUG-450): which tab is active after a close, where the arrows go and how far the
//! strip scrolls to show a tab.

use gpui::{Keystroke, SharedString};
use gpui_kit_assets::IconName as Lucide;

/// One tab. `key` names it for as long as it is open: events and the open and close motion go by it.
#[derive(Clone)]
pub struct ClosableTab {
    pub key: SharedString,
    pub title: SharedString,
    pub icon: Option<Lucide>,
    /// Holds changes that are not saved.
    pub modified: bool,
    /// Only looked at so far: the next preview takes its place.
    pub preview: bool,
    /// Said in the tooltip and to a screen reader in place of the title, such as a file's full path.
    pub detail: Option<SharedString>,
}

impl ClosableTab {
    pub fn new(key: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self { key: key.into(), title: title.into(), icon: None, modified: false, preview: false, detail: None }
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn modified(mut self, modified: bool) -> Self {
        self.modified = modified;
        self
    }

    pub fn preview(mut self, preview: bool) -> Self {
        self.preview = preview;
        self
    }
}

/// The tabs of one strip in the order they were last used, so that a close goes back to where the user was.
#[derive(Clone, Debug, Default)]
pub struct TabHistory {
    /// The last used first.
    recent: Vec<SharedString>,
}

impl TabHistory {
    /// Call it whenever a tab becomes the active one.
    pub fn used(&mut self, key: &SharedString) {
        self.recent.retain(|k| k != key);
        self.recent.insert(0, key.clone());
    }

    /// Forgets `closed` and says which tab is active without it. `keys` are the tabs before the close. The active tab
    /// stays if it is another one; else it is the tab used last, or a neighbour (right, then left) when none was.
    pub fn close(&mut self, keys: &[SharedString], active: Option<&SharedString>, closed: &SharedString) -> Option<SharedString> {
        self.recent.retain(|key| key != closed && keys.contains(key));
        if let Some(active) = active.filter(|key| *key != closed && keys.contains(key)) {
            return Some(active.clone());
        }
        let beside = || {
            let at = keys.iter().position(|key| key == closed)?;
            keys.get(at + 1).or_else(|| keys.get(at.checked_sub(1)?)).cloned()
        };
        self.recent.first().cloned().or_else(beside)
    }
}

/// Where Ctrl+Shift+PageUp or PageDown puts the tab at `at`. `None` for another key and at the end of the strip.
pub(crate) fn shift_to(stroke: &Keystroke, at: usize, count: usize) -> Option<usize> {
    let held = stroke.modifiers;
    if !(held.control && held.shift) || held.alt || held.platform {
        return None;
    }
    match stroke.key.as_str() {
        "pageup" => at.checked_sub(1),
        "pagedown" => Some(at + 1).filter(|to| *to < count),
        _ => None,
    }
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

    fn keys(names: &[&'static str]) -> Vec<SharedString> {
        names.iter().map(|name| SharedString::from(*name)).collect()
    }

    #[test]
    fn a_closed_active_tab_goes_back_to_the_one_used_last() {
        let tabs = keys(&["a", "b", "c", "d"]);
        let mut history = TabHistory::default();
        for key in ["a", "c", "a", "d"] {
            history.used(&key.into());
        }
        assert_eq!(history.close(&tabs, Some(&"d".into()), &"d".into()), Some("a".into()));
        assert_eq!(history.close(&keys(&["a", "b", "c"]), Some(&"a".into()), &"a".into()), Some("c".into()));
        // Nothing left that was used: the neighbour.
        assert_eq!(history.close(&keys(&["b", "c"]), Some(&"c".into()), &"c".into()), Some("b".into()));
        assert_eq!(history.close(&keys(&["b"]), Some(&"b".into()), &"b".into()), None);
    }

    #[test]
    fn closing_another_tab_keeps_the_active_one_and_forgets_the_closed() {
        let tabs = keys(&["a", "b", "c"]);
        let mut history = TabHistory::default();
        history.used(&"b".into());
        history.used(&"a".into());
        assert_eq!(history.close(&tabs, Some(&"a".into()), &"b".into()), Some("a".into()));
        assert_eq!(history.close(&keys(&["a", "c"]), Some(&"a".into()), &"a".into()), Some("c".into()));
    }

    #[test]
    fn a_tab_moves_one_place_and_not_past_the_ends() {
        // `None` would be a keystroke that does not parse.
        let shift = |keys: &'static str, at, count| Keystroke::parse(keys).ok().map(|stroke| shift_to(&stroke, at, count));
        assert_eq!(shift("ctrl-shift-pageup", 1, 3), Some(Some(0)));
        assert_eq!(shift("ctrl-shift-pageup", 0, 3), Some(None));
        assert_eq!(shift("ctrl-shift-pagedown", 1, 3), Some(Some(2)));
        assert_eq!(shift("ctrl-shift-pagedown", 2, 3), Some(None));
        assert_eq!(shift("ctrl-pagedown", 1, 3), Some(None));
        assert_eq!(shift("ctrl-shift-left", 1, 3), Some(None));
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
