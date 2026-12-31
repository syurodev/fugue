//! The pure part of the context menu (FUG-450): its rows, its size, where it stands and where the arrows go.

use gpui::SharedString;
use gpui_kit_assets::IconName as Lucide;

use crate::theme::ROW_H;
use crate::{PANEL_PAD, PANEL_ROW2_H};

/// The room a separator takes: a hairline with space around it.
pub(crate) const SEPARATOR_H: f32 = 9.0;
/// The menu's width, in design pixels.
pub(crate) const MENU_W: f32 = 260.0;
/// How far the menu stays from the window's edges.
pub(crate) const MARGIN: f32 = 8.0;

/// One action of a menu.
pub struct MenuItem {
    pub id: SharedString,
    pub label: SharedString,
    pub icon: Option<Lucide>,
    /// The chord that does the same, as words. The menu binds nothing.
    pub hint: Option<SharedString>,
    /// Why it cannot be picked. The reason is written under the label.
    pub disabled: Option<SharedString>,
    /// Takes something away: drawn in the danger colour.
    pub destructive: bool,
}

impl MenuItem {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), icon: None, hint: None, disabled: None, destructive: false }
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn disabled(mut self, why: impl Into<SharedString>) -> Self {
        self.disabled = Some(why.into());
        self
    }

    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }
}

pub enum MenuEntry {
    Item(MenuItem),
    Separator,
    /// What the rows below act on: said, never picked. The end of a long one is kept.
    Heading(SharedString),
}

impl From<MenuItem> for MenuEntry {
    fn from(item: MenuItem) -> Self {
        Self::Item(item)
    }
}

impl MenuEntry {
    pub(crate) fn height(&self) -> f32 {
        match self {
            Self::Separator => SEPARATOR_H,
            Self::Heading(_) => ROW_H,
            Self::Item(item) if item.disabled.is_some() => PANEL_ROW2_H,
            Self::Item(_) => ROW_H,
        }
    }

    pub(crate) fn pickable(&self) -> bool {
        matches!(self, Self::Item(item) if item.disabled.is_none())
    }
}

/// The natural height of the whole menu, in design pixels.
pub(crate) fn menu_height(entries: &[MenuEntry]) -> f32 {
    2.0 * PANEL_PAD + entries.iter().map(MenuEntry::height).sum::<f32>()
}

/// Which way the arrows go.
#[derive(Clone, Copy)]
pub(crate) enum Step {
    Next,
    Previous,
    First,
    Last,
}

/// The row the arrows land on from `at`, wrapping round and passing over what cannot be picked.
pub(crate) fn step(pickable: &[bool], at: Option<usize>, step: Step) -> Option<usize> {
    let count = pickable.len();
    let (start, back) = match (step, at) {
        (Step::First, _) | (Step::Next, None) => (0, false),
        (Step::Last, _) | (Step::Previous, None) => (count.checked_sub(1)?, true),
        (Step::Next, Some(at)) => (at + 1, false),
        (Step::Previous, Some(at)) => (at + count - 1, true),
    };
    (0..count).map(|n| (start + if back { count - n } else { n }) % count).find(|&ix| pickable[ix])
}

/// Where a menu of `size` opened at `at` stands inside `viewport`, all in screen pixels: its corner at the point,
/// growing down and right; on the other side of the point when that would leave the window; and held inside it.
/// Returns the corner and the height, which is cut to the window's.
pub(crate) fn place(at: (f32, f32), size: (f32, f32), viewport: (f32, f32), margin: f32) -> ((f32, f32), f32) {
    let axis = |at: f32, size: f32, room: f32| {
        let flipped = if at + size > room - margin && at - size >= margin { at - size } else { at };
        flipped.min(room - margin - size).max(margin)
    };
    let height = size.1.min(viewport.1 - 2.0 * margin);
    ((axis(at.0, size.0, viewport.0), axis(at.1, height, viewport.1)), height)
}

#[cfg(test)]
#[path = "menu_model_tests.rs"]
mod tests;
