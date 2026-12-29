//! Tab switchers built strictly from [`Tokens`] matching shadcn v4 Tabs:
//! - [`SegmentedTabs`]: inline compact segmented control (`CONTROL_H_COMPACT` = 30 px).
//! - [`ToolbarTabs`]: horizontal toolbar tab switcher (`TOOLBAR_TAB_MIN_H` = 30 px inside a 36 px track).

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{div, App, ElementId, FontWeight, SharedString, Window};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{h_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size};
use gpui_kit_assets::IconName as Lucide;

use crate::controls::CONTROL_H_COMPACT;
use crate::px;
use crate::theme::{Tokens, RADIUS_CONTROL, RADIUS_MD, TEXT_BODY, TEXT_SM};
use crate::widgets::ICON_SM;

/// Callback invoked when a tab is selected (borrowed so it plugs straight into `cx.listener`).
type SelectCallback<T> = Rc<dyn Fn(&T, &mut Window, &mut App) + 'static>;

/// Minimum comfortable hit height for toolbar tabs (`CONTROL_H_COMPACT` = 30 px, 36 px total bar).
pub const TOOLBAR_TAB_MIN_H: f32 = CONTROL_H_COMPACT;
/// Disabled opacity applied to non-interactive tab items.
const DISABLED_OPACITY: f32 = 0.5;
/// Subtle active-pill border alpha in Dark mode (matches shadcn's crisp dark trigger outline).
pub(crate) const DARK_ACTIVE_BORDER_ALPHA: f32 = 0.22;

/// A single item inside [`SegmentedTabs`] or [`ToolbarTabs`].
#[derive(Clone, Debug)]
pub struct TabItem<T> {
    pub value: T,
    pub id: ElementId,
    pub label: SharedString,
    pub icon: Option<Lucide>,
    pub disabled: bool,
    pub tooltip: Option<SharedString>,
    /// The label is the accessible name alone: the item is drawn as its icon.
    pub icon_only: bool,
}

impl<T> TabItem<T> {
    pub fn new(value: T, id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self { value, id: id.into(), label: label.into(), icon: None, disabled: false, tooltip: None, icon_only: false }
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Shown on hover; on a disabled item it says why.
    pub fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    pub fn icon_only(mut self) -> Self {
        self.icon_only = true;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

struct TabStripStyle {
    item_h: f32,
    text_size: f32,
    compact_px: bool,
}

fn render_tab_strip<T: PartialEq + Clone + 'static>(
    id: ElementId,
    items: Vec<TabItem<T>>,
    selected: T,
    on_select: SelectCallback<T>,
    style: TabStripStyle,
    cx: &App,
) -> impl IntoElement {
    let t = Tokens::of(cx);
    let is_dark = cx.theme().mode.is_dark();

    let mut track = h_flex().id(id).min_w_0().flex_wrap().items_center().gap(px(2.0)).p(px(3.0)).rounded(px(RADIUS_MD)).bg(t.fill_soft);

    for item in items {
        let active = item.value == selected;
        let disabled = item.disabled;
        let fg = if active { t.fg } else { t.fg_muted };
        let label = item.label.clone();

        let mut content = h_flex().items_center().justify_center().gap_1p5();
        if let Some(icon) = item.icon {
            content = content.child(Icon::new(icon).with_size(Size::Size(px(ICON_SM))).text_color(fg).flex_shrink_0());
        }
        if !item.icon_only {
            content = content.child(div().text_size(px(style.text_size)).font_weight(FontWeight::MEDIUM).text_color(fg).child(item.label));
        }

        let mut tab = Button::new(item.id)
            .ghost()
            .h(px(style.item_h))
            .rounded(px(RADIUS_CONTROL))
            .border_1()
            .accessibility_label(label)
            .disabled(disabled)
            .child(content);

        // An icon alone takes the square an icon button has.
        tab = match (item.icon_only, style.compact_px) {
            (true, _) => tab.w(px(style.item_h)),
            (false, true) => tab.px_2p5(),
            (false, false) => tab.px_3p5(),
        };
        if let Some(tooltip) = item.tooltip {
            tab = tab.tooltip(tooltip);
        }

        if active {
            if is_dark {
                tab = tab.bg(t.fill_soft).border_color(t.fg.opacity(DARK_ACTIVE_BORDER_ALPHA));
            } else {
                tab = tab.bg(t.canvas_bg).border_color(t.border_subtle);
            }
        } else {
            tab = tab.border_color(t.pill_border);
        }

        if disabled {
            tab = tab.opacity(DISABLED_OPACITY);
        } else {
            let on_select = on_select.clone();
            let value = item.value;
            tab = tab.on_click(move |_, window, cx| on_select(&value, window, cx));
        }

        track = track.child(tab);
    }

    track
}

/// Inline segmented tab bar (borderless `t.fill_soft` track, elevated active pill).
#[derive(IntoElement)]
pub struct SegmentedTabs<T: PartialEq + Clone + 'static> {
    id: ElementId,
    items: Vec<TabItem<T>>,
    selected: T,
    on_select: SelectCallback<T>,
}

impl<T: PartialEq + Clone + 'static> SegmentedTabs<T> {
    pub fn new(
        id: impl Into<ElementId>,
        items: impl IntoIterator<Item = TabItem<T>>,
        selected: T,
        on_select: impl Fn(&T, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self { id: id.into(), items: items.into_iter().collect(), selected, on_select: Rc::new(on_select) }
    }
}

impl<T: PartialEq + Clone + 'static> RenderOnce for SegmentedTabs<T> {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        render_tab_strip(
            self.id,
            self.items,
            self.selected,
            self.on_select,
            TabStripStyle { item_h: CONTROL_H_COMPACT, text_size: TEXT_SM, compact_px: true },
            cx,
        )
    }
}

/// shadcn-style horizontal toolbar tab switcher (borderless `t.fill_soft` track, 36 px total height).
#[derive(IntoElement)]
pub struct ToolbarTabs<T: PartialEq + Clone + 'static> {
    id: ElementId,
    items: Vec<TabItem<T>>,
    selected: T,
    on_select: SelectCallback<T>,
}

impl<T: PartialEq + Clone + 'static> ToolbarTabs<T> {
    pub fn new(
        id: impl Into<ElementId>,
        items: impl IntoIterator<Item = TabItem<T>>,
        selected: T,
        on_select: impl Fn(&T, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self { id: id.into(), items: items.into_iter().collect(), selected, on_select: Rc::new(on_select) }
    }
}

impl<T: PartialEq + Clone + 'static> RenderOnce for ToolbarTabs<T> {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        render_tab_strip(
            self.id,
            self.items,
            self.selected,
            self.on_select,
            TabStripStyle { item_h: TOOLBAR_TAB_MIN_H, text_size: TEXT_BODY, compact_px: false },
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_item_builder_sets_optional_fields() {
        let item = TabItem::new("general", "tab-general", "General").icon(Lucide::Settings).disabled(true);
        assert_eq!(item.value, "general");
        assert_eq!(item.label.as_ref(), "General");
        assert!(matches!(item.icon, Some(Lucide::Settings)));
        assert!(item.disabled);
    }

    #[test]
    fn tab_heights_meet_comfortable_hit_targets() {
        const { assert!(CONTROL_H_COMPACT >= 28.0) };
        const { assert!(TOOLBAR_TAB_MIN_H >= 28.0) };
    }
}
