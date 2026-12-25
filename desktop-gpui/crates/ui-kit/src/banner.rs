//! Inline status banners built strictly from [`Tokens`] and Lucide icons.
//!
//! Each [`BannerTone`] pairs a semantic soft tint with a distinct default icon so
//! status is never communicated by colour alone (Apple HIG).

use gpui::prelude::*;
use gpui::{div, AnyElement, App, ClickEvent, ElementId, FontWeight, SharedString, Window};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;

use crate::controls::CONTROL_H_COMPACT;
use crate::px;
use crate::theme::{Tokens, Tone, GAP_TIGHT, RADIUS_CONTROL, RADIUS_ROW, TEXT_BODY, TEXT_SM};
use crate::widgets::{lucide, ICON_MD};

type ActionCallback = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Semantic tone of a [`Banner`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BannerTone {
    Info,
    Warning,
    Danger,
    Success,
}

impl BannerTone {
    /// Returns the distinct Lucide icon paired with this tone.
    pub fn default_icon(self) -> Lucide {
        match self {
            Self::Info => Lucide::Info,
            Self::Warning => Lucide::TriangleAlert,
            Self::Danger => Lucide::CircleAlert,
            Self::Success => Lucide::CircleCheck,
        }
    }

    /// Resolves the background/foreground token pair for this tone.
    pub fn tone(self, tokens: &Tokens) -> Tone {
        match self {
            Self::Info => tokens.tone_info,
            Self::Warning => tokens.tone_warning,
            Self::Danger => tokens.tone_danger,
            Self::Success => tokens.tone_success,
        }
    }
}

struct BannerAction {
    id: ElementId,
    label: SharedString,
    on_click: ActionCallback,
}

/// A soft-tinted, bordered inline message banner with an optional title and action button.
#[derive(IntoElement)]
pub struct Banner {
    tone: BannerTone,
    icon: Option<Lucide>,
    title: Option<SharedString>,
    message: SharedString,
    action: Option<BannerAction>,
    trailing: Option<AnyElement>,
    inert: bool,
}

impl Banner {
    pub fn new(tone: BannerTone, message: impl Into<SharedString>) -> Self {
        Self { tone, icon: None, title: None, message: message.into(), action: None, trailing: None, inert: false }
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn action(
        mut self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some(BannerAction { id: id.into(), label: label.into(), on_click: Box::new(on_click) });
        self
    }

    /// With `inert` the banner's `action` is drawn as it is but takes no press and no key: for a banner that is leaving.
    pub fn inert(mut self, inert: bool) -> Self {
        self.inert = inert;
        self
    }

    /// Several actions at once (a row of Kit-helper buttons): the banner stays one calm block and the buttons wrap under the
    /// text when the slot is narrow. When `action` is set as well, both are drawn, `action` first.
    pub fn trailing(mut self, actions: impl IntoElement) -> Self {
        self.trailing = Some(actions.into_any_element());
        self
    }
}

impl RenderOnce for Banner {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::of(cx);
        let pair = self.tone.tone(t);
        let icon_name = self.icon.unwrap_or_else(|| self.tone.default_icon());

        let has_title = self.title.is_some();
        let mut text = v_flex().flex_1().min_w_0().gap(px(GAP_TIGHT));
        if let Some(title) = self.title {
            text = text.child(div().text_size(px(TEXT_BODY)).font_weight(FontWeight::MEDIUM).text_color(pair.fg).child(title));
        }
        text = text.child(div().text_size(px(TEXT_SM)).text_color(t.fg).child(self.message));

        let mut icon_el = lucide(icon_name, ICON_MD, cx).text_color(pair.fg).flex_shrink_0();
        if has_title {
            icon_el = icon_el.mt(px(1.0));
        }

        let mut row = h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap_3()
            .px_3()
            .py_2p5()
            .rounded(px(RADIUS_ROW))
            .border_1()
            .border_color(pair.fg.opacity(0.22))
            .bg(pair.bg);
        row = if has_title { row.items_start() } else { row.items_center() };
        row = row.child(icon_el).child(text);

        if let Some(action) = self.action {
            let on_click = action.on_click;
            let btn = Button::new(action.id)
                .ghost()
                .h(px(CONTROL_H_COMPACT))
                .px_3()
                .rounded(px(RADIUS_CONTROL))
                .bg(t.canvas_bg)
                .border_1()
                .border_color(pair.fg.opacity(0.35))
                .accessibility_label(action.label.clone())
                .child(div().text_size(px(TEXT_SM)).font_weight(FontWeight::MEDIUM).text_color(pair.fg).child(action.label))
                .tab_stop(!self.inert)
                .when(!self.inert, |el| el.on_click(move |event, window, cx| on_click(event, window, cx)));
            row = row.child(div().flex_shrink_0().self_center().child(btn));
        }

        if let Some(trailing) = self.trailing {
            row = row.child(div().flex_shrink_0().self_center().child(trailing));
        }

        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn banner_tones_have_distinct_default_icons() {
        let icons = [
            BannerTone::Info.default_icon(),
            BannerTone::Warning.default_icon(),
            BannerTone::Danger.default_icon(),
            BannerTone::Success.default_icon(),
        ];
        assert!(matches!(icons[0], Lucide::Info));
        assert!(matches!(icons[1], Lucide::TriangleAlert));
        assert!(matches!(icons[2], Lucide::CircleAlert));
        assert!(matches!(icons[3], Lucide::CircleCheck));
    }

    #[test]
    fn banner_builder_stores_optional_fields() {
        let banner = Banner::new(BannerTone::Warning, "Disk space low").title("Storage").icon(Lucide::HardDrive);
        assert_eq!(banner.tone, BannerTone::Warning);
        assert_eq!(banner.title.as_deref(), Some("Storage"));
        assert_eq!(banner.message.as_ref(), "Disk space low");
        assert!(matches!(banner.icon, Some(Lucide::HardDrive)));
        assert!(banner.action.is_none() && banner.trailing.is_none());
    }

    #[test]
    fn trailing_actions_are_kept_next_to_the_single_action() {
        let banner = Banner::new(BannerTone::Info, "Stopped").action("one", "Retry", |_, _, _| {}).trailing(div());
        assert!(banner.action.is_some() && banner.trailing.is_some());
    }
}
