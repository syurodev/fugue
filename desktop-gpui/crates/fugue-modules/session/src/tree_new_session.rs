//! The New session button at the end of a workspace's row (FUG-692): there on hover, with the cursor on the row and
//! with the focus on it; its place is kept otherwise, so nothing shifts.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, FocusHandle, MouseButton, SharedString, Window};
use gpui_component::{tooltip::Tooltip, Disableable as _};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{px, row_icon_button, ICON_SM, ROW_BUTTON};

/// What the button is called, and what its tooltip says: the reason while it is off.
pub(crate) fn words(workspace: &str, blocked: &str) -> (String, String) {
    let label = format!("New session in {workspace}");
    match blocked {
        "" => (label.clone(), label),
        reason => (format!("{label}. {reason}"), reason.to_owned()),
    }
}

/// `row` is the workspace row's key, which is also the hover group. `shown` shows it with no pointer over the row.
pub(crate) fn button(
    row: &str,
    (workspace, blocked): (&str, &str),
    focus: &FocusHandle,
    shown: bool,
    on_press: impl Fn(&mut Window, &mut App) + 'static,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let (label, tip) = words(workspace, blocked);
    let id = SharedString::from(format!("new-session:{row}"));
    let inner = row_icon_button(id.clone(), Lucide::SquarePen, label, cx, move |_, window, cx| {
        cx.stop_propagation();
        on_press(window, cx);
    })
    .disabled(!blocked.is_empty());
    let tip = SharedString::from(tip);
    div()
        .id(SharedString::from(format!("slot:{id}")))
        .track_focus(focus)
        .flex_shrink_0()
        // The width is the button's; the height is that of a line, so the row is no taller with it.
        .w(px(ROW_BUTTON))
        .h(px(ICON_SM))
        .flex()
        .items_center()
        .justify_center()
        // A press here is the button's alone: the row neither folds nor takes the cursor.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        // On the wrapper, so that a button that is off still says why.
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .when(!shown && !focus.contains_focused(window, cx), |el| {
            el.opacity(0.0).group_hover(SharedString::from(row.to_owned()), |style| style.opacity(1.0))
        })
        .child(inner)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::words;

    #[test]
    fn the_button_names_its_workspace_and_says_why_it_is_off() {
        assert_eq!(words("fugue", ""), ("New session in fugue".to_owned(), "New session in fugue".to_owned()));
        let (label, tip) = words("fugue", "This workspace has no source folder.");
        assert_eq!(label, "New session in fugue. This workspace has no source folder.");
        assert_eq!(tip, "This workspace has no source folder.");
    }
}
