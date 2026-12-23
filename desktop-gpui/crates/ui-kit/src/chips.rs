//! The composer's pill-shaped controls (FUG-578): the chip that opens a panel, the round button that is what Enter does,
//! and a segmented control whose highlight slides. Sizes and radii come from the control scale.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{div, relative, App, ElementId, SharedString, Window};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::tooltip::Tooltip;
use gpui_component::ActiveTheme as _;
use gpui_component::{h_flex, Disableable as _, Icon, Sizable as _, Size};
use gpui_kit_assets::IconName as Lucide;

use crate::controls::{button, ButtonKind, ControlSize, CONTROL_H};
use crate::px;
use crate::theme::{Tokens, RADIUS_CONTROL, RADIUS_MD, ROW_H, TEXT_BODY, TEXT_CAPTION, TEXT_SM};
use crate::widgets::{ICON_MD, ICON_SM};

/// The height of one segment of a `sliding_segments` track, and the track's inset around it.
pub const SEGMENT_H: f32 = 28.0;
pub const SEGMENT_INSET: f32 = 3.0;

/// A ghost pill that opens something: the caller adds its icon, words and tooltip. `open` keeps it lit while what it
/// opened is out.
pub fn chip(id: impl Into<ElementId>, label: impl Into<SharedString>, open: bool, cx: &App) -> Button {
    let t = Tokens::of(cx);
    Button::new(id)
        .ghost()
        .h(px(CONTROL_H))
        .px(px(ControlSize::Default.padding_x()))
        .rounded_full()
        .accessibility_label(label)
        .when(open, |el| el.bg(t.fill_soft))
}

/// A round button of the control height whose face cross-fades: every face is drawn, at its own opacity.
pub fn round_button(id: impl Into<ElementId>, kind: ButtonKind, faces: &[(Lucide, f32)], label: impl Into<SharedString>) -> Button {
    let side = px(CONTROL_H);
    let glyphs = faces
        .iter()
        .filter(|(_, alpha)| *alpha > 0.0)
        .map(|(name, alpha)| div().absolute().top_0().left_0().opacity(*alpha).child(Icon::new(*name).with_size(Size::Size(px(ICON_MD)))));
    let face = div().relative().size(px(ICON_MD)).children(glyphs);
    let label: SharedString = label.into();
    let button = Button::new(id);
    let button = match kind {
        ButtonKind::Primary => button.primary(),
        ButtonKind::Danger => button.danger(),
        ButtonKind::Secondary | ButtonKind::Bordered => button.secondary(),
        ButtonKind::Ghost => button.ghost(),
    };
    button.w(side).h(side).rounded_full().accessibility_label(label).child(face)
}

/// A row of a composer menu: its words, a short note at the right and the check of the one in use. A button, so it takes
/// Tab, Enter and Space; `cursor` washes the row the arrows stand on.
pub fn option_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    note: impl Into<SharedString>,
    checked: bool,
    cursor: bool,
    enabled: bool,
    cx: &App,
) -> Button {
    let t = Tokens::of(cx);
    let (label, note): (SharedString, SharedString) = (label.into(), note.into());
    let check = div()
        .w(px(ICON_SM))
        .flex_shrink_0()
        .when(checked, |el| el.child(Icon::new(Lucide::Check).with_size(Size::Size(px(ICON_SM))).text_color(t.status_info)));
    let face = h_flex()
        .w_full()
        .gap_2()
        .items_center()
        .text_size(px(TEXT_BODY))
        .text_color(if enabled { t.fg } else { t.fg_subtle })
        .child(check)
        .child(div().flex_1().min_w_0().truncate().child(label.clone()))
        .when(!note.is_empty(), |el| el.child(div().text_size(px(TEXT_CAPTION)).text_color(t.fg_muted).child(note)));
    Button::new(id)
        .ghost()
        .w_full()
        .h(px(ROW_H))
        .flex_shrink_0()
        .px_2()
        .rounded(px(RADIUS_CONTROL))
        .accessibility_label(label)
        .disabled(!enabled)
        .when(cursor, |el| el.bg(t.fill_soft))
        .child(face)
}

/// What a row of a caret menu (FUG-579) shows.
pub struct MenuRow {
    pub icon: Option<Lucide>,
    pub title: SharedString,
    /// The line about it, muted, at the right end.
    pub detail: SharedString,
    /// Why the row cannot be picked; a row with a reason is off.
    pub reason: SharedString,
    pub enabled: bool,
}

/// A row of a caret menu: an icon, a name in the code face, a detail and, for a row that is off, why. `cursor` washes the
/// row the arrows stand on. The field keeps the keyboard: the row takes the pointer only.
pub fn menu_row(id: impl Into<ElementId>, row: MenuRow, cursor: bool, cx: &App) -> Button {
    let t = Tokens::of(cx);
    let MenuRow { icon, title, detail, reason, enabled } = row;
    let spoken: SharedString = match (detail.is_empty(), reason.is_empty()) {
        (_, false) => format!("{title}, unavailable: {reason}").into(),
        (false, true) => format!("{title}, {detail}").into(),
        (true, true) => title.clone(),
    };
    let note = |text: SharedString| div().text_size(px(TEXT_SM)).text_color(t.fg_muted).truncate().child(text);
    let face = h_flex()
        .w_full()
        .gap_2()
        .items_center()
        .text_size(px(TEXT_BODY))
        .children(icon.map(|icon| Icon::new(icon).with_size(Size::Size(px(ICON_SM))).text_color(t.icon_muted).flex_shrink_0()))
        .child(
            // The name keeps its width before the detail does.
            div()
                .max_w(relative(0.6))
                .flex_shrink_0()
                .truncate()
                .font_family(cx.theme().mono_font_family.clone())
                .text_color(if enabled { t.fg } else { t.fg_subtle })
                .child(title),
        )
        .child(h_flex().flex_1().min_w_0().justify_end().when(!detail.is_empty(), |el| el.child(note(detail))))
        .when(!reason.is_empty(), |el| el.child(div().flex_shrink_0().child(note(reason))));
    Button::new(id)
        .ghost()
        .w_full()
        .h(px(ROW_H))
        .flex_shrink_0()
        .px_2()
        .rounded(px(RADIUS_CONTROL))
        .accessibility_label(spoken)
        .disabled(!enabled)
        .when(cursor, |el| el.bg(t.fill_soft))
        .child(face)
}

/// A row of a searched list in a panel (FUG-581): the caller's own lines at a fixed height. A button, so it takes Tab,
/// Enter and Space; `cursor` washes the row the arrows stand on.
pub fn list_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    height: f32,
    cursor: bool,
    face: impl IntoElement,
    cx: &App,
) -> Button {
    let t = Tokens::of(cx);
    Button::new(id)
        .ghost()
        .w_full()
        .h(px(height))
        .flex_shrink_0()
        .px_2()
        .rounded(px(RADIUS_CONTROL))
        .accessibility_label(label)
        .when(cursor, |el| el.bg(t.fill_soft))
        .child(div().w_full().min_w_0().child(face))
}

/// One segment of `sliding_segments`.
pub struct Segment {
    pub label: SharedString,
    /// Why it cannot be picked, shown as a tooltip.
    pub off: Option<SharedString>,
}

/// A segmented control of equal segments with one highlight that the caller slides: `thumb` is its place in segments,
/// usually a `Tween` of the selected index.
pub fn sliding_segments(
    id: &'static str,
    segments: Vec<Segment>,
    selected: Option<usize>,
    thumb: f32,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let t = Tokens::of(cx);
    let count = segments.len().max(1) as f32;
    let on_select = Rc::new(on_select);
    let highlight = selected.map(|_| {
        div()
            .absolute()
            .top_0()
            .h_full()
            .left(relative(thumb / count))
            .w(relative(1.0 / count))
            .rounded(px(RADIUS_CONTROL))
            .bg(t.selected_wash)
    });
    let items = segments.into_iter().enumerate().map(|(ix, segment)| {
        let active = selected == Some(ix);
        let color = if active { t.fg } else { t.fg_muted };
        let on_select = on_select.clone();
        let item = button((id, ix), "", ButtonKind::Ghost, ControlSize::Compact)
            .w_full()
            .h(px(SEGMENT_H))
            .px_0()
            .accessibility_label(segment.label.clone())
            .child(div().text_size(px(TEXT_SM)).text_color(color).truncate().child(segment.label))
            .disabled(segment.off.is_some())
            .on_click(move |_, window, cx| on_select(ix, window, cx));
        let holder = div().id((id, ix)).flex_1().min_w_0().when(segment.off.is_some(), |el| el.opacity(0.5));
        match segment.off {
            Some(why) => holder.tooltip(move |window, cx| Tooltip::new(why.clone()).build(window, cx)).child(item),
            None => holder.child(item),
        }
    });
    div()
        .w_full()
        .flex_shrink_0()
        .p(px(SEGMENT_INSET))
        .rounded(px(RADIUS_MD))
        .bg(t.fill_soft)
        .child(h_flex().relative().w_full().children(highlight).children(items))
}
