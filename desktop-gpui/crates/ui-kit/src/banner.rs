//! Inline status banners built strictly from [`Tokens`] and Lucide icons.
//!
//! Each [`BannerTone`] pairs a semantic soft tint with a distinct default icon so
//! status is never communicated by colour alone (Apple HIG).

use gpui::prelude::*;
use gpui::{div, AnyElement, App, ClickEvent, ElementId, FontWeight, SharedString, Window};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;

use crate::controls::{row_icon_button, CONTROL_H_COMPACT};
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

#[path = "banner_quiet.rs"]
mod quiet_look;

/// A soft-tinted, bordered inline message banner with an optional title, body, action buttons and dismiss button.
#[derive(IntoElement)]
pub struct Banner {
    tone: BannerTone,
    icon: Option<Lucide>,
    title: Option<SharedString>,
    message: SharedString,
    action: Option<BannerAction>,
    trailing: Option<AnyElement>,
    body: Option<AnyElement>,
    dismiss: Option<BannerAction>,
    inert: bool,
    quiet: bool,
}

impl Banner {
    pub fn new(tone: BannerTone, message: impl Into<SharedString>) -> Self {
        let message = message.into();
        let (inert, quiet) = (false, false);
        Self { tone, icon: None, title: None, message, action: None, trailing: None, body: None, dismiss: None, inert, quiet }
    }

    /// On the surface of the app's other cards, with the tone on the icon alone (`banner_quiet.rs`).
    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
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

    /// What stands under the text, as wide as the text.
    pub fn body(mut self, body: impl IntoElement) -> Self {
        self.body = Some(body.into_any_element());
        self
    }

    /// A button at the end of the first line that closes the banner. `label` is what it says to a screen reader and
    /// in its tooltip.
    pub fn on_dismiss(
        mut self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.dismiss = Some(BannerAction { id: id.into(), label: label.into(), on_click: Box::new(on_click) });
        self
    }

    /// With `inert` the banner's `action` and dismiss button are drawn as they are but take no press and no key: for a
    /// banner that is leaving.
    /// What is in `trailing` and `body` is the caller's to make so.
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
        if self.quiet {
            return quiet_look::draw(self, cx);
        }
        let t = Tokens::of(cx);
        let pair = self.tone.tone(t);
        let icon_name = self.icon.unwrap_or_else(|| self.tone.default_icon());

        let has_title = self.title.is_some();
        let mut text = v_flex().flex_1().min_w_0().gap(px(GAP_TIGHT));
        if let Some(title) = self.title {
            text = text.child(div().text_size(px(TEXT_BODY)).font_weight(FontWeight::MEDIUM).text_color(pair.fg).child(title));
        }
        if !self.message.is_empty() {
            text = text.child(div().text_size(px(TEXT_SM)).text_color(t.fg).child(self.message));
        }
        // A banner of more than its words reads from the top.
        let tall = has_title || self.body.is_some();
        if let Some(body) = self.body {
            text = text.child(div().w_full().min_w_0().mt(px(GAP_TIGHT)).child(body));
        }

        let mut icon_el = lucide(icon_name, ICON_MD, cx).text_color(pair.fg).flex_shrink_0();
        if tall {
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
        row = if tall { row.items_start() } else { row.items_center() };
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

        if let Some(dismiss) = self.dismiss {
            let (on_click, inert) = (dismiss.on_click, self.inert);
            let button = row_icon_button(dismiss.id, Lucide::X, dismiss.label.clone(), cx, move |event, window, cx| {
                if !inert {
                    on_click(event, window, cx)
                }
            });
            let button = button.tooltip(dismiss.label).tab_stop(!inert);
            // The button is taller than a line of text: drawn up a little, it stands on the first one.
            row = row.child(div().flex_shrink_0().when(tall, |el| el.mt(px(-3.0))).child(button));
        }

        row.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui::{KeyDownEvent, KeyUpEvent, Keystroke, TestAppContext};

    use super::*;

    struct Host {
        closed: Rc<Cell<u32>>,
        inert: bool,
        quiet: bool,
    }

    impl gpui::Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            let closed = self.closed.clone();
            let banner = Banner::new(BannerTone::Info, "Words").body("under them").inert(self.inert);
            let banner = if self.quiet { banner.quiet() } else { banner };
            banner.on_dismiss("close", "Dismiss", move |_, _, _| closed.set(closed.get() + 1))
        }
    }

    /// How often the dismiss callback runs for a press of Enter with the keyboard sent to the banner, and for a click
    /// at the end of its first line, where the button stands.
    fn pressed(inert: bool, quiet: bool, cx: &mut TestAppContext) -> (u32, u32) {
        let closed = Rc::new(Cell::new(0));
        let host = Host { closed: closed.clone(), inert, quiet };
        let (_, cx) = cx.add_window_view(|_, _| host);
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.focus_next(cx);
            window.draw(cx).clear(cx);
        });
        let keystroke = Keystroke::parse("enter").unwrap();
        cx.simulate_event(KeyDownEvent { keystroke: keystroke.clone(), is_held: false, prefer_character_input: false });
        cx.simulate_event(KeyUpEvent { keystroke });
        let by_key = closed.replace(0);
        let width = cx.update(|window, _| window.viewport_size().width);
        cx.simulate_click(gpui::point(width - gpui::px(24.0), gpui::px(20.0)), gpui::Modifiers::default());
        (by_key, closed.get())
    }

    #[gpui::test]
    fn the_dismiss_button_takes_the_keyboard_and_the_pointer_and_neither_on_a_banner_that_is_leaving(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::apply(gpui_component::ThemeMode::Dark, cx);
        });
        for quiet in [false, true] {
            assert_eq!((pressed(false, quiet, cx), pressed(true, quiet, cx)), ((1, 1), (0, 0)), "quiet: {quiet}");
        }
    }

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
        assert!(banner.action.is_none() && banner.trailing.is_none() && banner.body.is_none() && banner.dismiss.is_none());
    }

    #[test]
    fn trailing_actions_are_kept_next_to_the_single_action() {
        let banner = Banner::new(BannerTone::Info, "Stopped").action("one", "Retry", |_, _, _| {}).trailing(div());
        assert!(banner.action.is_some() && banner.trailing.is_some());
    }
}
