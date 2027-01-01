//! What the dialog shell draws (`dialog.rs`): the message, the name to type, the form's fields, the error line and the
//! two actions. The title and the actions stay in place; the Kit scrolls what is between them.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, Entity, FontWeight, SharedString, Window};
use gpui_component::dialog::Confirm;
use gpui_component::{h_flex, v_flex, Disableable as _, WindowExt as _};
use gpui_kit_assets::IconName as Lucide;

use crate::controls::{button, text_input, ButtonKind, ControlSize};
use crate::dialog::{submit, Shell};
use crate::dialog_rules::shown_name;
use crate::plain_text::{copy_exactly, plain_text};
use crate::px;
use crate::theme::{Tokens, RADIUS_CONTROL, TEXT_BODY, TEXT_SM};
use crate::widgets::{lucide, ICON_MD};

pub(crate) fn body(shell: &Entity<Shell>, label: Option<SharedString>, window: &mut Window, cx: &mut App) -> AnyElement {
    let state = shell.read(cx);
    let (message, name, typed) = (state.spec.message.clone(), state.spec.name.clone(), state.typed.clone());
    let (form, busy, error) = (state.spec.body.clone(), state.busy, state.error.clone());
    let fields = form.map(|draw| draw(busy, window, cx));
    let t = Tokens::of(cx);
    let (fg, muted, fill, danger) = (t.fg, t.fg_muted, t.fill_soft, t.tone_danger);

    let ask = name.zip(typed).map(|(name, typed)| {
        let shown = shown_name(&name);
        let escaped = shown != name.as_ref();
        let written = div()
            .w_full()
            .px(px(10.0))
            .py(px(6.0))
            .rounded(px(RADIUS_CONTROL))
            .bg(fill)
            .text_size(px(TEXT_BODY))
            .text_color(fg)
            .child(plain_text("dialog-name", shown));
        let note = escaped.then(|| {
            div().text_size(px(TEXT_SM)).text_color(muted).child("The name has hidden characters. Type the codes as they are shown.")
        });
        let field = text_input(&typed, ControlSize::Default).disabled(busy).when_some(label, |el, label| el.aria_label(label));
        v_flex()
            .gap(px(6.0))
            .child(div().text_size(px(TEXT_SM)).text_color(muted).child("Type this name to confirm:"))
            .child(copy_exactly(v_flex().gap(px(6.0)).child(written).children(note)))
            .child(field)
    });
    let failed = error.map(|error| {
        h_flex()
            .id("dialog-error")
            .items_start()
            .gap(px(8.0))
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(RADIUS_CONTROL))
            .bg(danger.bg)
            .text_size(px(TEXT_BODY))
            .text_color(danger.fg)
            .child(lucide(Lucide::CircleAlert, ICON_MD, cx).text_color(danger.fg).flex_shrink_0())
            .child(div().min_w_0().child(error))
    });
    v_flex()
        .gap(px(12.0))
        .pt(px(4.0))
        .text_size(px(TEXT_BODY))
        .when_some(message, |el, message| el.child(div().text_color(muted).child(message)))
        .children(ask)
        .children(fields)
        .children(failed)
        .into_any_element()
}

/// Cancel first, so it takes the focus of a dialog with no field. Enter on a focused button presses that button: the
/// Kit would otherwise read it as the dialog's own Enter.
pub(crate) fn footer(shell: &Entity<Shell>, cx: &App) -> AnyElement {
    let state = shell.read(cx);
    let (busy, destructive, action) = (state.busy, state.spec.destructive, state.spec.action.clone());
    let blocked = !state.gate(cx).may_submit();
    let kind = if destructive { ButtonKind::Danger } else { ButtonKind::Primary };
    let cancel = button("dialog-cancel", "Cancel", ButtonKind::Secondary, ControlSize::Default)
        .font_weight(FontWeight::MEDIUM)
        .disabled(busy)
        .on_click(|_, window, cx| window.close_dialog(cx));
    let pressed = shell.clone();
    let act = button("dialog-action", action, kind, ControlSize::Default)
        .font_weight(FontWeight::MEDIUM)
        .loading(busy)
        .disabled(blocked)
        .on_click(move |_, window, cx| submit(&pressed, window, cx))
        .debug_selector(|| "dialog-action".into());
    let (watched, entered) = (shell.clone(), shell.clone());
    h_flex()
        .w_full()
        .justify_end()
        .gap(px(8.0))
        .child(
            div()
                .on_action(move |_: &Confirm, window, cx| {
                    if !watched.read(cx).busy {
                        window.close_dialog(cx);
                    }
                })
                .child(cancel),
        )
        .child(div().on_action(move |_: &Confirm, window, cx| submit(&entered, window, cx)).child(act))
        .into_any_element()
}
