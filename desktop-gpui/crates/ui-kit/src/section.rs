//! Grouped layout primitives: [`SectionCard`], [`SettingRow`], and [`EmptyState`].
//!
//! All surfaces, borders, and text colours come strictly from [`Tokens`].

use gpui::prelude::*;
use gpui::{div, AnyElement, App, FontWeight, SharedString, Window};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;

use crate::px;
use crate::theme::{Tokens, GAP_TIGHT, RADIUS_CARD, TEXT_BODY, TEXT_SM};
use crate::widgets::{lucide, ICON_MD};

/// Size of the icon container inside [`EmptyState`].
const EMPTY_ICON_BOX: f32 = 40.0;
/// The narrowest a setting's label and helper get before its control wraps under them.
const TEXT_MIN_W: f32 = 200.0;
/// Maximum readable width of the description inside [`EmptyState`].
const EMPTY_DESC_MAX_W: f32 = 360.0;

/// A single row inside a [`SectionCard`]: leading icon + title/helper on the left,
/// optional control pinned on the right. Wraps gracefully on narrow viewports.
#[derive(IntoElement)]
pub struct SettingRow {
    icon: Option<Lucide>,
    label: SharedString,
    description: Option<SharedString>,
    control: Option<AnyElement>,
}

impl SettingRow {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self { icon: None, label: label.into(), description: None, control: None }
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn control(mut self, control: impl IntoElement) -> Self {
        self.control = Some(control.into_any_element());
        self
    }
}

impl RenderOnce for SettingRow {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::of(cx);

        let mut text = v_flex().flex_1().min_w_0().gap(px(GAP_TIGHT));
        text = text.child(div().text_size(px(TEXT_BODY)).font_weight(FontWeight::MEDIUM).text_color(t.fg).child(self.label));
        if let Some(description) = self.description {
            text = text.child(div().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(description));
        }

        // The text keeps a readable width; a control that no longer fits beside it goes under it.
        let mut left = h_flex().flex_1().min_w(px(TEXT_MIN_W)).items_center().gap_3();
        if let Some(icon) = self.icon {
            left = left.child(lucide(icon, ICON_MD, cx).flex_shrink_0());
        }
        left = left.child(text);

        let mut row = h_flex().w_full().min_w_0().flex_wrap().items_center().justify_between().gap_3().child(left);
        if let Some(control) = self.control {
            row = row.child(div().flex_shrink_0().child(control));
        }
        row
    }
}

/// A bordered card with a header and either divided [`SettingRow`]s, arbitrary children, or both.
#[derive(IntoElement)]
pub struct SectionCard {
    icon: Option<Lucide>,
    title: SharedString,
    description: Option<SharedString>,
    trailing: Option<AnyElement>,
    rows: Vec<SettingRow>,
    children: Vec<AnyElement>,
}

impl SectionCard {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self { icon: None, title: title.into(), description: None, trailing: None, rows: Vec::new(), children: Vec::new() }
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn trailing(mut self, trailing: impl IntoElement) -> Self {
        self.trailing = Some(trailing.into_any_element());
        self
    }

    pub fn rows(mut self, rows: impl IntoIterator<Item = SettingRow>) -> Self {
        self.rows.extend(rows);
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = impl IntoElement>) -> Self {
        self.children.extend(children.into_iter().map(IntoElement::into_any_element));
        self
    }
}

impl RenderOnce for SectionCard {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::of(cx);
        let divider = || div().w_full().h(px(1.0)).bg(t.border_subtle);

        let mut heading_text = v_flex().flex_1().min_w_0().gap(px(GAP_TIGHT));
        heading_text =
            heading_text.child(div().text_size(px(TEXT_BODY)).font_weight(FontWeight::MEDIUM).text_color(t.fg).child(self.title));
        if let Some(description) = self.description {
            heading_text = heading_text.child(div().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(description));
        }

        let mut heading_left = h_flex().flex_1().min_w_0().items_center().gap_3();
        if let Some(icon) = self.icon {
            heading_left = heading_left.child(lucide(icon, ICON_MD, cx).flex_shrink_0());
        }
        heading_left = heading_left.child(heading_text);

        let mut header = h_flex().w_full().min_w_0().flex_wrap().items_center().justify_between().gap_3().px_4().py_3().child(heading_left);
        if let Some(trailing) = self.trailing {
            header = header.child(div().flex_shrink_0().child(trailing));
        }

        let mut card = v_flex()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .rounded(px(RADIUS_CARD))
            .border_1()
            .border_color(t.border_subtle)
            .bg(t.surface_base)
            .child(header);

        let has_rows = !self.rows.is_empty();
        let has_children = !self.children.is_empty();

        if has_rows {
            for row in self.rows {
                card = card.child(divider()).child(div().w_full().min_w_0().px_4().py_3().child(row));
            }
        }

        if has_children {
            let mut body = v_flex().w_full().min_w_0().gap_3().p_4();
            for child in self.children {
                body = body.child(child);
            }
            card = card.child(divider()).child(body);
        }

        card
    }
}

/// Centered placeholder for an empty list, pane, or search result.
#[derive(IntoElement)]
pub struct EmptyState {
    icon: Lucide,
    title: SharedString,
    description: Option<SharedString>,
    action: Option<AnyElement>,
}

impl EmptyState {
    pub fn new(icon: Lucide, title: impl Into<SharedString>) -> Self {
        Self { icon, title: title.into(), description: None, action: None }
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }
}

impl RenderOnce for EmptyState {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::of(cx);

        let badge = h_flex()
            .w(px(EMPTY_ICON_BOX))
            .h(px(EMPTY_ICON_BOX))
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .rounded(px(RADIUS_CARD))
            .border_1()
            .border_color(t.border_subtle)
            .bg(t.fill_soft)
            .child(lucide(self.icon, ICON_MD, cx));

        let mut col = v_flex().w_full().min_w_0().items_center().justify_center().gap_3().px_6().py_8().child(badge).child(
            div().w_full().text_size(px(TEXT_BODY)).font_weight(FontWeight::MEDIUM).text_color(t.fg).text_center().child(self.title),
        );

        if let Some(description) = self.description {
            col = col.child(
                div().w_full().max_w(px(EMPTY_DESC_MAX_W)).text_size(px(TEXT_SM)).text_color(t.fg_muted).text_center().child(description),
            );
        }

        if let Some(action) = self.action {
            col = col.child(div().pt_1().child(action));
        }

        col
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setting_row_builder_preserves_metadata() {
        let row = SettingRow::new("Theme").icon(Lucide::Palette).description("Follow system appearance");
        assert_eq!(row.label.as_ref(), "Theme");
        assert_eq!(row.description.as_deref(), Some("Follow system appearance"));
        assert!(matches!(row.icon, Some(Lucide::Palette)));
        assert!(row.control.is_none());
    }

    #[test]
    fn section_card_builder_accumulates_rows() {
        let card =
            SectionCard::new("General").description("Workspace defaults").rows([SettingRow::new("Language"), SettingRow::new("Updates")]);
        assert_eq!(card.title.as_ref(), "General");
        assert_eq!(card.rows.len(), 2);
        assert!(card.children.is_empty());
    }

    #[test]
    fn empty_state_builder_preserves_metadata() {
        let empty = EmptyState::new(Lucide::Inbox, "No messages").description("New notifications will appear here.");
        assert_eq!(empty.title.as_ref(), "No messages");
        assert_eq!(empty.description.as_deref(), Some("New notifications will appear here."));
    }
}
